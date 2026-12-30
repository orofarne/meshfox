//! ANSI escape codes in a block's saved output (SPEC.md's "Cached output"):
//! the web UI and the TUI draw them as colors, so an exported page has to as
//! well instead of showing `[32m`. SGR becomes inline-styled `<span>`s, in
//! the same palette the web UI's parser (anser) uses; every other escape
//! sequence is dropped.

const BASIC: [(u8, u8, u8); 16] = [
    (0, 0, 0),
    (187, 0, 0),
    (0, 187, 0),
    (187, 187, 0),
    (0, 0, 187),
    (187, 0, 187),
    (0, 187, 187),
    (255, 255, 255),
    (85, 85, 85),
    (255, 85, 85),
    (0, 255, 0),
    (255, 255, 85),
    (85, 85, 255),
    (255, 85, 255),
    (85, 255, 255),
    (255, 255, 255),
];

type Rgb = (u8, u8, u8);

#[derive(Default, Clone, Copy)]
struct Style {
    fg: Option<Rgb>,
    bg: Option<Rgb>,
    bold: bool,
    dim: bool,
    italic: bool,
    underline: bool,
    reverse: bool,
    hidden: bool,
    strike: bool,
}

impl Style {
    fn css(&self) -> String {
        let (mut fg, mut bg) = (self.fg.map(color), self.bg.map(color));
        if self.reverse {
            // System colors stand in for whichever side was never set.
            (fg, bg) = (
                Some(bg.unwrap_or_else(|| "Canvas".into())),
                Some(fg.unwrap_or_else(|| "CanvasText".into())),
            );
        }
        let mut css = Vec::new();
        if let Some(fg) = fg {
            css.push(format!("color:{fg}"));
        }
        if let Some(bg) = bg {
            css.push(format!("background-color:{bg}"));
        }
        if self.bold {
            css.push("font-weight:bold".into());
        }
        if self.dim {
            css.push("opacity:0.7".into());
        }
        if self.italic {
            css.push("font-style:italic".into());
        }
        if self.hidden {
            css.push("visibility:hidden".into());
        }
        match (self.underline, self.strike) {
            (true, true) => css.push("text-decoration:underline line-through".into()),
            (true, false) => css.push("text-decoration:underline".into()),
            (false, true) => css.push("text-decoration:line-through".into()),
            (false, false) => {}
        }
        css.join(";")
    }

    /// Applies one SGR sequence's parameters (`1;38;5;208`).
    fn apply(&mut self, params: &str) {
        let mut codes = params
            .split([';', ':'])
            .map(|p| p.parse::<u16>().unwrap_or(0));
        while let Some(code) = codes.next() {
            match code {
                0 => *self = Style::default(),
                1 => self.bold = true,
                2 => self.dim = true,
                3 => self.italic = true,
                4 => self.underline = true,
                7 => self.reverse = true,
                8 => self.hidden = true,
                9 => self.strike = true,
                22 => (self.bold, self.dim) = (false, false),
                23 => self.italic = false,
                24 => self.underline = false,
                27 => self.reverse = false,
                28 => self.hidden = false,
                29 => self.strike = false,
                30..=37 => self.fg = Some(BASIC[usize::from(code - 30)]),
                38 => self.fg = extended(&mut codes),
                39 => self.fg = None,
                40..=47 => self.bg = Some(BASIC[usize::from(code - 40)]),
                48 => self.bg = extended(&mut codes),
                49 => self.bg = None,
                90..=97 => self.fg = Some(BASIC[usize::from(code - 90 + 8)]),
                100..=107 => self.bg = Some(BASIC[usize::from(code - 100 + 8)]),
                _ => {}
            }
        }
    }
}

fn color((r, g, b): Rgb) -> String {
    format!("rgb({r},{g},{b})")
}

