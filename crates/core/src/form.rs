//! Parsing a `` ```form `` fence's own body — see SPEC.md's "Form fences".
//!
//! A `form` fence (`crate::exec::FORM_LANG`) is a non-executing runnable
//! fence, same family as a `button` fence: its body is never run as code.
//! Instead it's a line-based list of `field var="NAME" [label="..."]`
//! entries, one per line, referencing *existing* `meshfox:var` declarations
//! (see `crate::vars`) rather than a parallel schema — same
//! "one line, one item" convention `meshfox:edge` already uses, just inside
//! a fence body instead of an HTML comment. The fence's own `name=`/`send=`
//! attributes live on its info string, parsed by `crate::fence` like any
//! other runnable fence's attributes — this module only parses the body.

use thiserror::Error;

/// One `field var="NAME" [label="..."]` line in a `form` fence's body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormField {
    /// The `meshfox:var` this field sets — validated in scope (and against
    /// `from=`-computed vars) by `crate::vars::validate_var_scope`, not
    /// here; this module only parses syntax.
    pub var: String,
    /// `label="..."` — display text for this field; falls back to the
    /// referenced variable's own `prompt`/`name` when omitted (same
    /// fallback shape `crate::vars::VarDecl::prompt` already has relative
    /// to `name`).
    pub label: Option<String>,
    /// bare `keep` flag — this field survives the form's `reset` (the
    /// automatic one after Send); an explicit Reset button press clears it
    /// along with every other field. See SPEC.md's "Form fences".
    pub keep: bool,
}

/// A fully-parsed `form` fence: its own `name`/`send` (read straight off
/// the fence's `attrs`/`code`, same as `button`'s own caption convention)
/// plus its body's `field` list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormBlock {
    pub name: String,
    /// `send="..."` — the Send button's caption. Falls back to a plain
    /// `"Send"` when omitted.
    pub send: Option<String>,
    /// bare `reset` flag on the fence's info string — after a Send whose
    /// `autorun` blocks all finished with exit 0, every field that isn't
    /// `keep` goes back to its declared default.
    pub reset: bool,
    /// `cancel="..."` — the Cancel button's caption, shown while a run is
    /// parked on this form. Falls back to a plain `"Cancel"` when omitted.
    pub cancel: Option<String>,
    /// Explanatory `text "..."` lines, in document order. A form with text
    /// and no fields is a pure pause: "do the thing, then continue".
    pub text: Vec<String>,
    pub fields: Vec<FormField>,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum FormError {
    #[error("a form fence is missing its required name= attribute")]
    MissingName,
    #[error("a `field` line has no var= attribute: {0:?}")]
    EmptyFieldVar(String),
    #[error("form {0:?} has two `field` lines for the same variable {1:?}")]
    DuplicateFieldVar(String, String),
    #[error("form {0:?} body has a line that isn't a `field ...` entry (and isn't blank): {1:?}")]
    UnexpectedLine(String, String),
}

/// Parses a `form` fence's own body (`CodeBlock::code`) into its `field`
/// list, in document order. A blank line is ignored (for readability,
/// mirroring how blank lines between `meshfox:edge` comments are already
/// harmless); any other non-`field` line is a parse error — there's nothing
/// else a form fence's body is for.
pub fn parse_form_body(form_name: &str, code: &str) -> Result<Vec<FormField>, FormError> {
    parse_form_content(form_name, code).map(|(_, fields)| fields)
}

/// Like [`parse_form_body`], also returning the `text "..."` lines. A `text`
/// argument is a JSON string literal (`text "Edit \"out.csv\""`), or the
/// rest of the line verbatim when it isn't quoted.
pub fn parse_form_content(
    form_name: &str,
    code: &str,
) -> Result<(Vec<String>, Vec<FormField>), FormError> {
    let mut text = Vec::new();
    let mut fields = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for line in code.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("text") {
            if rest.is_empty() || rest.starts_with(char::is_whitespace) {
                let arg = rest.trim();
                let line = if arg.starts_with('"') {
                    serde_json::from_str::<String>(arg).map_err(|_| {
                        FormError::UnexpectedLine(form_name.to_string(), trimmed.to_string())
                    })?
                } else {
                    arg.to_string()
                };
                text.push(line);
                continue;
            }
        }
        let rest = match trimmed.strip_prefix("field") {
            Some(r) if r.is_empty() || r.starts_with(char::is_whitespace) => r,
            _ => {
                return Err(FormError::UnexpectedLine(
                    form_name.to_string(),
                    trimmed.to_string(),
                ))
            }
        };
        let attrs = crate::attrs::parse_attrs(rest);
        let var = attrs
            .get("var")
            .cloned()
            .ok_or_else(|| FormError::EmptyFieldVar(trimmed.to_string()))?;
        if !seen.insert(var.clone()) {
            return Err(FormError::DuplicateFieldVar(form_name.to_string(), var));
        }
        fields.push(FormField {
            var,
            label: attrs.get("label").cloned(),
            keep: attrs.get("keep").is_some_and(|v| v != "false"),
        });
    }
    Ok((text, fields))
}

