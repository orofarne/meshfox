//! `meshfox block show`; the MCP `block_show` tool shares its lookup.

use std::process::{Command, Output};

const CANVAS: &str = concat!(
    "<!-- meshfox:canvas -->\n# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
    "## Tests\n<!-- meshfox:node id=\"tests\" -->\n\n",
    "```bash name=\"smoke\" cache\necho one\necho \"$HOME\"\n```\n\n",
    "### Unit\n<!-- meshfox:node id=\"unit\" -->\n\n```sh\necho unit\n```\n",
);

#[test]
fn block_show_prints_the_code_and_json_adds_its_attributes() {
    let dir = std::env::temp_dir().join(format!("mf-block-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("doc.canvas.md"), CANVAS).unwrap();
    let show = |args: &[&str]| -> Output {
        Command::new(env!("CARGO_BIN_EXE_meshfox"))
            .args(["doc.canvas.md", "block", "show"])
            .args(args)
            .current_dir(&dir)
            .env("HOME", &dir)
            .env("MESHFOX_SERVER_SOCKET", "")
            .output()
            .unwrap()
    };
    let stdout = |output: Output| {
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        assert!(output.status.success(), "{stderr}");
        String::from_utf8(output.stdout).unwrap()
    };

    assert_eq!(
        stdout(show(&["tests", "smoke"])),
        "echo one\necho \"$HOME\"\n"
    );
    // A node's default block, addressed by the node alone, as `run` does.
    assert_eq!(stdout(show(&["tests", "unit"])), "echo unit\n");

    let json: serde_json::Value =
        serde_json::from_str(&stdout(show(&["tests", "smoke", "--json"]))).unwrap();
    assert_eq!(json["node_id"], "tests");
    assert_eq!(json["block"], "smoke");
    assert_eq!(json["lang"], "bash");
    assert!(json["body_rev"].is_string(), "{json}");

    let missing = show(&["tests", "nope"]);
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("nope"));
    let _ = std::fs::remove_dir_all(&dir);
}
