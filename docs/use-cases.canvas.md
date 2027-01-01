<!-- meshfox:canvas -->
# Use cases
<!-- meshfox:node id="root" -->

A release engineer needs to know which steps ran. A coding agent needs to know why a decision was made. An analyst needs to know where a chart came from. Each example below keeps that context in the same Markdown file as the work.

To follow along, [install Meshfox](./get-started.canvas.md) and run the commands from the root of a [Meshfox checkout](https://github.com/orofarne/meshfox). You can also read the examples without running them.

## Runbooks
<!-- meshfox:node id="runbooks" -->

A runbook lists the steps for an operational task. When someone picks up a release halfway through, how do they know which checks to run before deploying?

In [Hello Project](../examples/hello.canvas.md), the deployment step names its prerequisite with `deps="build-then-test/test"`. This points to the test block in another section. The test depends on the build. Asking for the last step gives Meshfox enough information to run all three in order.

```sh norun
meshfox examples/hello.canvas.md run --fresh examples deploy-example deploy
```

The first `examples` is a directory. The second identifies the **Examples** group inside the document. The `--fresh` flag tells Meshfox to repeat the prerequisites even if they ran earlier in the session.

```text
building...
testing...
deploying...
```

All three commands just print messages. Nothing gets deployed. For a real runbook, put the conditions for proceeding beside each command. A saved success message tells you what happened on the previous run.

## Agent memory
<!-- meshfox:node id="agent-memory" -->

A new coding session starts with a request to rewrite a reporting pipeline. The deadline comes from a data retention policy. If the agent only sees a request to speed up reporting, it may optimize a query and leave the retention problem unsolved.

[Second Brain Demo](../examples/second-brain.canvas.md) records that decision in a section tagged `project`. A **constraint** is a rule the document can check about itself. Here the rule requires each `project` or `feedback` entry to include a `**Why:**` line.

```sh norun
meshfox check examples/second-brain.canvas.md
```

The supplied entries pass. In a copy, remove the reason from **Reporting pipeline rewrite is retention-driven** and run the check on that copy. The failure identifies the entry missing its reason.

The check verifies that a reason is present. A person still needs to review it. To use the file across sessions, give the agent access through the [Meshfox Model Context Protocol (MCP) server](./interfaces/mcp.canvas.md) and tell it which canvas to read when it starts.

## Data analysis
<!-- meshfox:node id="data-analysis" -->

A colleague wants to check a bar in a chart against the underlying numbers. The [pandas example](../examples/pandas-dataframe.canvas.md) prints a table and draws two charts from the same six rows. Both outputs appear beside the code that produced them.

You’ll need Bash and Python 3 with virtual environment support. On first use, the setup block creates a virtual environment and installs pandas, tabulate, and Matplotlib. Allow network access for the package downloads.

```sh norun
meshfox view examples/pandas-dataframe.canvas.md
```

In **Demo**, choose **⛓ run chain: demo** to include the setup steps. A Bash step generates a CSV file. Python loads it into a DataFrame, a table of rows and columns. Meshfox renders the output as Markdown because the block declares `output="markdown"`.

Find Nairobi in the table. Compare its `temp_c` value with the temperature chart and its `humidity_pct` value with the humidity chart. The example generates random values each time the CSV step runs. To reproduce a specific chart later, keep the input CSV and record the package versions.
