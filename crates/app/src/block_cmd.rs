//! `meshfox block show` and the MCP `block_show` tool: one runnable block's
//! code and attributes, as written in the file.
use crate::{coordinator, worker_client};
use clap::Subcommand;
use meshfox_core::Canvas;
use serde::Serialize;
use std::{collections::BTreeMap, io::Write, path::PathBuf};

#[derive(Subcommand)]
pub enum Op {
    /// Print a block's code, and nothing else.
    Show {
        /// Block address as in run: `[node...] block`.
        #[arg(num_args = 1.., required = true)]
        selector: Vec<String>,
        /// Path to the .canvas.md file. If omitted: auto-discover the
        /// single candidate in the current directory.
        #[arg(long)]
        canvas: Option<PathBuf>,
        /// Print JSON: the code with its language, attributes and node.
        #[arg(long)]
        json: bool,
    },
}

impl Op {
    pub fn canvas(&self) -> Option<PathBuf> {
        match self {
            Op::Show { canvas, .. } => canvas.clone(),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct BlockView {
    pub node_id: String,
    pub block: String,
    pub lang: String,
    pub attrs: BTreeMap<String, String>,
    /// The fence's own text: no arguments bound, no `extends=` code added.
    pub code: String,
    /// The owning node's `body_rev`, as `node show` reports it.
    pub body_rev: String,
}

/// Looks a block up by the address `run` takes: the node-id path, then the
/// block name, or just the path for a node's default block.
pub fn view(canvas: &Canvas, path: &[&str], block: &str) -> Result<BlockView, String> {
    let addr = meshfox_core::resolve_target(canvas, path, block).map_err(|e| e.to_string())?;
    // Arguments pick an application; the code is the definition's.
    let name = addr.block_name.split('[').next().unwrap_or_default();
    let node = canvas
        .node(&addr.node_id)
        .ok_or_else(|| format!("no node {:?}", addr.node_id))?;
    let found = node
        .runnable_blocks()
        .into_iter()
        .find(|b| b.name.as_deref() == Some(name))
        .ok_or_else(|| format!("no runnable block {name:?} in node {:?}", node.id))?;
    if let Some(target) = &found.target {
        return Err(format!(
            "{:?} runs the file {:?}; it has no code of its own",
            node.id, target.path
        ));
    }
    Ok(BlockView {
        node_id: node.id.clone(),
        block: name.to_string(),
        lang: found.lang,
        attrs: found.attrs.into_iter().collect(),
        code: found.code,
        body_rev: meshfox_core::body_rev(&node.text),
    })
}

async fn show(path: PathBuf, selector: Vec<String>, json: bool) -> Result<(), String> {
    // As `service list`: reading goes through a worker, and runs nothing.
    let port = coordinator::get_or_spawn(&path)
        .await
        .map_err(|e| e.to_string())?;
    let canvas = worker_client::get_canvas(port).await?;
    let (block, nodes) = selector
        .split_last()
        .ok_or_else(|| "name a block: `[node...] block`".to_string())?;
    let nodes: Vec<&str> = nodes.iter().map(String::as_str).collect();
    let view = view(&canvas, &nodes, block)?;
    let mut text = if json {
        serde_json::to_string(&view).map_err(|e| e.to_string())?
    } else {
        view.code
    };
    if !text.ends_with('\n') {
        text.push('\n');
    }
    std::io::stdout()
        .write_all(text.as_bytes())
        .map_err(|e| e.to_string())
}

pub async fn run(path: PathBuf, op: Op) -> Result<(), String> {
    match op {
        Op::Show { selector, json, .. } => show(path, selector, json).await,
    }
}
