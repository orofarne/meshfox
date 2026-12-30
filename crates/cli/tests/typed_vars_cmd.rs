//! `MESHFOX_ENV_JSON` and `MESHFOX_VARS_OUT_JSON`, through a real run.

use std::process::Command;

const CANVAS: &str = concat!(
    "<!-- meshfox:canvas -->\n# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
    "<!-- meshfox:var name=\"PORT\" type=\"int\" default=\"80\" -->\n",
    "<!-- meshfox:var name=\"ITEMS\" type=\"list\" of=\"int\" default='[\"1\",\"2\"]' -->\n",
    "<!-- meshfox:var name=\"OK\" type=\"bool\" from=\"root/text\" -->\n",
    "<!-- meshfox:var name=\"WORDS\" type=\"list\" from=\"root/json\" -->\n\n",
    "```bash name=\"text\"\necho OK=True >> \"$MESHFOX_VARS_OUT\"\n```\n\n",
    "```bash name=\"json\"\n",
    "echo '{\"WORDS\":[\"a b\",\" c \"]}' > \"$MESHFOX_VARS_OUT_JSON\"\n```\n\n",
    "```bash name=\"use\" env=\"PORT,ITEMS|space,OK,WORDS\"\n",
    "echo \"$MESHFOX_ENV_JSON\"\necho \"$ITEMS\"\n```\n\n",
    "```bash name=\"bare\"\necho \"json=$MESHFOX_ENV_JSON\"\n```\n",
);

#[test]
fn a_block_reads_and_writes_typed_values() {
    let dir = std::env::temp_dir().join(format!("mf-typed-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("doc.canvas.md"), CANVAS).unwrap();
    let run = |block: &str| {
        let output = Command::new(env!("CARGO_BIN_EXE_meshfox"))
            .args(["doc.canvas.md", "run", block])
            .current_dir(&dir)
            .env("HOME", &dir)
            .env("MESHFOX_SERVER_SOCKET", "")
            // What an outer run would leave behind.
            .env("MESHFOX_ENV_JSON", "stale")
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&output.stdout).into_owned();
        assert!(
            output.status.success(),
            "{text}{}",
            String::from_utf8_lossy(&output.stderr)
        );
        text
    };

    let out = run("use");
    assert!(
        out.contains(r#"{"ITEMS":[1,2],"OK":true,"PORT":80,"WORDS":["a b"," c "]}"#),
        "{out}"
    );
    assert!(out.contains("\n1 2\n"), "{out}");
    assert!(run("bare").contains("json={}"));
    let _ = std::fs::remove_dir_all(&dir);
}
