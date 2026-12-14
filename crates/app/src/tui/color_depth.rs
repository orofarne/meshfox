//! How many colors the terminal can show, for drawing pictures (the Braille
//! mode in `braille.rs`): 24-bit color where there is, the 256-color palette
//! (dithered) where there is not, and the sixteen ANSI colors at the bottom.
//!
//! No single signal is reliable, so they are asked in order of cost:
//!
//! 1. `MESHFOX_IMAGE_COLORS`, else `[tui] image_colors` in the config
//!    (`auto`, `truecolor`, `256`, `16`), decides when set.
//! 2. `COLORTERM=truecolor|24bit`, or a `TERM` that says so (`*-direct`,
//!    `*truecolor`, kitty, ghostty, alacritty, foot, wezterm).
//! 3. `TERM_PROGRAM` of terminals known to do 24-bit color (iTerm2, WezTerm,
//!    Ghostty, VS Code) or known not to (Apple's Terminal: 256 colors only).
//! 4. The terminal itself, with the probe `terminal_colors` sends at startup:
//!    set a 24-bit color, read the setting back (DECRQSS). Needed under ssh and
//!    most of all in tmux, which drop `COLORTERM`.
//! 5. `TERM` containing `256color` means 256 colors, otherwise sixteen.
//!
//! `TERM=xterm-256color` alone never rules truecolor out: iTerm2 sets it
//! together with `COLORTERM=truecolor`.

use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorDepth {
    /// Any `Color::Rgb`.
    TrueColor,
    /// The 6×6×6 cube and 24 grays of the xterm palette (16..=255).
    Palette256,
    /// The sixteen ANSI colors (0..=15).
    Ansi16,
}

/// The environment variables detection reads.
#[derive(Default)]
pub struct Env<'a> {
    pub colorterm: Option<&'a str>,
    pub term: Option<&'a str>,
    pub term_program: Option<&'a str>,
}

/// `MESHFOX_IMAGE_COLORS`: `Ok(None)` for unset, empty or `auto`.
pub fn parse_override(value: Option<&str>) -> Result<Option<ColorDepth>, String> {
    match value.map(str::trim) {
        None | Some("" | "auto") => Ok(None),
        Some("truecolor" | "24bit") => Ok(Some(ColorDepth::TrueColor)),
        Some("256") => Ok(Some(ColorDepth::Palette256)),
        Some("16") => Ok(Some(ColorDepth::Ansi16)),
        Some(other) => Err(format!(
            "invalid MESHFOX_IMAGE_COLORS={other:?}; expected auto, truecolor, 256, or 16"
        )),
    }
}

/// The depth for these variables. `probe` is the terminal's own answer to the
/// 24-bit probe: `Some(true)` it does it, `Some(false)` it says it does not,
/// `None` it did not answer (or was not asked).
pub fn detect(env: &Env, probe: Option<bool>) -> ColorDepth {
    let term = env.term.unwrap_or("");
    if matches!(env.colorterm, Some("truecolor" | "24bit"))
        || term.ends_with("-direct")
        || [
            "truecolor",
            "kitty",
            "ghostty",
            "alacritty",
            "foot",
            "wezterm",
        ]
        .iter()
        .any(|name| term.contains(name))
    {
        return ColorDepth::TrueColor;
    }
    match env.term_program {
        Some("iTerm.app" | "WezTerm" | "ghostty" | "vscode") => return ColorDepth::TrueColor,
        Some("Apple_Terminal") => return ColorDepth::Palette256,
        _ => {}
    }
    if probe == Some(true) {
        return ColorDepth::TrueColor;
    }
    if term.contains("256color") {
        ColorDepth::Palette256
    } else {
        ColorDepth::Ansi16
    }
}

/// Checks `MESHFOX_IMAGE_COLORS` once at startup, so a typo is an error there
/// and not a silently different picture.
pub fn check_override() -> Result<(), String> {
    match std::env::var("MESHFOX_IMAGE_COLORS") {
        Ok(value) => parse_override(Some(&value)).map(|_| ()),
        Err(std::env::VarError::NotPresent) => Ok(()),
        Err(std::env::VarError::NotUnicode(_)) => {
            Err("MESHFOX_IMAGE_COLORS must be valid Unicode".into())
        }
    }
}

static DEPTH: OnceLock<ColorDepth> = OnceLock::new();
static CONFIGURED: OnceLock<Option<ColorDepth>> = OnceLock::new();

