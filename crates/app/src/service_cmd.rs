//! `meshfox service …` and the MCP `service_*` tools: looking at, stopping and
//! restarting the services a canvas's core runs. Both are thin clients of the
//! worker's `/api/services*` routes; what they share lives here. Nothing here
//! starts a service — that is `run`'s job.
use crate::{coordinator, prompt, worker_client};
use clap::Subcommand;
use meshfox_core::Canvas;
use meshfox_server::stream_exec::OutputStream;
use serde::Serialize;
use std::{io::Write, path::PathBuf, time::Duration};

const DEFAULT_TAIL: usize = 100;
const FOLLOW_EVERY: Duration = Duration::from_millis(500);
const NOT_STARTED: &str = "not_started";

#[derive(Subcommand)]
pub enum Op {
    /// Every service the canvas declares, with its live state.
    List {
        /// Path to the .canvas.md file. If omitted: auto-discover the
        /// single candidate in the current directory.
        #[arg(long)]
        canvas: Option<PathBuf>,
        /// Print JSON.
        #[arg(long)]
        json: bool,
    },
    /// Print a service's retained output.
    Logs {
        /// Service address as in run: `[node...] block`.
        #[arg(num_args = 1.., required = true)]
        selector: Vec<String>,
        #[arg(long)]
        canvas: Option<PathBuf>,
        /// How many of the last lines to print first.
        #[arg(long, default_value_t = DEFAULT_TAIL)]
        tail: usize,
        /// Keep printing until the service ends; Ctrl-C detaches without stopping it.
        #[arg(long)]
        follow: bool,
    },
    /// Stop a service and wait for its cleanup. Succeeds if it is not running.
    Stop {
        /// Service address as in run: `[node...] block`.
        #[arg(num_args = 1.., required = true)]
        selector: Vec<String>,
        #[arg(long)]
        canvas: Option<PathBuf>,
    },
    /// Restart just this service, with the parameters it was last started with.
    Restart {
        /// Service address as in run: `[node...] block`.
        #[arg(num_args = 1.., required = true)]
        selector: Vec<String>,
        #[arg(long)]
        canvas: Option<PathBuf>,
        /// Approve a block marked `confirm` without being asked.
        #[arg(long)]
        confirm: bool,
    },
}

impl Op {
    pub fn canvas(&self) -> Option<PathBuf> {
        match self {
            Op::List { canvas, .. }
            | Op::Logs { canvas, .. }
            | Op::Stop { canvas, .. }
            | Op::Restart { canvas, .. } => canvas.clone(),
        }
    }
}

/// One service: declared in the canvas, known to the core, or both.
#[derive(Debug, Clone, Serialize)]
pub struct Row {
    pub node_id: String,
    /// Node ids from below the root, as `run` takes them.
    pub path: Vec<String>,
    pub block: String,
    /// The worker's own status word, or `not_started`.
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub uptime_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cpu_percent: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mem_bytes: Option<u64>,
}

impl Row {
    fn declared(node_id: &str, path: &[String], block: &str) -> Self {
        Row {
            node_id: node_id.to_string(),
            path: path.to_vec(),
            block: block.to_string(),
            status: NOT_STARTED.to_string(),
            pid: None,
            exit_code: None,
            uptime_ms: None,
            cpu_percent: None,
            mem_bytes: None,
        }
    }

    pub fn started(&self) -> bool {
        self.status != NOT_STARTED
    }

    /// Whether there is a process (or its shutdown) behind it.
    pub fn live(&self) -> bool {
        self.started() && !matches!(self.status.as_str(), "stopped" | "crashed")
    }

    pub fn address(&self) -> String {
        format!("{}/{}", self.node_id, self.block)
    }
}

/// The block name without bound arguments: `srv[port=1]` → `srv`.
fn base_name(block: &str) -> &str {
    block.split('[').next().unwrap_or(block)
}

