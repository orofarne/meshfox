//! `nullable` variables and the `@null` encoding (SPEC.md, "Nullable
//! variables").

use meshfox_core::{declared_vars, map_block_env, process_env, vars::resolve, Canvas, VarCache};
use std::collections::HashMap;
use std::ffi::OsString;

fn canvas(body: &str) -> Canvas {
    Canvas::from_markdown(&format!("<!-- meshfox:canvas -->\n# t\n\n{body}\n")).unwrap()
}

fn set(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

#[test]
fn only_a_bare_default_null_means_no_value() {
    let decls = declared_vars(&canvas(
        "<!-- meshfox:var name=\"MFX_A\" nullable default=null -->\n\
         <!-- meshfox:var name=\"MFX_B\" nullable default=\"null\" -->\n\
         <!-- meshfox:var name=\"MFX_C\" default=null -->\n\
         <!-- meshfox:var name=\"MFX_D\" nullable -->",
    ))
    .unwrap();
    let r = resolve(&decls, &HashMap::new(), &VarCache::in_memory(), &set(&[]));
    assert_eq!(r.values["MFX_A"], "@null");
    assert_eq!(r.values["MFX_B"], "null");
    assert_eq!(r.values["MFX_C"], "null");
    // `nullable` alone doesn't answer the question.
    assert_eq!(r.missing.len(), 1);
    assert_eq!(r.missing[0].name, "MFX_D");
}

#[test]
fn null_is_accepted_by_every_type_of_a_nullable_variable_only() {
    for ty in [
        "string",
        "int",
        "bool",
        "dir",
        "file",
        "date",
        "datetime",
        "list",
        "select\" choices=\"a",
    ] {
        let nullable = declared_vars(&canvas(&format!(
            "<!-- meshfox:var name=\"MFX_V\" type=\"{ty}\" nullable -->"
        )))
        .unwrap();
        let r = resolve(
            &nullable,
            &set(&[("MFX_V", "@null")]),
            &VarCache::in_memory(),
            &set(&[]),
        );
        assert!(r.invalid.is_empty(), "{ty}: {:?}", r.invalid);
        assert_eq!(r.values["MFX_V"], "@null", "{ty}");

        let strict = declared_vars(&canvas(&format!(
            "<!-- meshfox:var name=\"MFX_V\" type=\"{ty}\" -->"
        )))
        .unwrap();
        let r = resolve(
            &strict,
            &set(&[("MFX_V", "@null")]),
            &VarCache::in_memory(),
            &set(&[]),
        );
        assert_eq!(r.invalid.len(), 1, "{ty}");
    }
}

#[test]
fn an_explicit_null_does_not_fall_through_to_the_default() {
    let decls = declared_vars(&canvas(
        "<!-- meshfox:var name=\"MFX_V\" type=\"int\" nullable default=\"4\" -->",
    ))
    .unwrap();
    let r = resolve(
        &decls,
        &set(&[("MFX_V", "@null")]),
        &VarCache::in_memory(),
        &set(&[]),
    );
    assert_eq!(r.values["MFX_V"], "@null");
}

#[test]
fn a_null_local_is_removed_from_the_block_environment() {
    let canvas = canvas(
        "<!-- meshfox:var name=\"MFX_N\" nullable default=null -->\n\
         <!-- meshfox:var name=\"MFX_S\" default=\"@@null\" -->\n\n\
         ```bash name=\"b\" env=\"MFX_N,MFX_S\"\ntrue\n```",
    );
    let decls = declared_vars(&canvas).unwrap();
    let r = resolve(&decls, &HashMap::new(), &VarCache::in_memory(), &set(&[]));
    let block = canvas.nodes[0].runnable_blocks().remove(0);
    let env = process_env::prepare(None, map_block_env(&block.env, &r.values), &[]);
    assert!(env.remove.contains(&OsString::from("MFX_N")));
    let values: HashMap<OsString, OsString> = env.values.into_iter().collect();
    assert!(!values.contains_key(&OsString::from("MFX_N")));
    assert_eq!(values[&OsString::from("MFX_S")], "@null");
    assert_eq!(values[&OsString::from("MESHFOX_ENV_NAMES")], "MFX_S");
}

#[test]
fn a_nullable_source_needs_a_nullable_target_and_cannot_be_substituted() {
    let refs = canvas(
        "<!-- meshfox:var name=\"MFX_A\" nullable default=null -->\n\
         <!-- meshfox:var name=\"MFX_B\" default_var=\"MFX_A\" -->",
    );
    assert!(meshfox_core::vars::validate_var_refs(&refs).is_err());

    let path = canvas(
        "<!-- meshfox:var name=\"MFX_A\" nullable default=null -->\n\n\
         ```bash name=\"b\" interpreter=\"$MFX_A\"\ntrue\n```",
    );
    assert!(meshfox_core::vars::validate_env_refs(&path).is_err());
}

#[test]
fn a_list_element_cannot_be_null() {
    let decls = declared_vars(&canvas(
        "<!-- meshfox:var name=\"MFX_L\" type=\"list\" nullable -->",
    ))
    .unwrap();
    assert!(meshfox_core::validate_value(&decls[0], "@null").is_ok());
    assert!(meshfox_core::validate_value(&decls[0], "[]").is_ok());
    assert!(meshfox_core::validate_value(&decls[0], "[\"@null\"]").is_err());
}
