//! Pictures as Unicode Braille, for terminals with no graphics protocol.
//!
//! One cell carries a 2×4 grid of dots (`U+2800` + a bit per dot), four times
//! the pixels of the half-block `▀` mode, with one ink color per cell on the
//! cell's background: a good match for formulas and line drawings (ink on a
//! plain page), a poor one for photographs. The picture is turned into a grid
//! of cells once and drawn straight into the frame buffer, so scrolling and
//! clipping are just a window over that grid.

use image::{imageops::FilterType, DynamicImage};
use ratatui::style::Color;

use super::color_depth::ColorDepth;

/// Dot bit for (column, row) inside a cell: Braille dots 1-3 and 7 are the
/// left column top to bottom, 4-6 and 8 the right one.
const DOT: [[u8; 4]; 2] = [[0x01, 0x02, 0x04, 0x40], [0x08, 0x10, 0x20, 0x80]];

/// A pixel counts as ink when it differs from the page by at least this
/// share of the strongest difference in the picture.
const INK_SHARE: f32 = 0.45;
/// Ink fainter than this (of the full range) is stretched up to it, so a
/// washed-out picture still shows its dots.
const INK_STRENGTH: f32 = 0.7;
/// ... and the strongest difference must itself be at least this much
/// (of 255), or the picture is blank.
const MIN_CONTRAST: f32 = 0.06;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cell {
    pub symbol: char,
    pub fg: Color,
    pub bg: Color,
}

#[derive(Clone, Debug)]
pub struct CellGrid {
    pub width: u16,
    pub height: u16,
    cells: Vec<Cell>,
}

impl CellGrid {
    pub fn cell(&self, x: u16, y: u16) -> Option<&Cell> {
        (x < self.width && y < self.height)
            .then(|| &self.cells[usize::from(y) * usize::from(self.width) + usize::from(x)])
    }

    /// Copies the part of the grid whose top-left cell is (`skip_col`,
    /// `skip_row`) into `area` of `buffer`.
    pub fn render(
        &self,
        skip_row: u16,
        skip_col: u16,
        area: ratatui::layout::Rect,
        buffer: &mut ratatui::buffer::Buffer,
    ) {
        for dy in 0..area.height {
            for dx in 0..area.width {
                let Some(cell) = self.cell(skip_col + dx, skip_row + dy) else {
                    continue;
                };
                if let Some(target) = buffer.cell_mut((area.x + dx, area.y + dy)) {
                    let mut utf8 = [0u8; 4];
                    target
                        .set_symbol(cell.symbol.encode_utf8(&mut utf8))
                        .set_fg(cell.fg)
                        .set_bg(cell.bg);
                }
            }
        }
    }
}

type Rgb = [f32; 3];

/// `pixel` (straight RGBA) over `page`.
fn over(pixel: [u8; 4], page: Rgb) -> Rgb {
    let a = f32::from(pixel[3]) / 255.0;
    let mut out = [0.0; 3];
    for i in 0..3 {
        out[i] = f32::from(pixel[i]) * a + page[i] * (1.0 - a);
    }
    out
}

/// The page color when the terminal didn't tell us: the commonest color of the
/// picture's opaque pixels (a diagram or formula is mostly page).
fn commonest_color(image: &image::RgbaImage) -> Rgb {
    let mut counts: std::collections::HashMap<(u8, u8, u8), (u32, [u32; 3])> = Default::default();
    for p in image.pixels().filter(|p| p[3] >= 128) {
        let entry = counts
            .entry((p[0] >> 4, p[1] >> 4, p[2] >> 4))
            .or_insert((0, [0; 3]));
        entry.0 += 1;
        for i in 0..3 {
            entry.1[i] += u32::from(p[i]);
        }
    }
    counts
        .values()
        .max_by_key(|(n, _)| *n)
        .map(|(n, sum)| [0, 1, 2].map(|i| sum[i] as f32 / *n as f32))
        .unwrap_or([0.0; 3])
}

fn difference(a: Rgb, b: Rgb) -> f32 {
    (0..3).map(|i| (a[i] - b[i]).abs()).fold(0.0, f32::max) / 255.0
}

/// Colors in compatibility modes are limited to the xterm 256-color palette
/// (16..=255: the 6×6×6 cube and the 24 grays; 0..=15 are the terminal theme's
/// own and differ from terminal to terminal), whatever the terminal could do.
pub fn palette_rgb(index: u8) -> [u8; 3] {
    const BASE: [[u8; 3]; 16] = [
        [0, 0, 0],
        [205, 0, 0],
        [0, 205, 0],
        [205, 205, 0],
        [0, 0, 238],
        [205, 0, 205],
        [0, 205, 205],
        [229, 229, 229],
        [127, 127, 127],
        [255, 0, 0],
        [0, 255, 0],
        [255, 255, 0],
        [92, 92, 255],
        [255, 0, 255],
        [0, 255, 255],
        [255, 255, 255],
    ];
    match index {
        0..=15 => BASE[usize::from(index)],
        16..=231 => {
            let n = index - 16;
            let level = |v: u8| if v == 0 { 0 } else { 55 + 40 * v };
            [level(n / 36), level(n / 6 % 6), level(n % 6)]
        }
        _ => [8 + 10 * (index - 232); 3],
    }
}

/// Perceived distance between two colors: the "redmean" approximation, which
/// tells hues apart far better than plain RGB distance does. (With plain RGB a
/// pale beige wall snaps to pink in one place and green in the next.)
fn redmean(a: Rgb, b: Rgb) -> f32 {
    let mean_red = (a[0] + b[0]) / 2.0;
    let (dr, dg, db) = (a[0] - b[0], a[1] - b[1], a[2] - b[2]);
    (2.0 + mean_red / 256.0) * dr * dr
        + 4.0 * dg * dg
        + (2.0 + (255.0 - mean_red) / 256.0) * db * db
}

/// The palette entry within `range` nearest to `c`.
fn nearest_in(c: Rgb, range: std::ops::RangeInclusive<u8>) -> u8 {
    let first = *range.start();
    range
        .min_by(|&a, &b| {
            let distance = |i: u8| redmean(c, palette_rgb(i).map(f32::from));
            distance(a).total_cmp(&distance(b))
        })
        .unwrap_or(first)
}