/// Declared services in canvas order, each replaced by the instances the core
/// knows (a parameterized one may have several), then whatever the core runs
/// that the canvas no longer declares.
fn merge(declared: Vec<Row>, mut known: Vec<worker_client::ServiceDto>) -> Vec<Row> {
    known.sort_by(|a, b| (&a.node_id, &a.block).cmp(&(&b.node_id, &b.block)));
    let live = |row: &Row, dto: worker_client::ServiceDto| Row {
        block: dto.block,
        status: dto.status,
        pid: Some(dto.pid),
        exit_code: dto.exit_code,
        uptime_ms: Some(dto.uptime_ms),
        cpu_percent: dto.cpu_percent,
        mem_bytes: dto.mem_bytes,
        ..row.clone()
    };
    let mut rows = Vec::new();
    for row in declared {
        let (own, rest): (Vec<_>, Vec<_>) = known
            .into_iter()
            .partition(|d| d.node_id == row.node_id && base_name(&d.block) == row.block);
        known = rest;
        if own.is_empty() {
            rows.push(row);
        } else {
            rows.extend(own.into_iter().map(|dto| live(&row, dto)));
        }
    }
    for dto in known {
        let row = Row::declared(&dto.node_id, std::slice::from_ref(&dto.node_id), &dto.block);
        rows.push(live(&row, dto));
    }
    rows
}

pub async fn rows(port: u16) -> Result<Vec<Row>, String> {
    let canvas: Canvas = worker_client::get_canvas(port).await?;
    let declared = canvas
        .list_runnable()
        .map_err(|e| e.to_string())?
        .into_iter()
        .filter(|b| b.block.service)
        .map(|b| {
            let name = b.block.name.as_deref().unwrap_or(&b.node_id);
            Row::declared(&b.node_id, &b.path, name)
        })
        .collect();
    Ok(merge(declared, worker_client::list_services(port).await?))
}

/// Resolves `[node...] block` to one service. The nodes may be any tail of the
/// node's path; a bare node id stands for its only service.
pub fn select<'a>(rows: &'a [Row], selector: &[String]) -> Result<&'a Row, String> {
    let (last, nodes) = selector
        .split_last()
        .ok_or_else(|| "name a service: `[node...] block`".to_string())?;
    let under = |row: &Row, nodes: &[String]| {
        row.path.ends_with(nodes) || matches!(nodes, [one] if *one == row.node_id)
    };
    let exact = |row: &&Row| row.block == *last && under(row, nodes);
    let by_name = |row: &&Row| base_name(&row.block) == last && under(row, nodes);
    let by_node = |row: &&Row| under(row, selector);
    let found = [&exact as &dyn Fn(&&Row) -> bool, &by_name, &by_node]
        .into_iter()
        .map(|matches| rows.iter().filter(matches).collect::<Vec<_>>())
        .find(|found| !found.is_empty())
        .unwrap_or_default();
    let names = |rows: &[&Row]| {
        rows.iter()
            .map(|r| r.address())
            .collect::<Vec<_>>()
            .join(", ")
    };
    match found.as_slice() {
        [one] => Ok(one),
        [] if rows.is_empty() => Err("this canvas declares no services".to_string()),
        [] => Err(format!(
            "no service {:?}; there are: {}",
            selector.join(" "),
            names(&rows.iter().collect::<Vec<_>>())
        )),
        many => Err(format!(
            "{:?} matches several services, add the node: {}",
            selector.join(" "),
            names(many)
        )),
    }
}

fn not_started(row: &Row) -> String {
    format!(
        "{} has not been started by this core; start it with `run`",
        row.address()
    )
}

/// Returns `false` when there was nothing to stop.
pub async fn stop(port: u16, row: &Row) -> Result<bool, String> {
    if !row.live() {
        return Ok(false);
    }
    worker_client::stop_service(port, &row.node_id, &row.block).await?;
    Ok(true)
}

/// Returns the new pid.
pub async fn restart(port: u16, row: &Row, confirm: bool) -> Result<u32, String> {
    if !row.started() {
        return Err(not_started(row));
    }
    worker_client::restart_service(port, &row.node_id, &row.block, confirm).await
}

#[derive(Serialize)]
pub struct LogLine {
    /// `stdout` or `stderr`.
    pub stream: &'static str,
    pub text: String,
}

