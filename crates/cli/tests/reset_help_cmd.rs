//! What the built-in help says the two resets do. The behaviour itself is
//! covered elsewhere; this keeps the CLI and MCP texts from promising that
//! a reset forgets every answer or brings back the declared default.

use rmcp::transport::{ConfigureCommandExt, TokioChildProcess};
use rmcp::ServiceExt;
use tokio::process::Command;

fn help(args: &[&str]) -> String {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_meshfox"))
        .args(args)
        .arg("-h")
        .output()
        .unwrap();
    assert!(out.status.success(), "{args:?} -h failed");
    let text = String::from_utf8(out.stdout).unwrap();
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[track_caller]
fn says(text: &str, phrases: &[&str]) {
    for phrase in phrases {
        assert!(text.contains(phrase), "no {phrase:?} in: {text}");
    }
}

#[test]
fn cli_help_tells_the_two_resets_apart() {
    says(
        &help(&["session", "reset"]),
        &[
            "node-scoped and `ephemeral` variables",
            "`@tmp`",
            "root variables and configured values stay",
        ],
    );
    says(
        &help(&["form", "reset"]),
        &[
            "configured value, shared setting or default",
            "Starts nothing",
        ],
    );
    says(
        &help(&["form", "submit"]),
        &["keep their current value", "except for `ephemeral` fields"],
    );
}

#[tokio::test]
async fn mcp_tool_descriptions_tell_the_two_resets_apart() {
    let dir = std::env::temp_dir().join(format!("mf-help-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(dir.join("home")).unwrap();
    let command = Command::new(env!("CARGO_BIN_EXE_meshfox")).configure(|cmd| {
        cmd.arg("mcp")
            .current_dir(&dir)
            .env("HOME", dir.join("home"))
            .env("MESHFOX_SERVER_SOCKET", "");
    });
    let mcp = ().serve(TokioChildProcess::new(command).unwrap()).await.expect("mcp root starts");
    let tools = mcp.list_all_tools().await.unwrap();
    let tool = |name: &str| {
        tools
            .iter()
            .find(|t| t.name == name)
            .unwrap_or_else(|| panic!("no tool {name}"))
    };
    let description = |name: &str| tool(name).description.clone().unwrap().to_string();

    says(
        &description("session_reset"),
        &["node-scoped and `ephemeral`", "`@tmp`", "stay"],
    );
    says(
        &description("form_reset"),
        &["configured, shared or default values"],
    );
    says(
        &description("form_submit"),
        &["keep their current value", "`ephemeral`"],
    );
    let run = serde_json::to_string(&tool("run").input_schema).unwrap();
    says(&run, &["for this run only", "never stored"]);

    mcp.cancel().await.unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}
