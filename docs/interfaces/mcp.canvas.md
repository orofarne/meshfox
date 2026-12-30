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