#[derive(Serialize)]
pub struct LogPage {
    pub service: Row,
    pub lines: Vec<LogLine>,
    /// Pass back as `since_seq` to read on. Numbering restarts with the
    /// process, so start over when `service.pid` changes.
    pub next_seq: u64,
    /// Lines asked for but not returned: evicted, or cut off by `tail`.
    pub omitted: u64,
}

pub async fn log_page(port: u16, row: Row, since: u64, tail: usize) -> Result<LogPage, String> {
    if !row.started() {
        return Err(not_started(&row));
    }
    let slice = worker_client::get_service_log_since(port, &row.node_id, &row.block, since).await?;
    let cut = slice.lines.len().saturating_sub(tail);
    Ok(LogPage {
        omitted: slice.start.saturating_sub(since) + cut as u64,
        next_seq: slice.next,
        lines: slice
            .lines
            .into_iter()
            .skip(cut)
            .map(|(stream, text)| LogLine {
                stream: match stream {
                    OutputStream::Stdout => "stdout",
                    OutputStream::Stderr => "stderr",
                },
                text,
            })
            .collect(),
        service: row,
    })
}

async fn running_core(path: &std::path::Path) -> Result<u16, String> {
    coordinator::get(path)
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| {
            format!(
                "no core is running for {}, so none of its services are",
                path.display()
            )
        })
}

fn describe(row: &Row) -> String {
    let mut text = row.status.replace('_', " ");
    if row.live() {
        if let Some(pid) = row.pid {
            text.push_str(&format!(" · pid {pid}"));
        }
        if let Some(ms) = row.uptime_ms {
            text.push_str(&format!(" · up {}", meshfox_core::format_duration_ms(ms)));
        }
        if let Some(cpu) = row.cpu_percent {
            text.push_str(&format!(" · cpu {cpu:.1}%"));
        }
        if let Some(mem) = row.mem_bytes {
            text.push_str(&format!(" · {:.1} MiB", mem as f64 / 1_048_576.0));
        }
    } else if let Some(code) = row.exit_code {
        text.push_str(&format!(" (exit {code})"));
    }
    text
}

async fn list(path: PathBuf, json: bool) -> Result<(), String> {
    // Reading the canvas takes a worker, so with none running this starts a
    // short-lived one, as `logs` and `status` do. It runs nothing.
    let port = coordinator::get_or_spawn(&path)
        .await
        .map_err(|e| e.to_string())?;
    let rows = rows(port).await?;
    if json {
        let text = serde_json::to_string(&rows).map_err(|e| e.to_string())?;
        println!("{text}");
    } else if rows.is_empty() {
        println!("no services in {}", path.display());
    } else {
        let width = rows.iter().map(|r| r.address().len()).max().unwrap_or(0);
        for row in &rows {
            println!("{:width$}  {}", row.address(), describe(row));
        }
    }
    Ok(())
}

fn print_lines(page: &LogPage) {
    for line in &page.lines {
        if line.stream == "stderr" {
            eprintln!("{}", line.text);
        } else {
            println!("{}", line.text);
        }
    }
    let _ = std::io::stdout().flush();
}

async fn logs(
    path: PathBuf,
    selector: Vec<String>,
    tail: usize,
    follow: bool,
) -> Result<(), String> {
    let port = running_core(&path).await?;
    let all = rows(port).await?;
    let row = select(&all, &selector)?.clone();
    let mut page = log_page(port, row, 0, tail).await?;
    print_lines(&page);
    if !follow {
        return Ok(());
    }
    loop {
        tokio::time::sleep(FOLLOW_EVERY).await;
        let row = rows(port)
            .await?
            .into_iter()
            .find(|r| r.node_id == page.service.node_id && r.block == page.service.block)
            .ok_or_else(|| "the service is gone".to_string())?;
        // A restart numbers its lines from zero again.
        let since = if row.pid == page.service.pid {
            page.next_seq
        } else {
            0
        };
        let ended = !row.live();
        page = log_page(port, row, since, usize::MAX).await?;
        print_lines(&page);
        if ended {
            eprintln!("[{}] {}", page.service.address(), describe(&page.service));
            break;
        }
    }
    Ok(())
}