/// The `[tui] image_colors` setting the worker reported (the environment
/// override still wins). Call before the first `current()`.
pub fn set_configured(value: Option<&str>) {
    let _ = CONFIGURED.set(parse_override(value).ok().flatten());
}

/// The terminal's color depth, worked out on first use (after the startup
/// probe has run) and kept for the life of the process.
pub fn current() -> ColorDepth {
    *DEPTH.get_or_init(|| {
        let forced = std::env::var("MESHFOX_IMAGE_COLORS")
            .ok()
            .and_then(|v| parse_override(Some(&v)).ok().flatten());
        forced
            .or_else(|| CONFIGURED.get().copied().flatten())
            .unwrap_or_else(|| {
                let var = |name: &str| std::env::var(name).ok();
                let (colorterm, term, term_program) =
                    (var("COLORTERM"), var("TERM"), var("TERM_PROGRAM"));
                detect(
                    &Env {
                        colorterm: colorterm.as_deref(),
                        term: term.as_deref(),
                        term_program: term_program.as_deref(),
                    },
                    super::terminal_colors::truecolor_probe(),
                )
            })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn some(s: &str) -> Option<&str> {
        (!s.is_empty()).then_some(s)
    }

    fn depth(colorterm: &str, term: &str, term_program: &str, probe: Option<bool>) -> ColorDepth {
        detect(
            &Env {
                colorterm: some(colorterm),
                term: some(term),
                term_program: some(term_program),
            },
            probe,
        )
    }

    #[test]
    fn colorterm_and_the_term_name_say_truecolor() {
        use ColorDepth::*;
        assert_eq!(depth("truecolor", "xterm-256color", "", None), TrueColor);
        assert_eq!(depth("24bit", "", "", None), TrueColor);
        assert_eq!(depth("", "xterm-direct", "", None), TrueColor);
        assert_eq!(depth("", "xterm-kitty", "", None), TrueColor);
        assert_eq!(depth("", "alacritty", "", None), TrueColor);
    }

    #[test]
    fn xterm_256color_alone_is_not_a_reason_to_drop_truecolor() {
        use ColorDepth::*;
        // iTerm2 sets TERM=xterm-256color; its TERM_PROGRAM is what says so.
        assert_eq!(depth("", "xterm-256color", "iTerm.app", None), TrueColor);
        assert_eq!(depth("", "xterm-256color", "WezTerm", None), TrueColor);
        assert_eq!(depth("", "xterm-256color", "vscode", None), TrueColor);
        // Apple's Terminal is 256 colors, whatever else is claimed.
        assert_eq!(
            depth("", "xterm-256color", "Apple_Terminal", None),
            Palette256
        );
    }

    #[test]
    fn the_probe_decides_what_the_environment_does_not() {
        use ColorDepth::*;
        // ssh / tmux: COLORTERM is gone, the terminal itself answers.
        assert_eq!(depth("", "xterm-256color", "", Some(true)), TrueColor);
        assert_eq!(depth("", "xterm-256color", "", Some(false)), Palette256);
        assert_eq!(depth("", "xterm-256color", "", None), Palette256);
        assert_eq!(depth("", "screen-256color", "", None), Palette256);
    }

    #[test]
    fn without_any_hint_there_are_sixteen_colors() {
        use ColorDepth::*;
        assert_eq!(depth("", "xterm", "", None), Ansi16);
        assert_eq!(depth("", "linux", "", None), Ansi16);
        assert_eq!(depth("", "", "", None), Ansi16);
        assert_eq!(depth("", "xterm", "", Some(true)), TrueColor);
    }

    #[test]
    fn the_override_values() {
        assert_eq!(parse_override(None), Ok(None));
        assert_eq!(parse_override(Some("")), Ok(None));
        assert_eq!(parse_override(Some("auto")), Ok(None));
        assert_eq!(
            parse_override(Some("truecolor")),
            Ok(Some(ColorDepth::TrueColor))
        );
        assert_eq!(
            parse_override(Some("24bit")),
            Ok(Some(ColorDepth::TrueColor))
        );
        assert_eq!(
            parse_override(Some("256")),
            Ok(Some(ColorDepth::Palette256))
        );
        assert_eq!(parse_override(Some("16")), Ok(Some(ColorDepth::Ansi16)));
        assert!(parse_override(Some("rgb"))
            .unwrap_err()
            .contains("MESHFOX_IMAGE_COLORS"));
    }
}
