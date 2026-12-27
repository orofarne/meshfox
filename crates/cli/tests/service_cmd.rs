//! `meshfox service …` and the MCP `service_*` tools against one real core:
//! `meshfox mcp` owns it (and so the services), the CLI joins it.

use std::path::{Path, PathBuf};
use std::process::Output;
use std::time::{Duration, Instant};

use rmcp::model::CallToolRequestParams;
use rmcp::transport::{ConfigureCommandExt, TokioChildProcess};
use rmcp::{RoleClient, ServiceError, ServiceExt};
use serde_json::{json, Value};

const CANVAS: &str = concat!(
    "<!-- meshfox:canvas -->\n# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
    "```bash name=\"srv\" service\necho service-marker\nsleep 60\n```\n\n",
    "```bash name=\"gated\" service confirm\nsleep 60\n```\n",
);
const ID: &str = "doc.canvas.md";

fn unique_dir() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("mf-service-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(dir.join("home")).unwrap();
    std::fs::write(dir.join(ID), CANVAS).unwrap();
    dir.canonicalize().unwrap()
}

type Client = rmcp::service::RunningService<RoleClient, ()>;

async fn start(dir: &Path) -> Client {
    let command = tokio::process::Command::new(env!("CARGO_BIN_EXE_meshfox")).configure(|cmd| {
        cmd.arg("mcp")
            .current_dir(dir)
            .env("HOME", dir.join("home"))
            .env("MESHFOX_SERVER_SOCKET", "");
    });
    ().serve(TokioChildProcess::new(command).unwrap())
        .await
        .expect("mcp root starts")
}

async fn call(mcp: &Client, tool: &'static str, mut args: Value) -> Result<Value, String> {
    args["canvas_id"] = ID.into();
    let Value::Object(map) = args else {
        panic!("tool arguments must be a JSON object");
    };
    match mcp
        .call_tool(CallToolRequestParams::new(tool).with_arguments(map))
        .await
    {
        Ok(result) => Ok(result.structured_content.unwrap_or(Value::Null)),
        Err(ServiceError::McpError(e)) => Err(e.message.to_string()),
        Err(e) => Err(e.to_string()),
    }
}

async fn cli(dir: &Path, args: &[&str]) -> Output {
    tokio::process::Command::new(env!("CARGO_BIN_EXE_meshfox"))
        .args(args)
        .current_dir(dir)
        .env("HOME", dir.join("home"))
        .env("MESHFOX_SERVER_SOCKET", "")
        .stdin(std::process::Stdio::null())
        .output()
        .await
        .unwrap()
}

fn text(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

async fn row(mcp: &Client, block: &str) -> Value {
    let list = call(mcp, "service_list", json!({})).await.unwrap();
    list["services"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["block"] == block)
        .unwrap_or_else(|| panic!("no {block} in {list}"))
        .clone()
}

#[tokio::test]
async fn without_a_core_services_are_listed_as_not_started() {
    let dir = unique_dir();
    let list = cli(&dir, &[ID, "service", "list"]).await;
    assert!(list.status.success(), "{}", text(&list));
    assert!(
        text(&list).contains("root/srv    not started"),
        "{}",
        text(&list)
    );

    let stop = cli(&dir, &["service", "stop", "srv"]).await;
    assert!(!stop.status.success());
    assert!(
        text(&stop).contains("no core is running"),
        "{}",
        text(&stop)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn mcp_and_cli_list_read_restart_and_stop_a_service() {
    let dir = unique_dir();
    let mcp = start(&dir).await;
    assert_eq!(row(&mcp, "srv").await["status"], "not_started");
    let early = call(&mcp, "service_restart", json!({ "selector": ["srv"] })).await;
    assert!(early.unwrap_err().contains("has not been started"));

    call(&mcp, "run", json!({ "node_id": "root", "block": "srv" }))
        .await
        .unwrap();
    let block = call(
        &mcp,
        "block_show",
        json!({ "node_id": "root", "block": "srv" }),
    )
    .await
    .unwrap();
    assert_eq!(block["code"], "echo service-marker\nsleep 60", "{block}");
    let running = row(&mcp, "srv").await;
    assert_eq!(running["status"], "running", "{running}");
    let pid = running["pid"].as_u64().unwrap();

    let deadline = Instant::now() + Duration::from_secs(20);
    let page = loop {
        let page = call(&mcp, "service_logs", json!({ "selector": ["srv"] }))
            .await
            .unwrap();
        if page["lines"].as_array().is_some_and(|l| !l.is_empty()) {
            break page;
        }
        assert!(Instant::now() < deadline, "no output: {page}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    assert_eq!(page["lines"][0]["text"], "service-marker", "{page}");
    let next = call(
        &mcp,
        "service_logs",
        json!({ "selector": ["srv"], "since_seq": page["next_seq"] }),
    )
    .await
    .unwrap();
    assert_eq!(next["lines"], json!([]), "{next}");

    let logs = cli(&dir, &[ID, "service", "logs", "root", "srv"]).await;
    assert_eq!(text(&logs), "service-marker\n");

    let restart = cli(&dir, &["service", "restart", "srv"]).await;
    assert!(restart.status.success(), "{}", text(&restart));
    let restarted = row(&mcp, "srv").await["pid"].as_u64().unwrap();
    assert_ne!(restarted, pid);

    // `--follow` ends by itself once the service does.
    let follow = {
        let dir = dir.clone();
        tokio::spawn(async move { cli(&dir, &["service", "logs", "srv", "--follow"]).await })
    };
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(!follow.is_finished(), "follow left while the service ran");

    let stop = cli(&dir, &["service", "stop", "srv"]).await;
    assert!(text(&stop).contains("root/srv stopped"), "{}", text(&stop));
    let followed = tokio::time::timeout(Duration::from_secs(10), follow)
        .await
        .expect("follow should end after the stop")
        .unwrap();
    assert!(followed.status.success(), "{}", text(&followed));
    assert!(
        text(&followed).contains("service-marker"),
        "{}",
        text(&followed)
    );
    assert_eq!(row(&mcp, "srv").await["status"], "stopped");
    let again = cli(&dir, &["service", "stop", "srv"]).await;
    assert!(again.status.success());
    assert!(text(&again).contains("is not running"), "{}", text(&again));

    call(&mcp, "service_restart", json!({ "selector": ["srv"] }))
        .await
        .unwrap();
    assert_eq!(row(&mcp, "srv").await["status"], "running");
    let stopped = call(&mcp, "service_stop", json!({ "selector": ["srv"] }))
        .await
        .unwrap();
    assert_eq!(stopped["stopped"], true, "{stopped}");

    // A `confirm` block: neither side restarts it without approval.
    call(
        &mcp,
        "run",
        json!({ "node_id": "root", "block": "gated", "confirm": true }),
    )
    .await
    .unwrap();
    let pid = row(&mcp, "gated").await["pid"].clone();
    let refused = call(&mcp, "service_restart", json!({ "selector": ["gated"] })).await;
    assert!(refused.unwrap_err().contains("confirmation required"));
    let refused = cli(&dir, &["service", "restart", "gated"]).await;
    assert!(!refused.status.success());
    assert!(text(&refused).contains("--confirm"), "{}", text(&refused));
    assert_eq!(row(&mcp, "gated").await["pid"], pid);
    let approved = cli(&dir, &["service", "restart", "gated", "--confirm"]).await;
    assert!(approved.status.success(), "{}", text(&approved));
    assert_ne!(row(&mcp, "gated").await["pid"], pid);
    call(&mcp, "service_stop", json!({ "selector": ["gated"] }))
        .await
        .unwrap();

    mcp.cancel().await.unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}
