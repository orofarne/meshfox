//! SVG → pixels for the TUI. A terminal can only show a raster image
//! (`ratatui-image` takes a `DynamicImage`), and the `image` crate has no
//! SVG decoder, so an SVG Markdown image (`![](data:image/svg+xml;base64,…)`
//! — `output="image"`'s own output, or a hand-written one) goes through
//! `resvg` first.
//!
//! The SVG's *text* is themed before parsing, the same contract the web UI
//! applies (`meshfox_core::svg`'s module doc): `currentColor` follows the
//! theme's foreground, and `var(--mf-*)` is substituted textually because
//! resvg has no CSS-variable support at all (not even `var()` fallbacks —
//! checked against resvg 0.45). The TUI is always "dark chrome" (see
//! `theme.rs`), so it always uses the dark theme rather than guessing the
//! terminal's actual background.

use meshfox_core::image_attrs::Background;
use meshfox_core::svg;
use resvg::{tiny_skia, usvg};
use std::sync::{Arc, OnceLock};

/// Aim for a raster whose longer side is in this range: small SVGs (a
/// 100×50 diagram) are scaled *up* so the terminal's image protocol has
/// real pixels to work with, huge ones are scaled down so they don't
/// cost memory for detail a 56×24-cell budget can't show anyway.
const MIN_LONG_SIDE: f32 = 800.0;
const MAX_LONG_SIDE: f32 = 2000.0;
const MAX_UPSCALE: f32 = 8.0;
/// Longest side (pixels) a display-resolution raster may have.
const MAX_RASTER_SIDE: u32 = 4096;

/// Loaded once: scanning the system's font directories takes long enough
/// to notice, and every SVG in a document would otherwise redo it.
fn font_db() -> Arc<usvg::fontdb::Database> {
    static DB: OnceLock<Arc<usvg::fontdb::Database>> = OnceLock::new();
    DB.get_or_init(|| {
        let mut db = usvg::fontdb::Database::new();
        db.load_system_fonts();
        Arc::new(db)
    })
    .clone()
}

/// Scans the system fonts ahead of the first SVG, from a background thread,
/// so that scan isn't paid for inside the event loop.
pub fn warm_up_fonts() {
    std::thread::spawn(|| {
        font_db();
    });
}

/// Rasterizes `svg_text` (themed first), painting `bg` behind it when it's
/// a color — `None`/`Transparent` leave the pixels transparent. `None` if
/// the SVG doesn't parse or has no drawable size.
pub fn rasterize(svg_text: &str, bg: Option<Background>) -> Option<image::DynamicImage> {
    rasterize_impl(svg_text, bg, |_, _| None)
}

/// Render vectors directly at their display resolution, avoiding a second
/// raster resize that loses fine lines and small text. Bound allocations even
/// when image attributes or terminal metrics are unusually large.
#[cfg(test)]
pub fn rasterize_to_fit(
    svg_text: &str,
    bg: Option<Background>,
    max_width: u32,
    max_height: u32,
) -> Option<image::DynamicImage> {
    rasterize_impl(svg_text, bg, |_, _| Some((max_width, max_height)))
}

/// Like `rasterize_to_fit`, but the pixel budget is chosen from the SVG's own
/// size (`width`/`height`, else `viewBox`, in CSS pixels) — which is only
/// known after parsing, so the caller hands in how to turn it into a budget.
pub fn rasterize_sized(
    svg_text: &str,
    bg: Option<Background>,
    budget: impl FnOnce(f32, f32) -> Option<(u32, u32)>,
) -> Option<image::DynamicImage> {
    rasterize_impl(svg_text, bg, budget)
}

