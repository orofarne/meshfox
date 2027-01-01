<!-- meshfox:canvas -->
# Meshfox concepts
<!-- meshfox:node id="root" -->

You can write a Meshfox document as a single page of Markdown with headings, code, and results. A **node** is a section you can position or connect to other sections. Use a single node for a simple page or split the document into several nodes. You can still read the whole document as one page.

This page doubles as a runnable example. Put **Test** above **Build** on the canvas. The document still lists **Build** first, and running the test still starts with the build in a fresh session. Three things explain why:

- **Structure** groups sections and sets their reading order.
- **Layout** places those sections on screen.
- **Dependencies** tell Meshfox which steps a command needs.

If this is your first canvas, start with [Run your first Meshfox canvas](./get-started.canvas.md).

## Document
<!-- meshfox:node id="document" -->

The same Markdown file can open as a page or a graph. In the graph, you can also choose where the nodes appear.

**One node, one page.** Every canvas has a **root**, the node that holds the document title and its opening text. It can hold the entire document. Open the [single-node example](../examples/single-node.canvas.md) and look at **Try it live** and **A runnable block**. Both are ordinary Markdown headings inside the root. In view mode, Meshfox automatically displays the file as a scrollable page. Runnable blocks still work locally. No setting is needed.

**Multiple nodes, one page.** In a document like this one, select **Document** in the toolbar. Meshfox displays the nodes in tree order and shows connections as links. Toggle **Document** again to return to the graph. To make the page the initial view, put this line in the root body, before the first child node:

```html
<!-- meshfox:option name="document" -->
```

This option changes the starting view. The nodes, arrows, and execution dependencies stay intact. **Edit** opens the graph in both cases.

**How the tree forms.** Below the root, a heading starts a new node only when a `meshfox:node` comment follows it immediately. Heading depth determines the parent unless the comment specifies `parent=`. Each node has an identifier (ID) that other nodes can refer to.

On this page, **Release** is a group. It organizes **Build** and **Test** and has no body of its own. **Release notes** sits outside the group.

## Layout
<!-- meshfox:node id="layout" -->

**Automatic layout.** Open this document in the web interface and switch to the graph. Meshfox stacks the main sections vertically. Deeper branches extend to the right, like a mind map. The browser calculates positions as you read. Opening the file leaves the Markdown unchanged.

**Manual layout.** In **Edit** mode, drag and resize cards to suit the task. For a flowchart, place decisions between steps and label the arrows. For a Kanban board, arrange three groups side by side, name them **To do**, **In progress**, and **Done**, and place task cards in each. These are layouts you create with the same nodes and groups.

You can mix both approaches. Meshfox stores manual positions in the file and automatically places nodes without saved positions. The [nested groups example](../examples/nested-groups.canvas.md) uses a group as its root to create a free-form board. Its cards have positions relative to their groups.

Try moving **Release notes** next to **Test**. The cards are now neighbors on screen. Leave **Edit** mode and switch to **Document** and notice that the reading order still follows the tree. What happens when you run **Test**?

## Release
<!-- meshfox:node id="release" type="group" -->

### Build
<!-- meshfox:node id="build" -->

The name of this command is `compile`. Its node ID is `build`.

```bash name="compile"
echo "Building the package"
```

### Test
<!-- meshfox:node id="test" -->
<!-- meshfox:edge from="release-notes" -->

This command names `build/compile` as its prerequisite.

```bash name="verify" deps="build/compile"
echo "Testing the package"
```

## Release notes
<!-- meshfox:node id="release-notes" -->

Check the test results before publishing these notes. This example prints a reminder.

```bash name="review"
echo "Reviewing the release notes"
```

## Connections
<!-- meshfox:node id="connections" -->

Three different relationships meet at **Test**.

| Question | Where to look | Answer on this page |
| --- | --- | --- |
| Where does Test belong? | Parent in the document tree | Inside Release |
| Which other section points to Test? | Extra arrow on the canvas | Release notes |
| What must run before verify? | The block’s `deps` attribute | The compile block in Build |

In the Markdown source, the arrow appears under **Test** as `meshfox:edge from="release-notes"` inside an HTML comment. It helps the person writing release notes find the tests. The command that runs before `verify` comes from `deps="build/compile"`.

Try removing the arrow in a copy of this canvas. The two commands will still run in the same order. Remove the `deps` attribute instead and only the test command runs.

## Execution
<!-- meshfox:node id="execution" -->

A **fence** is a section of Markdown delimited by backticks or tildes. Meshfox can run a code block when it knows which interpreter to use. The three blocks above use Bash. The command below is marked `norun` so you can copy it into a terminal without starting Meshfox inside itself.

From the repository root, run:

```sh norun
meshfox docs/concepts.canvas.md run --fresh release test verify
```

The path `release test` locates the node. The last word, `verify`, selects its block. The `--fresh` flag makes Meshfox run the prerequisites again even if they are up to date.

```text
Building the package
Testing the package
```

The review message is absent. To see it, run `review` in **Release notes**.

Ordinary dependencies must finish successfully before the next step runs. A **service** starts a background process, such as a local web server. The next step can begin once the process starts. If it needs a working HTTP endpoint, add a readiness check.

## Data
<!-- meshfox:node id="data" -->

Suppose the build produces a package for the tests to inspect. Separate the settings, the package itself, and the log.

- A **variable** can hold a shared setting such as the build directory. An **argument** lets the caller choose a value for a particular block, such as a test suite.
- A **file** can carry the package from one command to the next. A dependency sets the order. Both commands still need to agree on the file path.
- **Output** is what a command prints. The `cache` flag lets Meshfox write that output into the document. The [first tutorial](./get-started.canvas.md) shows how to save a result.

This example only prints messages. It creates no package. The saved output of a previous build would tell you what it printed, even if someone later deleted the file.

## Checks
<!-- meshfox:node id="checks" -->

**Validation** checks the structure of a canvas. In a copy, change `deps="build/compile"` to `deps="build/missing"`. The dependency now names a block that does not exist. Restore the original name before continuing.

A **constraint** is a rule you write for your document. For example, a team could require every release to explain how to roll back. A canvas can be structurally valid and still fail that rule.

```sh norun
meshfox validate docs/concepts.canvas.md
meshfox check examples/second-brain.canvas.md
```

The second command checks a real rule about recording the reasons for project decisions. See [Agent memory](./use-cases.canvas.md) for a change that makes it fail.

## Show another file
<!-- meshfox:node id="include-files" -->

An `include` node displays a file inside the current document. For example, place this node in a canvas beside `build.canvas.md`.

```markdown
## Build instructions
<!-- meshfox:node id="instructions" type="include" -->

[Build instructions](./build.canvas.md)
```

Readers see the instructions and code. The included file contributes no runnable blocks, forms, computed tables, checks or variable declarations to the current document. To run the build, open the original canvas or call it from a `canvas` block.

## Sharing
<!-- meshfox:node id="sharing" -->

Choose what to send based on what the recipient needs to do.

- **Read the results.** Share Markdown with saved output, export a PDF, or publish a static HTML site (experimental).
- **Edit this example.** Send `concepts.canvas.md`. Its three Bash commands are self-contained. Include the other pages if the reader needs the tutorial links.
- **Open a project with supporting files.** Use `meshfox pack` to collect the canvas and its referenced files. Preview the contents first.

```sh norun
meshfox examples/hello.canvas.md pack --list
```

A pack can include code. Opening it directly with `meshfox view` disables execution. Review the files before unpacking and running them.
