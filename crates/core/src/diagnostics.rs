//! Non-failing validation diagnostics with stable machine-readable codes.
use std::collections::HashMap;

use crate::{Canvas, VarDecl, VarType, VarsError};

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Warning {
    pub code: &'static str,
    pub node_id: String,
    pub message: String,
}

pub fn warnings(canvas: &Canvas) -> Result<Vec<Warning>, VarsError> {
    let decls = crate::vars::declared_vars(canvas)?;
    let by_name: HashMap<&str, &VarDecl> = decls.iter().map(|d| (d.name.as_str(), d)).collect();
    let mut out = Vec::new();
    for node in &canvas.nodes {
        for name in crate::vars::deprecated_session_vars(node.own_text()) {
            out.push(Warning {
                code: "deprecated-session",
                node_id: node.id.clone(),
                message: format!(
                    "{name}: the `session` flag is deprecated, write `ephemeral` instead"
                ),
            });
        }
        if let Some(target) = &node.target {
            for decl in decls
                .iter()
                .filter(|d| d.ephemeral && matches!(d.var_type, VarType::Dir | VarType::File))
            {
                let references = crate::dirvars::expand_target(
                    target,
                    &HashMap::from([(decl.name.clone(), String::new())]),
                    None,
                ) != *target;
                if references {
                    out.push(Warning {
                        code: "ephemeral-target",
                        node_id: node.id.clone(),
                        message: format!(
                            "the target uses {}, which is `ephemeral`: there is no remembered \
                             value to preview it with",
                            decl.name
                        ),
                    });
                }
            }
        }
        for block in node.runnable_blocks() {
            if !crate::exec::is_form(&block.lang) {
                continue;
            }
            // A form with bad syntax is reported by `deps::validate`.
            let Ok(form) = crate::form::form_block(&block) else {
                continue;
            };
            for field in form.fields.iter().filter(|f| f.keep) {
                if by_name.get(field.var.as_str()).is_some_and(|d| d.ephemeral) {
                    out.push(Warning {
                        code: "ephemeral-keep",
                        node_id: node.id.clone(),
                        message: format!(
                            "{}: `keep` has no effect on an `ephemeral` variable",
                            field.var
                        ),
                    });
                }
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vars;

    #[test]
    fn node_scoped_variables_do_not_warn() {
        let canvas = Canvas::from_markdown("<!-- meshfox:canvas -->\n# Root\n<!-- meshfox:node id=\"root\" -->\n<!-- meshfox:var name=\"GLOBAL\" default=\"a\" -->\n## Child\n<!-- meshfox:node id=\"child\" -->\n<!-- meshfox:var name=\"LOCAL\" default=\"b\" -->\n").unwrap();
        assert!(warnings(&canvas).unwrap().is_empty());
        assert_eq!(vars::declared_vars(&canvas).unwrap().len(), 2);
    }

    #[test]
    fn warns_about_the_deprecated_flag_keep_and_targets() {
        let canvas = Canvas::from_markdown(concat!(
            "<!-- meshfox:canvas -->\n# Root\n<!-- meshfox:node id=\"root\" -->\n",
            "<!-- meshfox:var name=\"OLD\" session -->\n",
            "<!-- meshfox:var name=\"OUT\" type=\"dir\" ephemeral -->\n\n",
            "```form name=\"f\"\nfield var=\"OLD\" keep\n```\n\n",
            "## Out\n<!-- meshfox:node id=\"out\" type=\"file\" -->\n[out]($OUT/a.txt)\n",
        ))
        .unwrap();
        let codes: Vec<_> = warnings(&canvas)
            .unwrap()
            .into_iter()
            .map(|w| w.code)
            .collect();
        assert_eq!(
            codes,
            ["deprecated-session", "ephemeral-keep", "ephemeral-target"]
        );
    }
}
