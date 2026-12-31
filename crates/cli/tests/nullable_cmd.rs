//! `nullable` variables end to end (SPEC.md, "Nullable variables"): what a
//! block actually gets when "no value" is spelled on the command line, in the
//! environment, as a default, as a block argument, or as JSON `null` over MCP.

use std::path::{Path, PathBuf};
use std::process::Command;

use rmcp::model::CallToolRequestParams;
use rmcp::transport::{ConfigureCommandExt, TokioChildProcess};
use rmcp::ServiceExt;

const CANVAS: &str = concat!(
    "<!-- meshfox:canvas -->\n# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
    "<!-- meshfox:var name=\"DAY\" type=\"date\" nullable default=null -->\n",
    "<!-- meshfox:var name=\"WORD\" nullable default=\"w\" -->\n\n",
    "```bash name=\"show\" env=\"DAY,WORD\"\n",
    "echo \"day=${DAY-unset} word=${WORD-unset}\"\n```\n\n",
    "<!-- meshfox:arg name=\"REG\" nullable default=\"eu\" -->\n",
    "```bash name=\"reg\"\necho \"reg=${REG-unset}\"\n```\n\n",
    "```bash name=\"call\" deps=\"reg[REG=@null]\"\ntrue\n```\n",
);

/// A fresh directory holding the canvas, with its own empty `HOME` so no
/// global config reaches the run.
fn fixture() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("mf-nullable-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(dir.join("home")).unwrap();
    std::fs::write(dir.join("doc.canvas.md"), CANVAS).unwrap();
    dir.canonicalize().unwrap()
}

/// Runs `block` with `args` and `env` on a fresh fixture and returns what it
/// printed.
fn run(block: &str, args: &[&str], env: &[(&str, &str)]) -> String {
    let dir = fixture();
    let output = Command::new(env!("CARGO_BIN_EXE_meshfox"))
        .current_dir(&dir)
        .env("HOME", dir.join("home"))
        .env("MESHFOX_SERVER_SOCKET", "")
        .env_remove("DAY")
        .env_remove("WORD")
        .env_remove("REG")
        .envs(env.iter().copied())
        .args(["run", "--canvas", "doc.canvas.md", block])
        .args(args)
        .output()
        .unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.status.success(), "{text}");
    let _ = std::fs::remove_dir_all(&dir);
    text
}

#[test]
fn a_bare_default_null_leaves_the_variable_unset() {
    let out = run("show", &[], &[]);
    assert!(out.contains("day=unset word=w"), "{out}");
}

#[test]
fn set_takes_null_and_the_escaped_literal() {
    let out = run("show", &["--var", "WORD=@null"], &[]);
    assert!(out.contains("word=unset"), "{out}");
    let out = run("show", &["--var", "WORD=@@null"], &[]);
    assert!(out.contains("word=@null"), "{out}");
}

#[test]
fn a_null_from_var_from_env_is_removed_not_passed_through() {
    let out = run(
        "show",
        &["--var-from-env", "WORD:NAME", "--var-from-env", "DAY:WHEN"],
        &[("NAME", "@null"), ("WHEN", "2027-03-04")],
    );
    assert!(out.contains("day=2027-03-04 word=unset"), "{out}");
}

#[test]
fn a_null_block_argument_is_unset_even_when_the_caller_has_the_name() {
    let out = run("call", &[], &[("REG", "from-parent")]);
    assert!(out.contains("reg=unset"), "{out}");
}

#[test]
fn a_value_that_is_not_a_date_is_still_refused() {
    let dir = fixture();
    let output = Command::new(env!("CARGO_BIN_EXE_meshfox"))
        .current_dir(&dir)
        .env("HOME", dir.join("home"))
        .env("MESHFOX_SERVER_SOCKET", "")
        .args([
            "run",
            "--canvas",
            "doc.canvas.md",
            "show",
            "--var",
            "DAY=soon",
        ])
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success() && err.contains("soon"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

async fn mcp_call(
    client: &rmcp::service::RunningService<rmcp::RoleClient, ()>,
    tool: &'static str,
    args: serde_json::Value,
) -> serde_json::Value {
    let serde_json::Value::Object(map) = args else {
        panic!("tool arguments must be a JSON object");
    };
    let result = client
        .call_tool(CallToolRequestParams::new(tool).with_arguments(map))
        .await
        .unwrap_or_else(|e| panic!("{tool}: {e}"));
    assert!(!result.is_error.unwrap_or(false), "{tool}: {result:?}");
    result.structured_content.unwrap_or(serde_json::Value::Null)
}

fn mcp_command(dir: &Path) -> tokio::process::Command {
    tokio::process::Command::new(env!("CARGO_BIN_EXE_meshfox")).configure(|cmd| {
        cmd.arg("mcp")
            .current_dir(dir)
            .env("HOME", dir.join("home"))
            .env("MESHFOX_SERVER_SOCKET", "")
            .env_remove("DAY")
            .env_remove("WORD");
    })
}

#[tokio::test]
async fn mcp_takes_json_null_for_a_run_and_for_a_form() {
    let dir = fixture();
    let canvas = format!("{CANVAS}\n```form name=\"f\"\nfield var=\"WORD\"\n```\n");
    std::fs::write(dir.join("doc.canvas.md"), canvas).unwrap();
    let mcp =
        ().serve(TokioChildProcess::new(mcp_command(&dir)).unwrap())
            .await
            .expect("mcp starts");
    let id = "doc.canvas.md";
    mcp_call(&mcp, "canvas_open", serde_json::json!({ "path": id })).await;
    let show = serde_json::json!({ "canvas_id": id, "node_id": "root", "block": "show" });

    let mut with_null = show.clone();
    with_null["vars"] = serde_json::json!({ "WORD": null });
    let result = mcp_call(&mcp, "run", with_null).await;
    let output = result["steps"][0]["output"].as_str().unwrap();
    assert!(output.contains("word=unset"), "{result}");

    mcp_call(
        &mcp,
        "form_submit",
        serde_json::json!({
            "canvas_id": id, "node_id": "root", "block": "f", "values": { "WORD": null }
        }),
    )
    .await;
    let result = mcp_call(&mcp, "run", show).await;
    let output = result["steps"][0]["output"].as_str().unwrap();
    assert!(output.contains("word=unset"), "{result}");

    mcp.cancel().await.unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}