fn rasterize_impl(
    svg_text: &str,
    bg: Option<Background>,
    target: impl FnOnce(f32, f32) -> Option<(u32, u32)>,
) -> Option<image::DynamicImage> {
    let theme = super::theme::svg();
    let themed = resolve_root_vars(&svg::resolve_vars(
        &svg::inject_theme(svg_text, &theme),
        &theme,
    ));
    let options = usvg::Options {
        fontdb: font_db(),
        ..Default::default()
    };
    let tree = usvg::Tree::from_str(&themed, &options).ok()?;

    let size = tree.size();
    let long = size.width().max(size.height());
    if !(long.is_finite() && long > 0.0) {
        return None;
    }
    let scale = if let Some((width, height)) = target(size.width(), size.height()) {
        if width == 0 || height == 0 {
            return None;
        }
        // Bound allocations even for absurd attributes or terminal metrics.
        let (width, height) = (width.min(MAX_RASTER_SIDE), height.min(MAX_RASTER_SIDE));
        (width as f32 / size.width()).min(height as f32 / size.height())
    } else if long < MIN_LONG_SIDE {
        (MIN_LONG_SIDE / long).min(MAX_UPSCALE)
    } else if long > MAX_LONG_SIDE {
        MAX_LONG_SIDE / long
    } else {
        1.0
    };
    let width = (size.width() * scale).round().max(1.0) as u32;
    let height = (size.height() * scale).round().max(1.0) as u32;

    let mut pixmap = tiny_skia::Pixmap::new(width, height)?;
    if let Some(Background::Rgb(r, g, b)) = bg {
        pixmap.fill(tiny_skia::Color::from_rgba8(r, g, b, 255));
    }
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );

    // tiny-skia stores premultiplied alpha; `image` wants straight alpha.
    let mut raw = Vec::with_capacity(pixmap.pixels().len() * 4);
    for p in pixmap.pixels() {
        let c = p.demultiply();
        raw.extend_from_slice(&[c.red(), c.green(), c.blue(), c.alpha()]);
    }
    image::RgbaImage::from_raw(width, height, raw).map(image::DynamicImage::ImageRgba8)
}

/// The `--name: value` declarations in the root `<svg>` tag's `style="…"`
/// attribute, added to `vars`. Declarations are split on `;`, which is safe
/// for the values a palette holds (colors, lengths, `var(…)` with a
/// fallback); a non-custom property (`font:`, `color:`) is skipped.
fn root_style_vars(svg: &str, vars: &mut std::collections::HashMap<String, String>) {
    let Some(start) = svg.find("<svg") else {
        return;
    };
    let Some(tag_len) = svg[start..].find('>') else {
        return;
    };
    let tag = &svg[start..start + tag_len];
    for quote in ['"', '\''] {
        let marker = format!(" style={quote}");
        let Some(at) = tag.find(&marker) else {
            continue;
        };
        let value = &tag[at + marker.len()..];
        let Some(close) = value.find(quote) else {
            continue;
        };
        for declaration in value[..close].split(';') {
            if let Some((name, value)) = declaration.split_once(':') {
                let name = name.trim();
                if name.starts_with("--") {
                    vars.insert(name.to_string(), value.trim().to_string());
                }
            }
        }
        return;
    }
}

