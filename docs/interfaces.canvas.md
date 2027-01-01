<!-- meshfox:canvas -->
# Interfaces
<!-- meshfox:node id="root" -->

To read or edit a file without installing Meshfox, open the [online editor](https://meshfox-editor.orofarne.net/). To run the [first tutorial](./get-started.canvas.md), start with the local web interface or the command line.

| Interface | Work with the document | Run blocks | Check document rules |
| --- | --- | --- | --- |
| Local web UI | Graph, page, or source | Yes | In the canvas |
| Online editor | Graph, page, or source | No | In the browser |
| Terminal UI (TUI) | Tree, document, and source editor | Yes | Summary in the footer |
| Command line (CLI) | Inspect and edit nodes | `meshfox run` | `meshfox check` |
| Model Context Protocol (MCP) server | Agent tools for nodes and files | `run` tool | `check` tool |
| VS Code | Embedded web UI or Markdown | In the canvas | In the canvas |
| Neovim | Markdown with buffer diagnostics | Via CLI or TUI | Via CLI |
| macOS app (experimental) | Open files and manage sessions | Via web UI or CLI | Via web UI or CLI |

These are the default capabilities. `--read-only` protects the document from edits. Commands can still run. Use `--no-exec` to disable command execution. A document rule, also called a constraint, can check the contents of a canvas without launching a shell.

For scripts and CI, see the [command-line reference](../CLI.canvas.md). The pages below cover interactive tools and integrations.

## Web UI
<!-- meshfox:node id="web-ui" type="file" -->

[Run a chain locally or configure the HTTP gateway and reverse proxy](./interfaces/web.canvas.md)

## Online editor
<!-- meshfox:node id="online-editor" type="file" -->

[Edit a file, folder, or pack without installing Meshfox](./interfaces/online.canvas.md)

## Terminal UI
<!-- meshfox:node id="terminal-ui" type="file" -->

[Navigate, inspect runs, resolve edits, and configure terminal themes](./interfaces/tui.canvas.md)

## MCP server
<!-- meshfox:node id="mcp-server" type="file" -->

[Connect an agent, inspect MCP tools, and follow a run](./interfaces/mcp.canvas.md)

## VS Code
<!-- meshfox:node id="vs-code" type="file" -->

[Open a canvas alongside your project files](./interfaces/vscode.canvas.md)

## Neovim
<!-- meshfox:node id="neovim" type="file" -->

[Edit Markdown with highlighting and diagnostics](./interfaces/neovim.canvas.md)

## macOS menu-bar app
<!-- meshfox:node id="macos-menu-bar-app" type="file" -->

[Open files from Finder and manage sessions (experimental)](./interfaces/macos.canvas.md)
