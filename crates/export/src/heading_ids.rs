//! `id`s for the headings of a plain Markdown page, the ones GitHub gives the
//! same file, so a link written for one works on the other. A canvas page
//! anchors its nodes (`#node-<id>`) instead.

use std::collections::HashMap;

use pulldown_cmark::{Event, Tag, TagEnd};

/// Ids the page already uses for something else: the template's own, and the
/// ones Paper's contents panel creates in the browser.
const TAKEN: [&str; 5] = [
    "content",
    "node-document",
    "mesh-edge-data",
    "contents-panel",
    "contents-heading",
];

/// GitHub's rule: lower case; letters, digits, `-` and `_` stay; every space
/// becomes a hyphen; everything else goes.
pub fn slug(text: &str) -> String {
    let slug: String = text
        .trim()
        .to_lowercase()
        .chars()
        .filter_map(|c| match c {
            ' ' => Some('-'),
            // Combining marks belong to the letter before them.
            '-' | '_' | '\u{300}'..='\u{36f}' => Some(c),
            c => c.is_alphanumeric().then_some(c),
        })
        .collect();
    if slug.is_empty() {
        "section".to_string()
    } else {
        slug
    }
}

/// Hands out ids, each once: a repeat gets `-1`, `-2`, ...
pub struct Ids {
    used: HashMap<String, u32>,
}

impl Ids {
    pub fn new() -> Self {
        Ids {
            used: TAKEN.iter().map(|id| (id.to_string(), 0)).collect(),
        }
    }

    pub fn take(&mut self, text: &str) -> String {
        let base = slug(text);
        let mut id = base.clone();
        while self.used.contains_key(&id) {
            let count = self.used.entry(base.clone()).or_insert(0);
            *count += 1;
            id = format!("{base}-{count}");
        }
        self.used.insert(id.clone(), 0);
        id
    }

    /// Gives every heading in `events` its id, from the text a reader sees.
    pub fn assign(&mut self, events: &mut [Event<'_>]) {
        for event in events.iter() {
            if let Event::Start(Tag::FootnoteDefinition(label)) = event {
                self.used.insert(label.to_string(), 0);
            }
        }
        let mut i = 0;
        while i < events.len() {
            if !matches!(events[i], Event::Start(Tag::Heading { .. })) {
                i += 1;
                continue;
            }
            let mut text = String::new();
            let mut images = 0;
            for event in &events[i + 1..] {
                match event {
                    Event::End(TagEnd::Heading(_)) => break,
                    Event::Start(Tag::Image { .. }) => images += 1,
                    Event::End(TagEnd::Image) => images -= 1,
                    Event::Text(t) | Event::Code(t) | Event::InlineMath(t) if images == 0 => {
                        text.push_str(t)
                    }
                    Event::SoftBreak | Event::HardBreak => text.push(' '),
                    _ => {}
                }
            }
            if let Event::Start(Tag::Heading { id, .. }) = &mut events[i] {
                *id = Some(self.take(&text).into());
            }
            i += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pulldown_cmark::{html, Options, Parser};

    fn ids_of(markdown: &str) -> Vec<String> {
        let mut events: Vec<Event> = Parser::new_ext(markdown, Options::ENABLE_FOOTNOTES).collect();
        Ids::new().assign(&mut events);
        let mut out = String::new();
        html::push_html(&mut out, events.into_iter());
        out.split(" id=\"")
            .skip(1)
            .map(|rest| rest.split('"').next().unwrap().to_string())
            .collect()
    }

    #[test]
    fn slugs_follow_github() {
        for (text, expected) in [
            ("NodeView", "nodeview"),
            ("What is it, really?", "what-is-it-really"),
            ("A & B", "a--b"),
            ("snake_case-and dash", "snake_case-and-dash"),
            ("Ещё раз: Ёлка", "ещё-раз-ёлка"),
            ("版本 2.0", "版本-20"),
            ("?!", "section"),
        ] {
            assert_eq!(slug(text), expected, "{text}");
        }
    }

    #[test]
    fn repeats_and_taken_ids_get_a_number() {
        assert_eq!(
            ids_of("## Setup\n\n## Setup\n\n## Setup-1\n\n## Setup\n"),
            ["setup", "setup-1", "setup-1-1", "setup-2"]
        );
        assert_eq!(ids_of("## Content\n"), ["content-1"]);
    }

    #[test]
    fn inline_code_links_and_images_read_as_their_text() {
        assert_eq!(
            ids_of("## The `run` *command* [here](x) ![logo](y.png)\n"),
            ["the-run-command-here"]
        );
    }

    #[test]
    fn a_footnote_keeps_its_own_id() {
        assert_eq!(
            ids_of("## note[^note]\n\n[^note]: text\n"),
            ["note-1", "note"]
        );
    }
}
