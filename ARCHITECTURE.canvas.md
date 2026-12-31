<!-- meshfox:canvas -->
# Architecture
<!-- meshfox:node id="architecture" -->

Meshfox stores a document in Markdown. In a local session, a **worker** manages the open file and its execution state. A **coordinator** helps clients find the worker for a given path. The web interface, terminal and agent tools can all use the same worker.

## Trace a test run
<!-- meshfox:node id="trace-test" -->

From a checkout, run the test in Hello Project. Use `--read-only` to keep the example file unchanged.

```sh norun
meshfox examples/hello.canvas.md run --read-only --fresh tests build-then-test test
```

1. The selector identifies the `test` block in the `build-then-test` node. The same block is available in the browser under **Tests → Build Then Test**.
2. A read-only run uses a private worker. In a normal writable session, the client locates or starts a worker for the file.
3. Meshfox reads `deps="build"` from the test block. With `--fresh`, it runs both Bash commands even if the build was already current.
4. The worker streams `building...` and then `testing...` to the client. The node positions have no effect on this order.
5. In a writable session that saves cached output, Meshfox updates the output region of each block marked `cache`. This example leaves the Markdown untouched. Run history and output embedded in Markdown have separate lifetimes.

To inspect the same path from the browser, run `meshfox view examples/hello.canvas.md` and select **Run chain** for `test`. Enable **Edit** to save the cached result.

## Find the implementation
<!-- meshfox:node id="workspace" -->

| Directory | Responsibility |
| --- | --- |
| `crates/model` | Parse and patch Markdown, identify blocks, evaluate Starlark constraints and computed views. The host supplies file access. |
| `crates/core` | Provide local file access, configuration, variable resolution, dependencies, execution and worker locks. |
| `crates/server` | Serve the local HTTP and WebSocket API, manage worker state and stream output. |
| `crates/app` | Implement commands, worker discovery, the terminal UI, the HTTP gateway, MCP and the language server. |
| `crates/cli` | Connect the application to the embedded UI in the `meshfox` executable and test the combined application. |
| `crates/webui` | Supply the `web/dist` assets and embed them in release builds. |
| `crates/wasm` | Expose the document model to JavaScript through WebAssembly. |
| `crates/export` | Prepare page data, rendered Markdown, file previews and assets for static HTML and PDF. |
| `crates/math` | Render mathematical expressions as SVG for the terminal and exports. |
| `web` | Build the React interface and the browser-only editor. |

### Local and browser-only editing
<!-- meshfox:node id="editor-hosts" -->

When you change a node title locally, the browser sends the edit to the worker. The document model can patch the heading without rewriting unrelated sections. The worker validates and saves the result and informs connected clients.

The online editor loads the same model through WebAssembly. Its host supplies the files you open in the browser. It can apply an edit and evaluate a constraint without starting a local worker. It cannot start a shell process.

## Component diagram
<!-- meshfox:node id="component-diagram" type="group" -->

### Browser UI
<!-- meshfox:node id="browser-ui" x=0 y=0 w=380 h=210 -->

The React client reads `GET /api/canvas`, submits edits to the worker and receives live output over WebSockets.

### TUI
<!-- meshfox:node id="tui" x=430 y=0 w=380 h=230 -->

The terminal interface in `crates/app/src/tui/` uses the worker client to browse, edit and run a document.

### MCP root
<!-- meshfox:node id="mcp-root" x=860 y=0 w=380 h=210 -->

A host starts `meshfox mcp`. Each open document has a canvas ID. The server routes requests to the corresponding worker and tracks debug sessions.

### CLI one-shot ops
<!-- meshfox:node id="cli-one-shot-ops" x=1290 y=0 w=380 h=210 -->

Commands such as `node rename`, `run` and `check` request work for a specific file. The CLI exits after reporting the result.

### coordinator::resolve
<!-- meshfox:node id="coordinator-resolve" x=430 y=585 w=380 h=280 -->
<!-- meshfox:edge from="tui" -->
<!-- meshfox:edge from="cli-one-shot-ops" -->
<!-- meshfox:edge from="mcp-root" -->

A configured `server_socket` selects the persistent coordinator. If it is unreachable, the request fails. Without one, local discovery uses a per-file lock. Read-only sessions run privately.

### worker_lock
<!-- meshfox:node id="worker-lock" x=900 y=585 w=380 h=230 -->
<!-- meshfox:edge from="coordinator-resolve" -->

A local writable worker holds the lock for its canvas. Another client can read the recorded port and connect to the existing worker.

### worker (axum HTTP server)
<!-- meshfox:node id="worker-axum-http-server" x=430 y=950 w=380 h=255 -->
<!-- meshfox:edge from="coordinator-resolve" -->
<!-- meshfox:edge from="browser-ui" -->
<!-- meshfox:edge from="cli-one-shot-ops" -->
<!-- meshfox:edge from="tui" -->
<!-- meshfox:edge from="web-dist-bundle" -->
<!-- meshfox:edge from="mcp-root" -->

The worker serves one document. It handles reads and writes, starts commands and sends changes to clients. The server entry point is `meshfox_server::serve_as_worker`.

### web/dist bundle
<!-- meshfox:node id="web-dist-bundle" x=1290 y=950 w=380 h=210 -->

The CLI supplies compiled web assets through `AssetSource`. Set `MESHFOX_WEB_DIR` to serve files from disk during development.

### core (meshfox-core)
<!-- meshfox:node id="core-meshfox-core" x=215 y=1290 w=380 h=210 -->
<!-- meshfox:edge from="worker-axum-http-server" -->

The core combines the shared document model with local files, variables and execution services. The model handles parsing and targeted Markdown edits.

### stream_exec / debug_session
<!-- meshfox:node id="stream-exec-debug-session" x=860 y=1290 w=380 h=210 -->
<!-- meshfox:edge from="worker-axum-http-server" -->

The server streams command output, connects interactive blocks to a pseudo-terminal and keeps debug shells alive across MCP calls.

### canvas file (*.canvas.md)
<!-- meshfox:node id="canvas-file-canvas-md" x=430 y=1580 w=380 h=210 -->
<!-- meshfox:edge from="worker-axum-http-server" -->

The Markdown file contains headings, node markers, blocks and saved output. The worker keeps local session history beside it under `.meshfox/`.