async fn stop_command(path: PathBuf, selector: Vec<String>) -> Result<(), String> {
    let port = running_core(&path).await?;
    let all = rows(port).await?;
    let row = select(&all, &selector)?;
    if stop(port, row).await? {
        println!("{} stopped", row.address());
    } else {
        println!("{} is not running", row.address());
    }
    Ok(())
}

async fn restart_command(
    path: PathBuf,
    selector: Vec<String>,
    confirm: bool,
) -> Result<(), String> {
    let capabilities = meshfox_core::capabilities::requested();
    if capabilities.no_exec || capabilities.read_only {
        return Err("--no-exec and --read-only never start services".to_string());
    }
    let port = running_core(&path).await?;
    let all = rows(port).await?;
    let row = select(&all, &selector)?;
    if !row.started() {
        return Err(not_started(row));
    }
    let mut approved = confirm;
    if !approved {
        let gated = worker_client::confirmation_blocks(port, &row.path, &row.block, true).await?;
        if !gated.is_empty() {
            if !prompt::stdin_is_tty() {
                return Err(format!(
                    "confirmation required for {} — use --confirm to approve this restart",
                    gated.join(", ")
                ));
            }
            if !crate::confirm_block_run(&gated) {
                return Err("restart cancelled".to_string());
            }
            approved = true;
        }
    }
    let pid = restart(port, row, approved).await?;
    println!("{} restarted (pid {pid})", row.address());
    Ok(())
}

pub async fn run(path: PathBuf, op: Op) -> Result<(), String> {
    match op {
        Op::List { json, .. } => list(path, json).await,
        Op::Logs {
            selector,
            tail,
            follow,
            ..
        } => logs(path, selector, tail, follow).await,
        Op::Stop { selector, .. } => stop_command(path, selector).await,
        Op::Restart {
            selector, confirm, ..
        } => restart_command(path, selector, confirm).await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(node: &str, path: &[&str], block: &str) -> Row {
        let path: Vec<String> = path.iter().map(|s| s.to_string()).collect();
        Row::declared(node, &path, block)
    }

    fn pick(rows: &[Row], selector: &[&str]) -> Result<String, String> {
        let selector: Vec<String> = selector.iter().map(|s| s.to_string()).collect();
        select(rows, &selector).map(Row::address)
    }

    #[test]
    fn selects_by_name_path_tail_and_node() {
        let rows = [
            row("api", &["back", "api"], "serve"),
            row("web", &["front", "web"], "serve"),
            row("db", &["back", "db"], "postgres"),
            row("root", &[], "proxy"),
        ];
        assert_eq!(pick(&rows, &["postgres"]).unwrap(), "db/postgres");
        assert_eq!(pick(&rows, &["web", "serve"]).unwrap(), "web/serve");
        assert_eq!(pick(&rows, &["back", "api", "serve"]).unwrap(), "api/serve");
        assert_eq!(pick(&rows, &["root", "proxy"]).unwrap(), "root/proxy");
        assert_eq!(pick(&rows, &["db"]).unwrap(), "db/postgres");
        let several = pick(&rows, &["serve"]).unwrap_err();
        assert!(several.contains("api/serve, web/serve"), "{several}");
        assert!(pick(&rows, &["nope"]).unwrap_err().contains("there are"));
    }

    #[test]
    fn instances_replace_their_declaration() {
        let dto = |block: &str| worker_client::ServiceDto {
            node_id: "api".into(),
            block: block.into(),
            status: "running".into(),
            exit_code: None,
            pid: 7,
            uptime_ms: 0,
            cpu_percent: None,
            mem_bytes: None,
            autostop: false,
        };
        let rows = merge(
            vec![row("api", &["api"], "serve"), row("db", &["db"], "pg")],
            vec![dto("serve[port=2]"), dto("serve[port=1]"), dto("gone")],
        );
        let got: Vec<_> = rows.iter().map(|r| (r.block.as_str(), r.live())).collect();
        assert_eq!(
            got,
            [
                ("serve[port=1]", true),
                ("serve[port=2]", true),
                ("pg", false),
                ("gone", true)
            ]
        );
        assert_eq!(
            pick(&rows, &["serve[port=2]"]).unwrap(),
            "api/serve[port=2]"
        );
        assert!(pick(&rows, &["serve"]).is_err());
    }
}