/// The palette entry (16..=255) nearest to `c`.
#[cfg(test)]
pub fn nearest_palette(c: Rgb) -> u8 {
    nearest_in(c, 16..=255)
}

/// The palette a depth draws with, the theme-dependent first sixteen being
/// used only when they are all there is.
fn palette_range(depth: ColorDepth) -> std::ops::RangeInclusive<u8> {
    match depth {
        ColorDepth::Ansi16 => 0..=15,
        _ => 16..=255,
    }
}

/// `c` as a color of the terminal's depth.
fn quantize(c: Rgb, depth: ColorDepth) -> Color {
    match depth {
        ColorDepth::TrueColor => {
            let [r, g, b] = c.map(|v| v.round().clamp(0.0, 255.0) as u8);
            Color::Rgb(r, g, b)
        }
        _ => Color::Indexed(nearest_in(c, palette_range(depth))),
    }
}

/// Pixels this close to a color (share of the full range) count as that color.
const SAME_COLOR: f32 = 0.06;
/// A picture is line art (a diagram, a formula, a map), drawn as ink on a
/// page, when at least this share of it is one flat color *and* what is not
/// that color is no more than `LINE_ART_COLORS` colors in effect. Anything
/// else is a photograph and gets two colors per cell instead. The second
/// test is what tells a photo of a subject on a plain background from a
/// diagram: measured on samples, diagrams come out at 2–13 effective colors,
/// photographs and paintings at 30–40.
const LINE_ART_SHARE: f32 = 0.55;
/// The surface counts as the page, whatever else is in the picture, when it
/// is at least this share of it.
const SURFACE_SHARE: f32 = 0.15;
const LINE_ART_COLORS: f32 = 20.0;
/// Two colors of a photo cell closer than this are one flat color.
const FLAT_CELL: f32 = 0.08;

/// `image` with transparency composited over `surface`.
fn flatten_over(image: &image::RgbaImage, surface: Rgb) -> image::RgbaImage {
    let mut out = image.clone();
    for p in out.pixels_mut() {
        let [r, g, b] = over(p.0, surface).map(|v| v.round().clamp(0.0, 255.0) as u8);
        *p = image::Rgba([r, g, b, 255]);
    }
    out
}

/// The share of `small`'s pixels that are `color` (transparent ones count as page).
fn share_of(small: &image::RgbaImage, color: Rgb) -> f32 {
    let total = (small.width() * small.height()).max(1) as f32;
    let same = small
        .pixels()
        .filter(|p| {
            p[3] < 128 || difference([0, 1, 2].map(|i| f32::from(p[i])), color) < SAME_COLOR
        })
        .count();
    same as f32 / total
}

/// How many colors the picture's non-page pixels are, in effect: `exp` of the
/// entropy of their 3-bit-per-channel histogram. A diagram is a few colors
/// (and the blends between them); a photograph is dozens.
fn effective_colors(small: &image::RgbaImage, page: Rgb) -> f32 {
    let mut bins = [0u32; 512];
    let mut total = 0u32;
    for p in small.pixels() {
        let c = [0, 1, 2].map(|i| f32::from(p[i]));
        if p[3] < 128 || difference(c, page) < SAME_COLOR {
            continue;
        }
        bins[usize::from(p[0] >> 5) * 64 + usize::from(p[1] >> 5) * 8 + usize::from(p[2] >> 5)] +=
            1;
        total += 1;
    }
    if total == 0 {
        return 0.0;
    }
    bins.iter()
        .filter(|&&n| n > 0)
        .map(|&n| {
            let q = n as f32 / total as f32;
            -q * q.ln()
        })
        .sum::<f32>()
        .exp()
}

/// How much of a dot's rounding error is passed on to its neighbors.
const DITHER: f32 = 0.9;
/// A source pixel whose channels differ by less than this (of 255) is
/// neutral: it is matched to the palette's grays only, and only its error in
/// brightness is passed on. Otherwise rounding errors in hue spill onto the
/// neighbors and a gray pavement comes out speckled pink and olive.
const NEUTRAL_CHROMA: f32 = 20.0;

/// The palette entries (within `range`) that are pure grays.
fn is_gray(index: u8) -> bool {
    let c = palette_rgb(index);
    c[0] == c[1] && c[1] == c[2]
}

/// Floyd–Steinberg over the dot grid onto the depth's palette: the palette
/// index of every dot, the error of each rounding spread to the dots after
/// it, so a smooth gradient comes out as a mix of the two nearest palette
/// colors instead of one band after another. Rows alternate direction so the
/// error does not drift one way.
fn dither(small: &image::RgbaImage, depth: ColorDepth) -> Vec<u8> {
    let (w, h) = small.dimensions();
    let range = palette_range(depth);
    let mut work: Vec<Rgb> = small
        .pixels()
        .map(|p| [0, 1, 2].map(|i| f32::from(p[i])))
        .collect();
    let mut indices = vec![0u8; (w * h) as usize];
    for y in 0..h {
        let forward = y % 2 == 0;
        for step in 0..w {
            let x = if forward { step } else { w - 1 - step };
            let at = (y * w + x) as usize;
            let wanted = work[at].map(|v| v.clamp(0.0, 255.0));
            let source = [0, 1, 2].map(|i| f32::from(small.get_pixel(x, y)[i]));
            let neutral = source.iter().fold(0.0f32, |m, v| m.max(*v))
                - source.iter().fold(255.0f32, |m, v| m.min(*v))
                < NEUTRAL_CHROMA;
            let index = if neutral {
                let gray = (wanted[0] + wanted[1] + wanted[2]) / 3.0;
                range
                    .clone()
                    .filter(|&i| is_gray(i))
                    .min_by(|&a, &b| {
                        let da = (f32::from(palette_rgb(a)[0]) - gray).abs();
                        let db = (f32::from(palette_rgb(b)[0]) - gray).abs();
                        da.total_cmp(&db)
                    })
                    .unwrap_or_else(|| nearest_in(wanted, range.clone()))
            } else {
                nearest_in(wanted, range.clone())
            };
            indices[at] = index;
            let chosen = palette_rgb(index).map(f32::from);
            let error = if neutral {
                // Brightness only: the same error in every channel.
                let off = ((wanted[0] + wanted[1] + wanted[2])
                    - (chosen[0] + chosen[1] + chosen[2]))
                    / 3.0;
                [off * DITHER; 3]
            } else {
                [0, 1, 2].map(|i| (wanted[i] - chosen[i]) * DITHER)
            };
            let ahead: i64 = if forward { 1 } else { -1 };
            for (dx, dy, share) in [
                (ahead, 0, 7.0 / 16.0),
                (-ahead, 1, 3.0 / 16.0),
                (0, 1, 5.0 / 16.0),
                (ahead, 1, 1.0 / 16.0),
            ] {
                let (nx, ny) = (i64::from(x) + dx, y + dy);
                if nx >= 0 && (nx as u32) < w && ny < h {
                    let to = (ny * w + nx as u32) as usize;
                    for i in 0..3 {
                        work[to][i] += error[i] * share;
                    }
                }
            }
        }
    }
    indices
}