/// The color after a `38`/`48`: `5;n` (256 colors) or `2;r;g;b`.
fn extended(codes: &mut impl Iterator<Item = u16>) -> Option<Rgb> {
    let byte = |v: Option<u16>| v.and_then(|v| u8::try_from(v).ok());
    match codes.next()? {
        5 => Some(indexed(byte(codes.next())?)),
        2 => Some((
            byte(codes.next())?,
            byte(codes.next())?,
            byte(codes.next())?,
        )),
        _ => None,
    }
}

fn indexed(n: u8) -> Rgb {
    match n {
        0..=15 => BASIC[usize::from(n)],
        16..=231 => {
            let level = |v: u8| if v == 0 { 0 } else { 55 + 40 * v };
            let n = n - 16;
            (level(n / 36), level(n / 6 % 6), level(n % 6))
        }
        _ => {
            let v = 8 + 10 * (n - 232);
            (v, v, v)
        }
    }
}

/// Splits `text` at its escape sequences: `on_text` gets the plain runs,
/// `on_sgr` the parameters of each `ESC [ … m`.
fn scan(text: &str, mut on_text: impl FnMut(&str), mut on_sgr: impl FnMut(&str)) {
    let mut rest = text;
    while let Some(start) = rest.find('\x1b') {
        on_text(&rest[..start]);
        let sequence = &rest[start + 1..];
        let mut chars = sequence.char_indices();
        let end = match chars.next() {
            // CSI: parameters, then one final byte.
            Some((_, '[')) => match chars.find(|(_, c)| ('\x40'..='\x7e').contains(c)) {
                Some((i, last)) => {
                    if last == 'm' {
                        on_sgr(&sequence[1..i]);
                    }
                    i + 1
                }
                None => sequence.len(),
            },
            // OSC (hyperlinks, titles): up to BEL or `ESC \`.
            Some((_, ']')) => match chars.find(|(_, c)| matches!(c, '\x07' | '\x1b')) {
                Some((i, '\x07')) => i + 1,
                Some((i, _)) => (i + 2).min(sequence.len()),
                None => sequence.len(),
            },
            Some((i, c)) => i + c.len_utf8(),
            None => 0,
        };
        rest = sequence.get(end..).unwrap_or_default();
    }
    on_text(rest);
}

pub(crate) fn strip(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    scan(text, |plain| out.push_str(plain), |_| {});
    out
}

/// Escaped HTML for `text`, its colors and styles as inline-styled spans.
pub(crate) fn to_html(text: &str) -> String {
    let style = std::cell::Cell::new(Style::default());
    let mut out = String::with_capacity(text.len());
    scan(
        text,
        |plain| {
            if plain.is_empty() {
                return;
            }
            let css = style.get().css();
            let plain = crate::escape_html_text(plain);
            if css.is_empty() {
                out.push_str(&plain);
            } else {
                out.push_str(&format!("<span style=\"{css}\">{plain}</span>"));
            }
        },
        |params| {
            let mut next = style.get();
            next.apply(params);
            style.set(next);
        },
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sgr_becomes_spans_and_the_text_is_escaped() {
        assert_eq!(
            to_html("a \x1b[1;32m<b>\x1b[0m c"),
            "a <span style=\"color:rgb(0,187,0);font-weight:bold\">&lt;b&gt;</span> c"
        );
        assert_eq!(
            to_html("\x1b[38;5;208mx\x1b[39m\x1b[48;2;1;2;3my"),
            "<span style=\"color:rgb(255,135,0)\">x</span>\
             <span style=\"background-color:rgb(1,2,3)\">y</span>"
        );
    }

    #[test]
    fn other_sequences_and_broken_ones_are_dropped() {
        assert_eq!(strip("\x1b[2Ka\x1b]8;;http://x\x1b\\b\x1b]0;t\x07c"), "abc");
        assert_eq!(strip("a\x1b[12"), "a");
        assert_eq!(strip("a\x1b"), "a");
        assert_eq!(strip("é\x1béz"), "éz");
    }
}
