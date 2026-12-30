//! The typed side of a block's variables (SPEC.md's "Typed values"):
//! `MESHFOX_ENV_JSON` carries what the environment can only hold as text,
//! and `MESHFOX_VARS_OUT_JSON` takes computed values back the same way.

use crate::fence::CodeBlock;
use crate::vars::{VarDecl, VarType};
use crate::{listvars, nullable};
use serde_json::{Map, Number, Value};
use std::collections::HashMap;

pub const ENV_JSON_ENV: &str = "MESHFOX_ENV_JSON";

/// One environment variable is limited by the OS (about 128 KiB on Linux).
/// Past this the block still runs, without the JSON.
pub const ENV_JSON_LIMIT: usize = 96 * 1024;

fn scalar(text: &str, var_type: VarType) -> Value {
    match var_type {
        VarType::Int => text
            .parse::<i64>()
            .map_or_else(|_| text.into(), |n| Value::Number(Number::from(n))),
        VarType::Bool => match text {
            "true" => true.into(),
            "false" => false.into(),
            _ => text.into(),
        },
        _ => text.into(),
    }
}

/// `stored` (a variable's value in its text form) as JSON of its type.
fn typed(stored: &str, var_type: VarType, of: VarType) -> Value {
    let Some(text) = nullable::decode(stored) else {
        return Value::Null;
    };
    if var_type == VarType::List {
        if let Ok(items) = listvars::parse_list(text) {
            return items.iter().map(|item| scalar(item, of)).collect();
        }
    }
    scalar(text, var_type)
}

/// The JSON object for `block`: every `env=` entry and argument under the
/// name the block knows it by. A list is a list whatever `|format` its
/// environment variable was asked for in.
pub fn env_json(block: &CodeBlock, values: &HashMap<String, String>, decls: &[VarDecl]) -> String {
    let argument_type = |name: &str| {
        block
            .argument_types
            .get(name)
            .and_then(|t| VarType::parse(t))
    };
    let mut out = Map::new();
    for env in &block.env {
        let Some(stored) = block
            .arguments
            .get(&env.var_name)
            .or_else(|| values.get(&env.var_name))
        else {
            continue;
        };
        let decl = decls.iter().find(|d| d.name == env.var_name);
        let var_type = argument_type(&env.var_name)
            .or_else(|| decl.map(|d| d.var_type))
            .unwrap_or(VarType::String);
        let of = decl.and_then(|d| d.of).unwrap_or(VarType::String);
        out.insert(env.local_name.clone(), typed(stored, var_type, of));
    }
    for (name, stored) in &block.arguments {
        let var_type = argument_type(name).unwrap_or(VarType::String);
        out.insert(name.clone(), typed(stored, var_type, VarType::String));
    }
    Value::Object(out).to_string()
}

/// A `MESHFOX_VARS_OUT_JSON` object as the text values the rest of meshfox
/// works with.
pub(crate) fn parse_outputs(contents: &str) -> Result<HashMap<String, String>, String> {
    if contents.trim().is_empty() {
        return Ok(HashMap::new());
    }
    let object: Map<String, Value> =
        serde_json::from_str(contents).map_err(|e| format!("not a JSON object: {e}"))?;
    let text = |value: &Value| match value {
        Value::String(s) => Some(s.clone()),
        Value::Bool(b) => Some(b.to_string()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    };
    object
        .into_iter()
        .map(|(name, value)| {
            let stored = match &value {
                Value::Null => Some(nullable::NULL.to_string()),
                Value::Array(items) => items
                    .iter()
                    .map(text)
                    .collect::<Option<Vec<_>>>()
                    .map(|items| listvars::to_json(&items)),
                other => text(other).map(|s| nullable::escape(&s).into_owned()),
            };
            match stored {
                Some(stored) => Ok((name, stored)),
                None => Err(format!(
                    "{name:?}: expected a string, number, boolean, null or a list of them"
                )),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outputs_become_the_text_form_of_each_value() {
        let out = parse_outputs(
            r#"{"n":3,"b":true,"x":null,"s":"  two\nlines ","at":"@null","l":["a b",1,false]}"#,
        )
        .unwrap();
        assert_eq!(out["n"], "3");
        assert_eq!(out["b"], "true");
        assert_eq!(out["x"], "@null");
        assert_eq!(out["s"], "  two\nlines ");
        assert_eq!(out["at"], "@@null");
        assert_eq!(out["l"], r#"["a b","1","false"]"#);
        assert!(parse_outputs("").unwrap().is_empty());
        for bad in [
            "[1]",
            "{\"a\":{}}",
            "{\"a\":[null]}",
            "{\"a\":[[1]]}",
            "nope",
        ] {
            assert!(parse_outputs(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn typed_values_decode_the_nullable_form() {
        assert_eq!(typed("@null", VarType::Int, VarType::String), Value::Null);
        assert_eq!(typed("@@null", VarType::String, VarType::String), "@null");
        assert_eq!(
            typed(r#"["1","2"]"#, VarType::List, VarType::Int),
            serde_json::json!([1, 2])
        );
        assert_eq!(
            typed("2026-12-30", VarType::Date, VarType::String),
            "2026-12-30"
        );
    }
}
