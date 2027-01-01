<!-- meshfox:canvas -->
# MCP server
<!-- meshfox:node id="root" -->

The Model Context Protocol (MCP) lets an agent work with Meshfox through structured tools. An agent can read one node, edit a document, evaluate its rules, or run a block. The host launches Meshfox as a local process and communicates over standard input and output.

## Connect a host
<!-- meshfox:node id="connect-a-host" -->

Set the working directory to the project you want the agent to access. The directory where the server starts becomes its root. For a host that accepts a command and argument list, use:

```json
{
  "command": "meshfox",
  "args": ["mcp"]
}
```

Use the absolute path to the executable if the host cannot find it. To inspect files with document writes and command execution disabled, use `["--read-only", "--no-exec", "mcp"]` as the argument list.

## Read a decision and check the document
<!-- meshfox:node id="read-a-decision-and-check-the-document" -->

Start the server in a Meshfox checkout. Call these tools in order. For every call after the first, pass the `canvas_id` returned by `canvas_open`.

| Tool | Arguments besides `canvas_id` | Expected result |
| --- | --- | --- |
| `canvas_open` | `path="examples/second-brain.canvas.md"` | An ID for this canvas |
| `node_find` | `text="retention"` | The reporting pipeline decision |
| `node_show` | `node_id="reporting-pipeline-rewrite-is-retention-driven"`, `include_body=true` | The decision and its reason |
| `check` | None | The example’s rules pass |

The same server can have several canvases open. Use `canvas_list` to check which ID belongs to which file. The [agent memory example](../use-cases.canvas.md) explains the rule being checked.

## Change one node at a time
<!-- meshfox:node id="change-one-node-at-a-time" -->

Read the complete body with `node_show`. Pass the returned `body_rev` as `base_rev` to `node_body` with the new body. If the revision changed, read the latest version and reconcile the edits. Never submit a truncated body as the full replacement.

Use `node_mv` to change a parent or `node_edges` to change an arrow. Run `validate` for structural errors and `check` for document rules. See [Agent help](../../AGENT_HELP.md) for examples.

## Inspect a command before running it
<!-- meshfox:node id="inspect-a-command-before-running-it" -->

Use `list` to find runnable blocks and `block_show` to inspect one. Review its prerequisites too. The `run` tool executes commands on the machine running Meshfox. Check each step’s exit code and output before reporting success.

## Try MCP Inspector
<!-- meshfox:node id="mcp-inspector" -->

[MCP Inspector](https://github.com/modelcontextprotocol/inspector) lets you see each tool’s inputs and response without connecting an agent. Use a Meshfox checkout as the working directory. You need Node.js, npm and the `meshfox` executable on your path.

If Inspector is missing, install it with npm. This installs the command globally.

```sh norun
npm install -g @modelcontextprotocol/inspector
```

List the tools, then open the decision log. Each CLI invocation starts its own server process.

```sh norun
mcp-inspector --cli meshfox mcp --method tools/list
mcp-inspector --cli meshfox mcp --method tools/call --tool-name canvas_open --tool-arg path=examples/second-brain.canvas.md
```

Look for `examples/second-brain.canvas.md` in the returned `canvas_id`. For a sequence of calls in one session, launch the terminal inspector and follow the decision example above.

```sh norun
mcp-inspector --tui meshfox mcp
```

Select the mode before the server command. The default web mode uses a server configuration or catalog. Use `--tui` for an interactive terminal with the command shown here.

## Work across documents
<!-- meshfox:node id="mcp-documents" -->

`canvas_open` resolves a path under the server’s starting directory. A symlink leading outside the root is refused. Opening an existing document twice returns the same ID. Pass that ID explicitly to each document tool, even when only one file is open.

For example, open both `examples/hello.canvas.md` and `examples/second-brain.canvas.md`. Use `canvas_list` to check the IDs before editing. Call `canvas_close` with the ID you are finished with. Closing a canvas also ends its debug sessions.

Tools such as `cores_list`, `env_list`, `secret_list` and `prune` operate outside an individual canvas. Check their schemas before calling them. `prune` reports candidates by default. Setting `yes` to true removes them.

## Review a run and follow its output
<!-- meshfox:node id="mcp-run" -->

Open Hello Project. Inspect the `build` and `test` blocks with `block_show`. Both use the node ID `build-then-test`. After reviewing the commands, pass these arguments to `run` to repeat the chain.

```json
{
  "canvas_id": "examples/hello.canvas.md",
  "node_id": "build-then-test",
  "block": "test",
  "fresh": true
}
```

The build prints `building...` before the test prints `testing...`. Both steps should exit with code 0. This example can update cached output in the file.

| Argument | Effect |
| --- | --- |
| `fresh` | Repeat the full dependency chain. |
| `skip_fresh` | Allow Meshfox to skip the requested block when it is still current. |
| `no_deps` | Skip explicit dependencies. |
| `vars` | Provide input values by name. |
| `timeout_ms` | Limit how long a step may run, in milliseconds. |
| `detach` | Return a chain ID while the worker continues the run. Interactive terminal blocks cannot detach. |

For a detached run, pass the returned `chain_id` as `id` to `logs`. Use the response’s `next_seq` as `since_seq` on the next call to read new events. Reading logs never starts a run. Use `stats` to summarize retained runs.

`form_submit` sets only the fields you send. Use `form_reset` to forget the form’s answers without starting blocks. For example, a configured shop becomes visible again after you reset the purchase form.

`session_reset` marks finished runs stale and clears the document’s scratch directory (`@tmp`). It forgets answers for node-scoped variables. Root answers and configured values survive.

## Inspect services and debug shells
<!-- meshfox:node id="mcp-debug" -->

Use `service_list` to check the running worker’s services. Start a service with `run`. Read `service_logs` and pass `next_seq` back as `since_seq` to continue. Call `service_stop` or `service_restart` only when you intend to change the service state.

A debug session keeps a Bash process alive between calls. It uses the selected node’s working directory and can resolve a block’s environment. For example, use the Hello Project ID for each call below.

1. Call `debug_start` with `node_id="build-then-test"` and `block_name="test"`. Keep the returned `session_id`.
2. Call `debug_send` with that session ID and `code="export DEMO=ready"`.
3. Send `code="echo $DEMO"` in the same session. Expect `ready`.
4. Call `debug_stop` with the session ID to close the shell.

The server cannot prompt at a terminal for missing inputs. Supply required values through `vars` when starting the shell. The server’s document root limits which canvases it opens. Commands still have the operating system permissions of the account running Meshfox.
