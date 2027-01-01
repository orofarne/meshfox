<!-- meshfox:canvas -->
# AI agents
<!-- meshfox:node id="root" -->

Keep project decisions between sessions, turn a conversation into a document, or ask an agent to work on one step. Each task uses a different part of Meshfox.

## Record a decision for the next session
<!-- meshfox:node id="a-second-brain-for-an-llm-agent" -->

Start with [Second Brain Demo](../../examples/second-brain.canvas.md). Give each decision its own node and tag it `project`. Write down the decision, then add a line beginning with `**Why:**` that explains the constraint behind it.

Run `meshfox check` with your file path. The example’s rule looks for the reason on entries tagged `project` or `feedback`. To reuse the file, tell the agent where to find it and when to read it. With the [MCP server](../interfaces/mcp.canvas.md), open the canvas first and use its returned ID for subsequent operations.

## Turn a conversation into a canvas
<!-- meshfox:node id="summarizing-a-chat-as-a-canvas" -->

For Claude on the web or desktop, follow [the installation instructions](../../skills/summary-to-canvas/README.canvas.md) for the summary-to-canvas skill. Ask Claude to summarize the conversation as a Meshfox canvas and save the result as `summary.canvas.md`.

```sh norun
meshfox validate summary.canvas.md
meshfox view summary.canvas.md
```

Compare decisions, open questions, and action items with the conversation. Validation checks the file structure. Review the wording and any commands yourself before sharing or running them.

## Send a prompt from a block
<!-- meshfox:node id="calling-an-ai-agent-from-a-block" -->

In [Agent Prompt Blocks](../../examples/agent-prompt.canvas.md), inspect the prompt in **One-shot via @agent**. Check which agent CLI is configured under `[interpreters.agent]` in `.meshfox/config.toml`. Install and authenticate the chosen CLI before running the block.

Review what the prompt sends to the provider and what the agent may do in the working directory. Run `ask` to send the example’s fixed question about a hare and a tortoise. Compare the result with **Interpolation via env=** to see how the `TOPIC` variable enters the prompt. Check saved responses before committing a canvas.