/// usvg does not resolve CSS custom properties. Support document-level palettes
/// declared on :root/svg (in a `<style>` block, including the dark
/// color-scheme media rule, or the root tag's own `style` attribute). Scoped
/// element properties remain the stylesheet renderer's responsibility.
fn resolve_root_vars(svg: &str) -> String {
    use std::collections::HashMap;
    fn blocks(css: &str, vars: &mut HashMap<String, String>) {
        let mut rest = css;
        while let Some(open) = rest.find('{') {
            let selector = rest[..open].trim();
            let body = &rest[open + 1..];
            let mut depth = 1;
            let mut end = None;
            for (i, ch) in body.char_indices() {
                match ch {
                    '{' => depth += 1,
                    '}' => depth -= 1,
                    _ => {}
                }
                if depth == 0 {
                    end = Some(i);
                    break;
                }
            }
            let Some(end) = end else { break };
            if selector.starts_with("@media") {
                let condition: String = selector.chars().filter(|c| !c.is_whitespace()).collect();
                if condition == "@media(prefers-color-scheme:dark)" {
                    blocks(&body[..end], vars);
                }
            } else if selector
                .split(',')
                .any(|s| matches!(s.trim(), ":root" | "svg"))
            {
                for declaration in body[..end].split(';') {
                    if let Some((name, value)) = declaration.split_once(':') {
                        let name = name.trim();
                        if name.starts_with("--") {
                            vars.insert(name.to_string(), value.trim().to_string());
                        }
                    }
                }
            }
            rest = &body[end + 1..];
        }
    }
    let mut vars = HashMap::new();
    let mut rest = svg;
    while let Some(start) = rest.find("<style") {
        let Some(open) = rest[start..].find('>') else {
            break;
        };
        rest = &rest[start + open + 1..];
        let Some(end) = rest.find("</style>") else {
            break;
        };
        blocks(&rest[..end], &mut vars);
        rest = &rest[end + "</style>".len()..];
    }
    // Custom properties on the root element's own `style` attribute — how a
    // renderer with no `<style>` block (Pele) ships its palette. Inline wins
    // over a stylesheet rule, so these go in last.
    root_style_vars(svg, &mut vars);
    let mut output = svg.to_string();
    // Bound expansion of references (and cycles) within custom properties.
    for _ in 0..16 {
        let mut next = String::new();
        let mut rest = output.as_str();
        while let Some(start) = rest.find("var(") {
            next.push_str(&rest[..start]);
            let body = &rest[start + 4..];
            let mut depth = 1;
            let mut end = None;
            for (i, ch) in body.char_indices() {
                match ch {
                    '(' => depth += 1,
                    ')' => depth -= 1,
                    _ => {}
                }
                if depth == 0 {
                    end = Some(i);
                    break;
                }
            }
            let Some(end) = end else {
                next.push_str(&rest[start..]);
                rest = "";
                break;
            };
            let (name, fallback) = body[..end]
                .split_once(',')
                .map(|(name, fallback)| (name.trim(), Some(fallback.trim())))
                .unwrap_or((body[..end].trim(), None));
            if let Some(value) = vars.get(name).map(String::as_str).or(fallback) {
                next.push_str(value);
            } else {
                next.push_str(&rest[start..start + 4 + end + 1]);
            }
            rest = &body[end + 1..];
        }
        next.push_str(rest);
        if next == output {
            break;
        }
        output = next;
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pixel(img: &image::DynamicImage, x: u32, y: u32) -> [u8; 4] {
        img.to_rgba8().get_pixel(x, y).0
    }

    const SQUARE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100" viewBox="0 0 10 10"><rect width="100" height="100" viewBox="0 0 10 10" fill="#ff0000"/></svg>"##;

    #[test]
    fn root_css_palette_renders_visible_pixels_with_the_dark_media_override() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 960 600"><style>
          :root { --bg:#fff; --fg:#111; --ink:var(--fg); }
          @media (prefers-color-scheme: dark) { :root { --bg:#112233; --fg:#ddeeff; } }
          @media (prefers-color-scheme: light) { :root { --bg:#fff; --fg:#000; } }
          .bg { fill:var(--bg) } .fg { fill:var(--ink) }
        </style><rect class="bg" width="960" height="600"/><rect class="fg" width="480" height="600"/></svg>"##;
        let image = rasterize_to_fit(svg, None, 520, 360).unwrap();
        assert_eq!(pixel(&image, 10, 10), [0xdd, 0xee, 0xff, 255]);
        assert_eq!(pixel(&image, 500, 10), [0x11, 0x22, 0x33, 255]);
        assert!(resolve_root_vars("var(--unknown, rgb(1, 2, 3))").contains("rgb(1, 2, 3)"));
    }

    /// A renderer that keeps its palette in the root tag's `style` attribute
    /// and uses it through `var(--_x)` on attributes (Pele): the shapes must
    /// come out in the palette's colors — falling back to the defaults inside
    /// `var(--pele-x, #default)` — not as resvg's all-black for an
    /// unresolved `var()`.
    #[test]
    fn a_palette_in_the_root_style_attribute_resolves_through_var_fallbacks() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 20 10" width="20" height="10" style="max-width:100%;--_s:var(--pele-surface,#f3f3f3);--_l:var(--pele-line,#1f1f1f);--_fm:var(--pele-font-mono,monospace);font:16px sans-serif" fill="var(--_l)"><rect width="10" height="10" fill="var(--_s)"/><rect x="10" width="10" height="10"/></svg>"##;
        let img = rasterize_to_fit(svg, None, 200, 100).unwrap();
        assert_eq!(pixel(&img, 50, 50), [0xf3, 0xf3, 0xf3, 255], "the surface");
        assert_eq!(pixel(&img, 150, 50), [0x1f, 0x1f, 0x1f, 255], "the line");

        // A value for the outer name beats the fallback.
        let themed = svg.replace("max-width:100%;", "max-width:100%;--pele-surface:#112233;");
        let img = rasterize_to_fit(&themed, None, 200, 100).unwrap();
        assert_eq!(pixel(&img, 50, 50), [0x11, 0x22, 0x33, 255]);
    }

    #[test]
    fn rasterizes_and_scales_a_small_svg_up() {
        let img = rasterize(SQUARE, None).expect("valid svg");
        assert_eq!((img.width(), img.height()), (800, 800));
        assert_eq!(pixel(&img, 400, 400), [255, 0, 0, 255]);
    }

    #[test]
    fn renders_vectors_at_the_display_resolution_with_bounded_allocations() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100"><rect width="200" height="100" fill="#ff0000"/></svg>"##;
        let img = rasterize_to_fit(svg, None, 1120, 960).unwrap();
        assert_eq!((img.width(), img.height()), (1120, 560));
        assert_eq!(pixel(&img, 1119, 559), [255, 0, 0, 255]);
        let huge = rasterize_to_fit(svg, None, 100_000, 100_000).unwrap();
        assert_eq!((huge.width(), huge.height()), (4096, 2048));
        assert!(rasterize_to_fit(svg, None, 0, 100).is_none());
    }

    #[test]
    fn upscaling_is_capped_so_a_tiny_svg_is_not_blown_up_absurdly() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="10" height="10"/></svg>"##;
        let img = rasterize(svg, None).unwrap();
        assert_eq!((img.width(), img.height()), (80, 80));
    }

    #[test]
    fn a_wide_svg_keeps_its_aspect_ratio() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100"><rect width="200" height="100"/></svg>"##;
        let img = rasterize(svg, None).unwrap();
        assert_eq!((img.width(), img.height()), (800, 400));
    }

    #[test]
    fn a_huge_svg_is_scaled_down() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="4000" height="1000"><rect width="4000" height="1000"/></svg>"##;
        let img = rasterize(svg, None).unwrap();
        assert_eq!((img.width(), img.height()), (2000, 500));
    }

    #[test]
    fn transparent_pixels_stay_transparent_without_a_bg() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100" viewBox="0 0 10 10"><rect width="5" height="10" fill="#ff0000"/></svg>"##;
        let img = rasterize(svg, None).unwrap();
        assert_eq!(pixel(&img, 600, 400)[3], 0);
        let img = rasterize(svg, Some(Background::Transparent)).unwrap();
        assert_eq!(pixel(&img, 600, 400)[3], 0);
    }

    #[test]
    fn bg_fills_what_the_svg_leaves_empty_and_shows_the_svg_on_top() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100" viewBox="0 0 10 10"><rect width="5" height="10" fill="#ff0000"/></svg>"##;
        let img = rasterize(svg, Background::parse("#ffffff")).unwrap();
        assert_eq!(pixel(&img, 600, 400), [255, 255, 255, 255]);
        assert_eq!(pixel(&img, 100, 400), [255, 0, 0, 255]);
    }

    #[test]
    fn current_color_follows_the_tui_theme() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100" viewBox="0 0 10 10"><rect width="100" height="100" viewBox="0 0 10 10" fill="currentColor"/></svg>"##;
        let img = rasterize(svg, None).unwrap();
        // The dark theme's foreground, not resvg's default black.
        assert_eq!(pixel(&img, 400, 400), [0xf2, 0xed, 0xe6, 255]);
    }

    #[test]
    fn mf_vars_are_substituted_and_fallbacks_survive_unknown_names() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100" viewBox="0 0 10 10"><rect width="5" height="10" fill="var(--mf-accent, #000)"/><rect x="5" width="5" height="10" fill="var(--mf-nope, #0000ff)"/></svg>"##;
        let img = rasterize(svg, None).unwrap();
        assert_eq!(pixel(&img, 100, 400), [0xff, 0x6e, 0x15, 255]);
        assert_eq!(pixel(&img, 600, 400), [0, 0, 255, 255]);
    }

    #[test]
    fn a_tools_own_colors_are_left_alone() {
        let img = rasterize(SQUARE, None).unwrap();
        assert_eq!(pixel(&img, 10, 10), [255, 0, 0, 255]);
    }

    #[test]
    fn garbage_is_none() {
        assert!(rasterize("not svg", None).is_none());
        assert!(rasterize("<svg", None).is_none());
        assert!(rasterize("", None).is_none());
    }

    /// An embedded raster `<image>` (a photo with annotations drawn over it)
    /// must render, not be silently dropped.
    #[test]
    fn embedded_raster_image_is_rendered() {
        use base64::Engine as _;
        let mut png = Vec::new();
        image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            4,
            4,
            image::Rgba([0, 255, 0, 255]),
        ))
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
        let b64 = base64::engine::general_purpose::STANDARD.encode(&png);
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="100" height="100"><image width="100" height="100" xlink:href="data:image/png;base64,{b64}"/></svg>"#
        );
        let image = rasterize_to_fit(&svg, None, 100, 100).unwrap();
        assert_eq!(pixel(&image, 50, 50), [0, 255, 0, 255]);
    }
}
