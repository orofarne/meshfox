<!-- meshfox:canvas -->
# Block execution
<!-- meshfox:node id="root" -->

A block is a unit of work inside a node. Its name identifies it within that node. A dependency names a prerequisite. Moving cards or drawing arrows leaves the execution order unchanged.

The examples below use [Meshfox concepts](../concepts.canvas.md). For the complete syntax, see **Runnable code fences** in the [file specification](../../SPEC.md).

## Select a block
<!-- meshfox:node id="select-a-block" -->

| Context | Form | Example |
| --- | --- | --- |
| Command line | Node path followed by block name | `meshfox docs/concepts.canvas.md run release test verify` |
| Dependency in the same node | Block name | `deps="compile"` |
| Dependency in a different node | Node ID and block name | `deps="build/compile"` |

The test node in the example declares `deps="build/compile"`. The CLI path includes the parent group `release`. The dependency uses the target node’s ID directly.

Use `name=` to identify each block. A node can have one unnamed runnable fence. Its implicit name is the node ID. Mark an instructional snippet with `norun` to keep it out of the runnable block list.

## Resolve prerequisites
<!-- meshfox:node id="resolve-prerequisites" -->

| Declaration | Effect |
| --- | --- |
| `deps="build,test"` | Visit the two prerequisites in the listed order, including their own dependencies. |
| `deps="repair/fix?USE_AGENT"` | Follow this dependency when the boolean variable is true. |
| `from="setup/prepare"` on a variable | Prepare the value when the chain needs it. |
| `inputs="data.csv"` | Look for a block declaring the matching file in `outputs=`. |
| `extends="defs"` | Prepend the other block’s source to this block’s code. |

A shared prerequisite runs once in an ordinary chain. A cycle or a missing block in an explicit dependency fails validation. See [Automation](../guides/automation.canvas.md) for conditional dependencies and [Runtimes and files](../guides/environment.canvas.md) for file producers.

## Repeat or skip work
<!-- meshfox:node id="repeat-or-skip-work" -->

| Invocation | What changes |
| --- | --- |
| `run` | Run the requested block. Up-to-date prerequisites may be skipped. |
| `run --fresh` | Repeat the chain even if previous results are current. |
| `run --skip-fresh` | Apply the freshness check to explicitly requested blocks too. |
| `run --no-deps` | Skip explicit `deps=` edges. Required computed values can still trigger work. |

Use one of these flags at a time. For example, to see both messages again from the repository root:

```sh norun
meshfox docs/concepts.canvas.md run --fresh release test verify
```

The `cache` attribute controls saving output in Markdown. A saved message can remain visible after an input has changed. Use `meshfox status` to inspect the chain.

## Choose how a block runs
<!-- meshfox:node id="choose-how-a-block-runs" -->

- **Interpreter.** Use `interpreter="python3 -u"` for unbuffered Python output. The executable must be available where Meshfox runs.
- **Interactive program.** Use `tty` for a program that needs a terminal.
- **Service.** A `service` block starts a background process. Add a separate readiness check when another step needs the process to accept connections.
- **Child application.** A `meshfox` fence calls another canvas. The child keeps its own working directory and run history.

For file-backed scripts, see **Runnable file nodes** in the [specification](../../SPEC.md). For monitoring, see **Services** in the [CLI reference](../../CLI.canvas.md).

## Display and inspect results
<!-- meshfox:node id="display-and-inspect-results" -->

Use `output="markdown"` for a table or formatted text and `output="image"` for image data. Send diagnostic messages to standard error so they stay separate from the rendered result.

| Question | Command |
| --- | --- |
| What is the source of a block? | `meshfox block show` |
| Which steps ran or were skipped? | `meshfox status` |
| What did an earlier run print? | `meshfox logs` |
| How long have retained runs taken? | `meshfox stats` |

See [Data and visual output](../guides/data.canvas.md) for examples with pandas, SVG, and GeoJSON.