/// A photograph for a terminal with a palette: each dot is dithered to a palette
/// color (see `dither`) and a cell shows the two commonest of its dots' colors,
/// every dot going to the nearer of the two. The mix of dots *is* the
/// gradient, so no color is invented that the terminal can't draw.
fn dithered_cells(small: &image::RgbaImage, cols: u16, rows: u16, depth: ColorDepth) -> Vec<Cell> {
    let indices = dither(small, depth);
    let width = small.width() as usize;
    let luma = |index: u8| {
        let c = palette_rgb(index).map(f32::from);
        0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2]
    };
    let mut cells = Vec::with_capacity(usize::from(cols) * usize::from(rows));
    for cy in 0..usize::from(rows) {
        for cx in 0..usize::from(cols) {
            let mut dots = [(0u8, 0u8); 8];
            let mut n = 0;
            for (dx, column) in DOT.iter().enumerate() {
                for (dy, bit) in column.iter().enumerate() {
                    dots[n] = (*bit, indices[(cy * 4 + dy) * width + cx * 2 + dx]);
                    n += 1;
                }
            }
            // The two commonest colors, the lighter one lit.
            let mut counts: Vec<(u8, usize)> = Vec::new();
            for (_, index) in dots {
                match counts.iter_mut().find(|(i, _)| *i == index) {
                    Some(entry) => entry.1 += 1,
                    None => counts.push((index, 1)),
                }
            }
            counts.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
            let (mut lit, mut unlit) = (counts[0].0, counts.get(1).map_or(counts[0].0, |c| c.0));
            if luma(unlit) > luma(lit) {
                std::mem::swap(&mut lit, &mut unlit);
            }
            let colors = |i: u8| palette_rgb(i).map(f32::from);
            let mask = dots.iter().fold(0u8, |mask, (bit, index)| {
                let (to_lit, to_unlit) = (
                    redmean(colors(*index), colors(lit)),
                    redmean(colors(*index), colors(unlit)),
                );
                if lit != unlit && to_lit <= to_unlit {
                    mask | bit
                } else {
                    mask
                }
            });
            cells.push(if mask == 0 || mask == 0xff || lit == unlit {
                // One color all through: nothing to draw on it.
                Cell {
                    symbol: ' ',
                    fg: Color::Reset,
                    bg: Color::Indexed(if mask == 0xff { lit } else { unlit }),
                }
            } else {
                Cell {
                    symbol: char::from_u32(0x2800 + u32::from(mask)).unwrap_or(' '),
                    fg: Color::Indexed(lit),
                    bg: Color::Indexed(unlit),
                }
            });
        }
    }
    cells
}

/// A photograph as cells: two colors per cell from clustering where the
/// terminal does 24-bit color, dithered onto the palette where it does not.
fn photo_cells(small: &image::RgbaImage, cols: u16, rows: u16, depth: ColorDepth) -> Vec<Cell> {
    match depth {
        ColorDepth::TrueColor => clustered_cells(small, cols, rows, depth),
        _ => dithered_cells(small, cols, rows, depth),
    }
}

/// A photograph as Braille cells: each cell's eight dots are split into the
/// lighter and the darker of two colors, so detail comes from the dot pattern
/// and a flat area is just a cell colored all through — no grid of dots where
/// there is nothing to show. `small` has one pixel per dot.
fn clustered_cells(small: &image::RgbaImage, cols: u16, rows: u16, depth: ColorDepth) -> Vec<Cell> {
    let luma = |c: Rgb| 0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2];
    let distance2 = |a: Rgb, b: Rgb| (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>();
    let average = |colors: &[Rgb]| {
        let n = colors.len().max(1) as f32;
        [0, 1, 2].map(|i| colors.iter().map(|c| c[i]).sum::<f32>() / n)
    };
    let mut cells = Vec::with_capacity(usize::from(cols) * usize::from(rows));
    for cy in 0..u32::from(rows) {
        for cx in 0..u32::from(cols) {
            let mut dots: Vec<(u8, Rgb)> = Vec::with_capacity(8);
            for (dx, column) in DOT.iter().enumerate() {
                for (dy, bit) in column.iter().enumerate() {
                    let p = small.get_pixel(cx * 2 + dx as u32, cy * 4 + dy as u32).0;
                    dots.push((*bit, [0, 1, 2].map(|i| f32::from(p[i]))));
                }
            }
            let colors: Vec<Rgb> = dots.iter().map(|d| d.1).collect();
            let mean = average(&colors);
            let (light, dark): (Vec<Rgb>, Vec<Rgb>) =
                colors.iter().partition(|c| luma(**c) > luma(mean));
            let mut centers = [
                if light.is_empty() {
                    mean
                } else {
                    average(&light)
                },
                if dark.is_empty() {
                    mean
                } else {
                    average(&dark)
                },
            ];
            let mut lit = [false; 8];
            for _ in 0..3 {
                for (i, c) in colors.iter().enumerate() {
                    lit[i] = distance2(*c, centers[0]) <= distance2(*c, centers[1]);
                }
                let a: Vec<Rgb> = (0..8).filter(|&i| lit[i]).map(|i| colors[i]).collect();
                let b: Vec<Rgb> = (0..8).filter(|&i| !lit[i]).map(|i| colors[i]).collect();
                if a.is_empty() || b.is_empty() {
                    break;
                }
                centers = [average(&a), average(&b)];
            }
            let mask = dots
                .iter()
                .zip(lit)
                .filter(|(_, lit)| *lit)
                .fold(0u8, |m, ((bit, _), _)| m | bit);
            cells.push(
                if mask == 0 || mask == 0xff || difference(centers[0], centers[1]) < FLAT_CELL {
                    Cell {
                        symbol: ' ',
                        fg: Color::Reset,
                        bg: quantize(mean, depth),
                    }
                } else {
                    Cell {
                        symbol: char::from_u32(0x2800 + u32::from(mask)).unwrap_or(' '),
                        fg: quantize(centers[0], depth),
                        bg: quantize(centers[1], depth),
                    }
                },
            );
        }
    }
    cells
}