/// Builds a `FormBlock` from an already-scanned `form`-lang `CodeBlock`
/// (`crate::exec::is_form(&block.lang)` — caller's own responsibility to
/// check, same as every other lang-specific reader in this crate, e.g.
/// `crate::exec::is_button`).
pub fn form_block(block: &crate::fence::CodeBlock) -> Result<FormBlock, FormError> {
    let name = block.name.clone().ok_or(FormError::MissingName)?;
    let (text, fields) = parse_form_content(&name, &block.code)?;
    Ok(FormBlock {
        name,
        send: block.attrs.get("send").cloned(),
        reset: block.attrs.get("reset").is_some_and(|v| v != "false"),
        cancel: block.attrs.get("cancel").cloned(),
        text,
        fields,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fence::scan_code_blocks;

    fn scan_one(md: &str) -> crate::fence::CodeBlock {
        scan_code_blocks(md).remove(0)
    }

    #[test]
    fn parses_fields_in_order_with_optional_labels() {
        let md = concat!(
            "```form name=\"pick-region\" send=\"Apply\"\n",
            "field var=\"INSTALL_PATH\"\n",
            "field var=\"REGION\" label=\"AWS Region\"\n",
            "```\n",
        );
        let block = scan_one(md);
        let form = form_block(&block).unwrap();
        assert_eq!(form.name, "pick-region");
        assert_eq!(form.send, Some("Apply".to_string()));
        assert_eq!(
            form.fields,
            vec![
                FormField {
                    var: "INSTALL_PATH".to_string(),
                    label: None,
                    keep: false
                },
                FormField {
                    var: "REGION".to_string(),
                    label: Some("AWS Region".to_string()),
                    keep: false
                },
            ]
        );
    }

    #[test]
    fn reset_and_keep_flags_are_parsed() {
        let md = concat!(
            "```form name=\"f\" send=\"Go\" reset\n",
            "field var=\"A\" keep\n",
            "field var=\"B\" keep=\"false\"\n",
            "field var=\"C\"\n",
            "```\n",
        );
        let form = form_block(&scan_one(md)).unwrap();
        assert!(form.reset);
        let keeps: Vec<bool> = form.fields.iter().map(|f| f.keep).collect();
        assert_eq!(keeps, vec![true, false, false]);
    }

    #[test]
    fn reset_defaults_to_off() {
        let form = form_block(&scan_one("```form name=\"f\"\nfield var=\"X\"\n```\n")).unwrap();
        assert!(!form.reset);
    }

    #[test]
    fn send_defaults_to_none_when_omitted() {
        let md = "```form name=\"f\"\nfield var=\"X\"\n```\n";
        let form = form_block(&scan_one(md)).unwrap();
        assert_eq!(form.send, None);
    }

    #[test]
    fn blank_lines_between_fields_are_ignored() {
        let md = concat!(
            "```form name=\"f\"\n",
            "field var=\"A\"\n",
            "\n",
            "field var=\"B\"\n",
            "```\n",
        );
        let form = form_block(&scan_one(md)).unwrap();
        assert_eq!(form.fields.len(), 2);
    }

    #[test]
    fn empty_fields_list_is_allowed() {
        let md = "```form name=\"confirm-only\" send=\"Go\"\n```\n";
        let form = form_block(&scan_one(md)).unwrap();
        assert_eq!(form.fields, vec![]);
    }

    #[test]
    fn rejects_a_field_line_with_no_var() {
        let md = "```form name=\"f\"\nfield label=\"oops\"\n```\n";
        let err = form_block(&scan_one(md)).unwrap_err();
        assert!(matches!(err, FormError::EmptyFieldVar(_)));
    }

    #[test]
    fn rejects_duplicate_var_across_two_fields() {
        let md = "```form name=\"f\"\nfield var=\"X\"\nfield var=\"X\"\n```\n";
        let err = form_block(&scan_one(md)).unwrap_err();
        assert_eq!(
            err,
            FormError::DuplicateFieldVar("f".to_string(), "X".to_string())
        );
    }

    #[test]
    fn text_lines_are_collected_and_a_form_may_be_text_only() {
        let md = concat!(
            "```form name=\"f\" cancel=\"Abort\"\n",
            "text \"Edit \\\"out.csv\\\" first\"\n",
            "text plain line\n",
            "```\n",
        );
        let form = form_block(&scan_one(md)).unwrap();
        assert_eq!(form.text, vec!["Edit \"out.csv\" first", "plain line"]);
        assert_eq!(form.cancel.as_deref(), Some("Abort"));
        assert!(form.fields.is_empty());
    }

    #[test]
    fn rejects_a_non_field_line() {
        let md = "```form name=\"f\"\nnot a field line\n```\n";
        let err = form_block(&scan_one(md)).unwrap_err();
        assert!(matches!(err, FormError::UnexpectedLine(_, _)));
    }

    #[test]
    fn rejects_a_form_fence_with_no_name() {
        // `scan_code_blocks` itself already requires `name=` to produce a
        // `CodeBlock` at all (same as every other runnable fence), so
        // `form_block`'s own `MissingName` only matters for a hand-built
        // `CodeBlock` that skipped that filter -- exercised directly here.
        let block = crate::fence::CodeBlock {
            arguments: Default::default(),
            argument_types: Default::default(),
            lang: crate::exec::FORM_LANG.to_string(),
            name: None,
            cache: false,
            default: false,
            tty: false,
            autoclose: false,
            service: false,
            always: false,
            autorun: false,
            render: None,
            fold: false,
            deps: Vec::new(),
            env: Vec::new(),
            interpreter: None,
            attrs: std::collections::HashMap::new(),
            code: String::new(),
            extends: Vec::new(),
            inherited: String::new(),
            argv: Vec::new(),
            target: None,
            span: 0..0,
        };
        assert_eq!(form_block(&block).unwrap_err(), FormError::MissingName);
    }
}