/// How much of a dot's strength is its strongest source pixel, the rest being
/// the mean of the pixels it covers. A line one pixel wide, drawn on a picture
/// many times larger than the dot grid, would be averaged away (a tenth of its
/// strength at 10:1) and vanish; its strongest pixel keeps it, the mean keeps
/// a speck of noise from lighting a dot by itself.
const POOL_MAX: f32 = 0.3;
/// The ink color is moved towards white or black until it differs from the
/// surface by at least this contrast ratio (WCAG, 1 to 21), hue kept as far
/// as that allows. Dots are sparse, so they need more than text does.
const MIN_CONTRAST_RATIO: f32 = 7.0;

fn linear(channel: f32) -> f32 {
    let c = channel / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn luminance(c: Rgb) -> f32 {
    0.2126 * linear(c[0]) + 0.7152 * linear(c[1]) + 0.0722 * linear(c[2])
}

fn contrast_ratio(a: Rgb, b: Rgb) -> f32 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

fn to_hsl(c: Rgb) -> [f32; 3] {
    let [r, g, b] = c.map(|v| v / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let l = (max + min) / 2.0;
    if max == min {
        return [0.0, 0.0, l];
    }
    let d = max - min;
    let s = d / (1.0 - (2.0 * l - 1.0).abs());
    let h = if max == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    [h, s, l]
}

fn from_hsl([h, s, l]: [f32; 3]) -> Rgb {
    let chroma = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = chroma * (1.0 - (h.rem_euclid(2.0) - 1.0).abs());
    let (r, g, b) = match h as u32 {
        0 => (chroma, x, 0.0),
        1 => (x, chroma, 0.0),
        2 => (0.0, chroma, x),
        3 => (0.0, x, chroma),
        4 => (x, 0.0, chroma),
        _ => (chroma, 0.0, x),
    };
    let m = l - chroma / 2.0;
    [r + m, g + m, b + m].map(|v| (v * 255.0).clamp(0.0, 255.0))
}

/// `ink`, lifted away from `page` (lightened or darkened, whichever contrasts
/// more with it) just far enough to reach `MIN_CONTRAST_RATIO`. Only the
/// lightness moves: an orange stays orange, only a lighter or darker one.
fn with_contrast(ink: Rgb, page: Rgb) -> Rgb {
    if contrast_ratio(ink, page) >= MIN_CONTRAST_RATIO {
        return ink;
    }
    let lighten = contrast_ratio([255.0; 3], page) >= contrast_ratio([0.0; 3], page);
    let [h, s, l0] = to_hsl(ink);
    let at = |t: f32| from_hsl([h, s, l0 + ((if lighten { 1.0 } else { 0.0 }) - l0) * t]);
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for _ in 0..14 {
        let mid = (lo + hi) / 2.0;
        if contrast_ratio(at(mid), page) >= MIN_CONTRAST_RATIO {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    at(hi)
}

/// The source pixels `[from, to)` along one axis that dot `i` of `n` covers.
fn span(i: u32, n: u32, len: u32) -> (u32, u32) {
    let from = (u64::from(i) * u64::from(len) / u64::from(n)) as u32;
    let to = (u64::from(i + 1) * u64::from(len) / u64::from(n)) as u32;
    (from.min(len - 1), to.max(from + 1).min(len))
}

/// Each dot's strength (see `POOL_MAX`) and the color of its ink over `page`:
/// the mean of the source pixels under it weighted by how far each is from the
/// page, so a fill is not outvoted by a brighter one-pixel outline around it.
fn pool(source: &image::RgbaImage, dots_w: u32, dots_h: u32, page: Rgb) -> (Vec<f32>, Vec<Rgb>) {
    let (sw, sh) = source.dimensions();
    let capacity = (dots_w * dots_h) as usize;
    let mut strength = Vec::with_capacity(capacity);
    let mut inks = Vec::with_capacity(capacity);
    for y in 0..dots_h {
        let (y0, y1) = span(y, dots_h, sh);
        for x in 0..dots_w {
            let (x0, x1) = span(x, dots_w, sw);
            let (mut max, mut sum, mut weighted) = (0.0f32, 0.0f32, [0.0f32; 3]);
            for sy in y0..y1 {
                for sx in x0..x1 {
                    let color = over(source.get_pixel(sx, sy).0, page);
                    let d = difference(color, page);
                    sum += d;
                    max = max.max(d);
                    for i in 0..3 {
                        weighted[i] += color[i] * d;
                    }
                }
            }
            let count = ((x1 - x0) * (y1 - y0)) as f32;
            strength.push(POOL_MAX * max + (1.0 - POOL_MAX) * sum / count);
            inks.push(if sum > 0.0 {
                weighted.map(|v| v / sum)
            } else {
                page
            });
        }
    }
    (strength, inks)
}

/// Turns `image` into `cols`×`rows` Braille cells. `surface` is the terminal's
/// background when known; otherwise the picture's own commonest color decides
/// what is page and the cells keep the terminal's default background.
///
/// Line art (a picture mostly one flat color: a diagram, a formula, a map) is
/// drawn as ink on that page. A picture larger than the dot grid is not scaled
/// down by averaging: every dot looks at all the source pixels it covers and
/// keeps the strongest, so thin lines survive; with a known surface the ink is
/// also lifted to a readable contrast against it. Anything else is a photo
/// (see `photo_cells`). Colors are the terminal's: 24-bit as they are, or the
/// nearest of its palette (the photo path dithers onto it).
pub fn to_grid(
    image: &DynamicImage,
    cols: u16,
    rows: u16,
    surface: Option<(u8, u8, u8)>,
    depth: ColorDepth,
) -> CellGrid {
    let (cols, rows) = (cols.max(1), rows.max(1));
    let (dots_w, dots_h) = (u32::from(cols) * 2, u32::from(rows) * 4);
    let mut source = image.to_rgba8();
    if source.width() < dots_w || source.height() < dots_h {
        source = image::imageops::resize(&source, dots_w, dots_h, FilterType::Lanczos3);
    }
    let surface_rgb: Option<Rgb> = surface.map(|(r, g, b)| [r, g, b].map(f32::from));
    if let Some(s) = surface_rgb {
        source = flatten_over(&source, s);
    }
    let small = image::imageops::resize(&source, dots_w, dots_h, FilterType::Triangle);
    // The page. When the surface is a real part of the picture (a transparent
    // diagram, flattened onto it) it is the page, however much faint fill
    // there is around; else the picture's own commonest color (a diagram
    // drawn on white). Line art is then a picture of few colors besides it.
    let surface_share = surface_rgb.map(|s| share_of(&small, s));
    let (page, line_art) = match (surface_rgb, surface_share) {
        (Some(s), Some(share)) if share >= SURFACE_SHARE => {
            (s, effective_colors(&small, s) <= LINE_ART_COLORS)
        }
        _ => {
            let c = commonest_color(&small);
            (
                c,
                share_of(&small, c) >= LINE_ART_SHARE
                    && effective_colors(&small, c) <= LINE_ART_COLORS,
            )
        }
    };
    if !line_art {
        return CellGrid {
            width: cols,
            height: rows,
            cells: photo_cells(&small, cols, rows, depth),
        };
    }
    let bg = surface.map_or(Color::Reset, |(r, g, b)| Color::Rgb(r, g, b));

    let (strength, inks) = pool(&source, dots_w, dots_h, page);
    let strongest = strength.iter().copied().fold(0.0, f32::max);
    let threshold = strongest * INK_SHARE;
    let blank = strongest < MIN_CONTRAST;

    let width = dots_w as usize;
    let mut cells = Vec::with_capacity(usize::from(cols) * usize::from(rows));
    for cy in 0..usize::from(rows) {
        for cx in 0..usize::from(cols) {
            let mut mask = 0u8;
            let (mut weight, mut weighted) = (0.0f32, [0.0f32; 3]);
            for (dx, column) in DOT.iter().enumerate() {
                for (dy, bit) in column.iter().enumerate() {
                    let index = (cy * 4 + dy) * width + cx * 2 + dx;
                    let d = strength[index];
                    if !blank && d >= threshold {
                        mask |= bit;
                        weight += d;
                        for i in 0..3 {
                            weighted[i] += inks[index][i] * d;
                        }
                    }
                }
            }
            cells.push(if mask == 0 {
                Cell {
                    symbol: ' ',
                    fg: Color::Reset,
                    bg,
                }
            } else {
                // The cell's ink: its lit dots' colors, stronger dots counting more.
                let mean = weighted.map(|v| v / weight);
                let k = (INK_STRENGTH / strongest).clamp(1.0, 3.0);
                let mut ink =
                    [0, 1, 2].map(|i| (page[i] + (mean[i] - page[i]) * k).clamp(0.0, 255.0));
                if let Some(s) = surface_rgb {
                    ink = with_contrast(ink, s);
                }
                Cell {
                    symbol: char::from_u32(0x2800 + u32::from(mask)).unwrap_or(' '),
                    fg: quantize(ink, depth),
                    bg,
                }
            });
        }
    }
    CellGrid {
        width: cols,
        height: rows,
        cells,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, RgbaImage};

    /// The tests draw for a terminal with a palette unless they say otherwise.
    fn to_grid(
        image: &DynamicImage,
        cols: u16,
        rows: u16,
        surface: Option<(u8, u8, u8)>,
    ) -> CellGrid {
        super::to_grid(image, cols, rows, surface, ColorDepth::Palette256)
    }

    fn indexed(c: Rgb) -> Color {
        quantize(c, ColorDepth::Palette256)
    }

    fn page(w: u32, h: u32) -> RgbaImage {
        RgbaImage::from_pixel(w, h, Rgba([250, 241, 199, 255]))
    }

    /// Pixels per terminal cell in a dump, and the dot grid inside one.
    const DUMP_CELL: (u32, u32) = (8, 16);

    /// Draws a grid the way a terminal shows it: every cell a 8×16 px block in
    /// its background, each lit dot of its Braille symbol a 3×3 px square in
    /// its foreground. `fallback` stands in for `Color::Reset`.
    fn grid_to_png(grid: &CellGrid, fallback: [u8; 3]) -> RgbaImage {
        let rgb = |c: Color| match c {
            Color::Rgb(r, g, b) => [r, g, b],
            Color::Indexed(n) => palette_rgb(n),
            _ => fallback,
        };
        let (cw, ch) = DUMP_CELL;
        let mut out = RgbaImage::new(u32::from(grid.width) * cw, u32::from(grid.height) * ch);
        for cy in 0..grid.height {
            for cx in 0..grid.width {
                let cell = grid.cell(cx, cy).unwrap();
                let (bg, fg) = (rgb(cell.bg), rgb(cell.fg));
                let bits = (cell.symbol as u32).wrapping_sub(0x2800);
                for py in 0..ch {
                    for px in 0..cw {
                        out.put_pixel(
                            u32::from(cx) * cw + px,
                            u32::from(cy) * ch + py,
                            Rgba([bg[0], bg[1], bg[2], 255]),
                        );
                    }
                }
                if bits == 0 || bits > 0xff {
                    continue;
                }
                for (dx, column) in DOT.iter().enumerate() {
                    for (dy, bit) in column.iter().enumerate() {
                        if bits & u32::from(*bit) == 0 {
                            continue;
                        }
                        for sy in 0..3 {
                            for sx in 0..3 {
                                out.put_pixel(
                                    u32::from(cx) * cw + 1 + dx as u32 * 4 + sx,
                                    u32::from(cy) * ch + 1 + dy as u32 * 4 + sy,
                                    Rgba([fg[0], fg[1], fg[2], 255]),
                                );
                            }
                        }
                    }
                }
            }
        }
        out
    }

    /// A look at how pictures come out as Braille, for tuning `to_grid` by eye.
    /// Not part of the suite: run it by hand with
    ///
    /// ```text
    /// MESHFOX_BRAILLE_DUMP=<in-dir>:<out-dir>[:<tag>] \
    ///   cargo test -p meshfox-cli --bin meshfox braille::tests::dump_samples -- --ignored --nocapture
    /// ```
    ///
    /// Every PNG/JPEG/WebP in `<in-dir>` is turned into cells (`MESHFOX_BRAILLE_COLS`
    /// wide, 100 by default; `MESHFOX_BRAILLE_DEPTH` = `256` or `16` for a
    /// terminal with a palette, truecolor otherwise) on a dark and on a light surface and written to
    /// `<out-dir>/<name>[.<tag>].<dark|light>.png`; `<tag>` names the variant, so
    /// before and after a change can sit side by side.
    #[test]
    #[ignore = "writes PNGs for looking at; needs MESHFOX_BRAILLE_DUMP"]
    fn dump_samples() {
        let spec = std::env::var("MESHFOX_BRAILLE_DUMP").expect("MESHFOX_BRAILLE_DUMP");
        let mut parts = spec.splitn(3, ':');
        let (input, output) = (parts.next().unwrap(), parts.next().expect("<in>:<out>"));
        let tag = parts.next().map(|t| format!(".{t}")).unwrap_or_default();
        let cols: u16 = std::env::var("MESHFOX_BRAILLE_COLS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(100);
        let depth = match std::env::var("MESHFOX_BRAILLE_DEPTH").as_deref() {
            Ok("256") => ColorDepth::Palette256,
            Ok("16") => ColorDepth::Ansi16,
            _ => ColorDepth::TrueColor,
        };
        std::fs::create_dir_all(output).unwrap();
        let mut names: Vec<_> = std::fs::read_dir(input)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| {
                matches!(
                    p.extension().and_then(|e| e.to_str()),
                    Some("png" | "jpg" | "jpeg" | "webp")
                )
            })
            .collect();
        names.sort();
        for path in names {
            let image = image::open(&path).unwrap();
            // A cell is as many dots wide (2) as the picture's aspect needs
            // rows (4) of: square dots.
            let rows = ((f64::from(cols) * f64::from(image.height()))
                / (2.0 * f64::from(image.width())))
            .round()
            .max(1.0) as u16;
            let stem = path.file_stem().unwrap().to_string_lossy();
            // What `to_grid` measures to tell line art from a photo (on a dark
            // surface), for tuning `LINE_ART_SHARE` and `LINE_ART_COLORS`.
            {
                let flat = flatten_over(&image.to_rgba8(), [24.0, 24.0, 28.0]);
                let small =
                    image::imageops::resize(&flat, 200, rows as u32 * 4, FilterType::Triangle);
                let page = commonest_color(&small);
                println!(
                    "{stem}: page share {:.2}, effective colors {:.1}",
                    share_of(&small, page),
                    effective_colors(&small, page)
                );
            }
            for (name, surface) in [("dark", (24u8, 24, 28)), ("light", (245, 245, 240))] {
                let grid = super::to_grid(&image, cols, rows, Some(surface), depth);
                let png = grid_to_png(&grid, [surface.0, surface.1, surface.2]);
                let file = std::path::Path::new(output).join(format!("{stem}{tag}.{name}.png"));
                png.save(&file).unwrap();
                println!("wrote {}", file.display());
            }
        }
    }

    #[test]
    fn a_blank_picture_is_blank_cells_on_the_surface() {
        let grid = to_grid(
            &DynamicImage::ImageRgba8(page(8, 8)),
            2,
            2,
            Some((250, 241, 199)),
        );
        for y in 0..2 {
            for x in 0..2 {
                let cell = grid.cell(x, y).unwrap();
                assert_eq!(cell.symbol, ' ');
                assert_eq!(cell.bg, Color::Rgb(250, 241, 199));
            }
        }
    }

    #[test]
    fn ink_becomes_the_dots_it_covers_in_the_ink_color() {
        // 4×8 px = 2×2 cells at 2×4 dots each: ink fills the top-left dot
        // column of the first cell (x=0, all four rows).
        let mut img = page(4, 8);
        for y in 0..4 {
            img.put_pixel(0, y, Rgba([10, 20, 30, 255]));
        }
        let grid = to_grid(&DynamicImage::ImageRgba8(img), 2, 2, Some((250, 241, 199)));
        let cell = grid.cell(0, 0).unwrap();
        // Left column: dots 1, 2, 3 and 7.
        assert_eq!(cell.symbol, '\u{2847}');
        assert_eq!(cell.fg, indexed([10.0, 20.0, 30.0]));
        assert_eq!(grid.cell(1, 0).unwrap().symbol, ' ');
        assert_eq!(grid.cell(0, 1).unwrap().symbol, ' ');
    }

    #[test]
    fn every_dot_position_maps_to_its_braille_bit() {
        // One ink pixel per position of a single cell.
        for (dx, column) in DOT.iter().enumerate() {
            for (dy, bit) in column.iter().enumerate() {
                let mut img = page(2, 4);
                img.put_pixel(dx as u32, dy as u32, Rgba([0, 0, 0, 255]));
                let grid = to_grid(&DynamicImage::ImageRgba8(img), 1, 1, Some((250, 241, 199)));
                assert_eq!(
                    grid.cell(0, 0).unwrap().symbol as u32,
                    0x2800 + u32::from(*bit),
                    "dot at ({dx},{dy})"
                );
            }
        }
    }

    #[test]
    fn without_a_known_surface_the_commonest_color_is_the_page() {
        let mut img = RgbaImage::from_pixel(2, 4, Rgba([0, 0, 0, 255]));
        img.put_pixel(0, 0, Rgba([255, 255, 255, 255]));
        // Mostly black page, one white pixel is the ink; background stays default.
        let grid = to_grid(&DynamicImage::ImageRgba8(img), 1, 1, None);
        let cell = grid.cell(0, 0).unwrap();
        assert_eq!(cell.symbol as u32, 0x2801);
        assert_eq!(cell.fg, indexed([255.0; 3]));
        assert_eq!(cell.bg, Color::Reset);
    }

    #[test]
    fn transparent_pixels_are_page_and_render_copies_a_window() {
        let mut img = RgbaImage::from_pixel(4, 8, Rgba([0, 0, 0, 0]));
        // Bright enough against the surface to be left as it is.
        img.put_pixel(2, 4, Rgba([250, 220, 40, 255]));
        let grid = to_grid(&DynamicImage::ImageRgba8(img), 2, 2, Some((10, 10, 10)));
        assert_eq!(grid.cell(1, 1).unwrap().symbol as u32, 0x2801);
        let area = ratatui::layout::Rect::new(3, 5, 1, 1);
        let mut buffer = ratatui::buffer::Buffer::empty(ratatui::layout::Rect::new(0, 0, 10, 10));
        // Window starting at cell (1, 1): its top-left cell lands at (3, 5).
        grid.render(1, 1, area, &mut buffer);
        assert_eq!(buffer[(3, 5)].symbol(), "\u{2801}");
        assert_eq!(buffer[(3, 5)].fg, indexed([250.0, 220.0, 40.0]));
        assert_eq!(buffer[(3, 5)].bg, Color::Rgb(10, 10, 10));
        assert_eq!(buffer[(4, 5)].symbol(), " ");
    }

    #[test]
    fn a_line_one_pixel_wide_survives_a_large_reduction() {
        // 40×80 px down to 2×2 cells (4×8 dots): ten source pixels per dot
        // each way. A one-pixel-wide vertical line is a tenth of a dot's
        // area, and would be averaged away; it must still light its dots.
        let mut img = RgbaImage::from_pixel(40, 80, Rgba([24, 24, 28, 255]));
        for y in 0..80 {
            img.put_pixel(13, y, Rgba([230, 230, 230, 255]));
        }
        let grid = to_grid(&DynamicImage::ImageRgba8(img), 2, 2, Some((24, 24, 28)));
        for cy in 0..2 {
            // x = 13 falls in dot column 1 of cell 0 (dots 0..4 cover 0..40).
            let cell = grid.cell(0, cy).unwrap();
            assert_eq!(cell.symbol as u32, 0x2800 + 0x08 + 0x10 + 0x20 + 0x80);
        }
        assert_eq!(grid.cell(1, 0).unwrap().symbol, ' ');
    }

    #[test]
    fn the_ink_color_is_lifted_to_a_readable_contrast_with_the_surface() {
        // Dark gray on a dark surface is almost invisible: ink must come out
        // with at least the contrast floor, and lighter than the surface.
        let surface = (24u8, 24, 28);
        let mut img = RgbaImage::from_pixel(2, 4, Rgba([surface.0, surface.1, surface.2, 255]));
        img.put_pixel(0, 0, Rgba([70, 70, 70, 255]));
        let grid = to_grid(&DynamicImage::ImageRgba8(img), 1, 1, Some(surface));
        let Color::Indexed(n) = grid.cell(0, 0).unwrap().fg else {
            panic!("ink is a palette color");
        };
        let [r, g, b] = palette_rgb(n);
        let ratio = contrast_ratio(
            [f32::from(r), f32::from(g), f32::from(b)],
            [24.0, 24.0, 28.0],
        );
        assert!(ratio >= 6.0, "contrast {ratio}");
        assert!(r > 24 && g > 24 && b > 28, "ink {r},{g},{b}");
        // Already readable: left as it was.
        assert_eq!(
            with_contrast([240.0, 240.0, 240.0], [24.0, 24.0, 28.0]),
            [240.0, 240.0, 240.0]
        );
    }

    #[test]
    fn colors_snap_to_the_256_color_palette() {
        assert_eq!(nearest_palette([0.0; 3]), 16);
        assert_eq!(nearest_palette([255.0; 3]), 231);
        // 128 gray is a palette gray exactly (232 + 12).
        assert_eq!(palette_rgb(nearest_palette([128.0; 3])), [128; 3]);
        assert_eq!(palette_rgb(196), [255, 0, 0]);
        // Never one of the theme-dependent first sixteen.
        for v in [0.0, 40.0, 90.0, 200.0, 255.0] {
            assert!(nearest_palette([v, 255.0 - v, v / 2.0]) >= 16);
        }
    }

    /// Bands of eight distinct colors: no single one is a page.
    fn bands(w: u32, h: u32) -> RgbaImage {
        let colors = [
            [200, 60, 40],
            [220, 180, 60],
            [90, 160, 70],
            [60, 120, 190],
            [140, 80, 170],
            [230, 230, 220],
            [40, 40, 50],
            [170, 110, 80],
        ];
        RgbaImage::from_fn(w, h, |x, _| {
            let c = colors[(x * 8 / w) as usize];
            Rgba([c[0], c[1], c[2], 255])
        })
    }

    #[test]
    fn a_photo_gets_colored_cells_not_a_grid_of_dots_on_the_surface() {
        // 24-bit terminal: the picture's own colors.
        let grid = super::to_grid(
            &DynamicImage::ImageRgba8(bands(64, 32)),
            16,
            4,
            Some((24, 24, 28)),
            ColorDepth::TrueColor,
        );
        // Inside a band the picture is one color: a flat cell, colored all
        // through, with nothing drawn on it.
        let flat = grid.cell(1, 1).unwrap();
        assert_eq!(flat.symbol, ' ');
        // The band's color, give or take the blend at its edge from reduction.
        let Color::Rgb(r, g, b) = flat.bg else {
            panic!("a 24-bit color, got {:?}", flat.bg)
        };
        assert!(
            r.abs_diff(200) < 12 && g.abs_diff(60) < 12 && b.abs_diff(40) < 12,
            "{:?}",
            flat.bg
        );
        // Where two bands meet a cell splits its dots between both colors.
        let edge = (0..16)
            .map(|x| grid.cell(x, 1).unwrap())
            .find(|c| c.symbol != ' ')
            .expect("a band edge");
        assert!(matches!(edge.fg, Color::Rgb(..)));
        assert!(matches!(edge.bg, Color::Rgb(..)));
        assert_ne!(edge.fg, edge.bg);
    }

    #[test]
    fn a_photo_on_a_palette_terminal_uses_only_palette_colors() {
        for depth in [ColorDepth::Palette256, ColorDepth::Ansi16] {
            let grid = super::to_grid(
                &DynamicImage::ImageRgba8(bands(64, 32)),
                16,
                4,
                Some((24, 24, 28)),
                depth,
            );
            let (low, high) = if depth == ColorDepth::Ansi16 {
                (0, 15)
            } else {
                (16, 255)
            };
            for y in 0..4 {
                for x in 0..16 {
                    let cell = grid.cell(x, y).unwrap();
                    assert!(
                        matches!(cell.bg, Color::Indexed(n) if (low..=high).contains(&n)),
                        "{depth:?} bg {:?}",
                        cell.bg
                    );
                    assert!(
                        matches!(cell.fg, Color::Reset)
                            || matches!(cell.fg, Color::Indexed(n) if (low..=high).contains(&n)),
                        "{depth:?} fg {:?}",
                        cell.fg
                    );
                }
            }
        }
    }

    /// The color a cell shows on average: its lit dots in the foreground, the
    /// rest in the background.
    fn perceived(cell: &Cell) -> [f32; 3] {
        let rgb = |c: Color| match c {
            Color::Indexed(n) => palette_rgb(n).map(f32::from),
            Color::Rgb(r, g, b) => [r, g, b].map(f32::from),
            other => panic!("unexpected {other:?}"),
        };
        let lit = (cell.symbol as u32).wrapping_sub(0x2800).count_ones() as f32 / 8.0;
        let lit = if cell.symbol == ' ' { 0.0 } else { lit };
        let (fg, bg) = (
            if cell.symbol == ' ' {
                rgb(cell.bg)
            } else {
                rgb(cell.fg)
            },
            rgb(cell.bg),
        );
        [0, 1, 2].map(|i| fg[i] * lit + bg[i] * (1.0 - lit))
    }

    #[test]
    fn a_gradient_on_a_palette_terminal_is_dithered_to_the_right_average() {
        // A smooth gray ramp: between palette grays one color per cell cannot
        // draw it. Dithered, the mix of neighbors must average out to the ramp.
        let img = RgbaImage::from_fn(160, 40, |x, _| {
            let v = (40.0 + 170.0 * x as f32 / 159.0) as u8;
            Rgba([v, v, v, 255])
        });
        let grid = to_grid(&DynamicImage::ImageRgba8(img), 40, 5, Some((24, 24, 28)));
        // Compare each column group's average perceived gray with the ramp.
        let mut mixed = 0;
        for cx in 0..40u16 {
            let mut sum = 0.0;
            for cy in 0..5u16 {
                let cell = grid.cell(cx, cy).unwrap();
                if cell.symbol != ' ' {
                    mixed += 1;
                }
                sum += perceived(cell)[1];
            }
            let wanted = 40.0 + 170.0 * (f32::from(cx) + 0.5) / 40.0;
            assert!(
                (sum / 5.0 - wanted).abs() < 7.0,
                "column {cx}: {} vs {wanted}",
                sum / 5.0
            );
        }
        assert!(
            mixed > 20,
            "a ramp between palette grays is drawn with dots ({mixed})"
        );
    }

    #[test]
    fn a_diagram_on_a_flat_background_is_not_a_photo() {
        // White page, a black line: line art, whatever the surface is.
        let mut img = RgbaImage::from_pixel(40, 80, Rgba([255, 255, 255, 255]));
        for y in 0..80 {
            img.put_pixel(13, y, Rgba([0, 0, 0, 255]));
        }
        let grid = to_grid(&DynamicImage::ImageRgba8(img), 2, 2, Some((24, 24, 28)));
        let cell = grid.cell(0, 0).unwrap();
        assert_ne!(cell.symbol, ' ');
        // Dots on the terminal's own background, the black ink lifted to be seen on it.
        assert_eq!(cell.bg, Color::Rgb(24, 24, 28));
        let Color::Indexed(n) = cell.fg else {
            panic!("ink is a palette color")
        };
        let [r, g, b] = palette_rgb(n);
        assert!(r > 100 && g > 100 && b > 100, "ink {r},{g},{b}");
        assert_eq!(grid.cell(1, 0).unwrap().symbol, ' ');
    }

    #[test]
    fn a_subject_on_a_plain_background_is_still_a_photo() {
        // 60% white backdrop, the rest a busy many-colored subject: the page
        // share alone would call it line art, the colors say it is not.
        let img = RgbaImage::from_fn(80, 40, |x, y| {
            if x < 48 {
                Rgba([255, 255, 255, 255])
            } else {
                Rgba([
                    ((x * 37 + y * 11) % 256) as u8,
                    ((x * 53 + y * 29) % 256) as u8,
                    ((x * 17 + y * 71) % 256) as u8,
                    255,
                ])
            }
        });
        let grid = to_grid(&DynamicImage::ImageRgba8(img), 20, 5, Some((24, 24, 28)));
        // The backdrop is drawn as the colored block it is, not left to the surface.
        let backdrop = grid.cell(1, 1).unwrap();
        assert_eq!(backdrop.symbol, ' ');
        assert_eq!(backdrop.bg, indexed([255.0; 3]));
        // On a 24-bit terminal the same backdrop is its own color.
        let grid = super::to_grid(
            &DynamicImage::ImageRgba8(RgbaImage::from_fn(80, 40, |x, y| {
                if x < 48 {
                    Rgba([250, 250, 245, 255])
                } else {
                    Rgba([
                        ((x * 37 + y * 11) % 256) as u8,
                        ((x * 53 + y * 29) % 256) as u8,
                        ((x * 17 + y * 71) % 256) as u8,
                        255,
                    ])
                }
            })),
            20,
            5,
            Some((24, 24, 28)),
            ColorDepth::TrueColor,
        );
        assert_eq!(grid.cell(1, 1).unwrap().bg, Color::Rgb(250, 250, 245));
    }

    #[test]
    fn a_map_with_a_faint_fill_keeps_the_surface_as_its_page() {
        // 15 of 40 columns are the bare surface, the rest a faint fill with
        // one thin light line: the fill must not become the page (which
        // would draw the bare surface as ink and the line as nothing).
        let surface = (24u8, 24, 28);
        let mut img = RgbaImage::from_fn(40, 80, |x, _| {
            if x < 15 {
                Rgba([surface.0, surface.1, surface.2, 255])
            } else {
                Rgba([40, 40, 44, 255])
            }
        });
        for y in 0..80 {
            img.put_pixel(33, y, Rgba([230, 230, 230, 255]));
        }
        let grid = to_grid(&DynamicImage::ImageRgba8(img), 2, 2, Some(surface));
        assert_eq!(
            grid.cell(0, 0).unwrap().symbol,
            ' ',
            "bare surface is blank"
        );
        assert_eq!(grid.cell(0, 0).unwrap().bg, Color::Rgb(24, 24, 28));
        // x = 33 of 40 is dot column 3 of 4: cell 1, right column.
        let line = grid.cell(1, 0).unwrap();
        assert_eq!(line.symbol as u32, 0x2800 + 0x08 + 0x10 + 0x20 + 0x80);
    }
}
