<!-- meshfox:canvas -->
# Run your first Meshfox canvas
<!-- meshfox:node id="root" -->

This tutorial is itself a **canvas**, a Markdown file that Meshfox can display and run. You’ll ask Meshfox to run one command and see why it runs two.

The example uses Bash to print two messages. It simulates a build and a test without compiling anything. You can read the saved output below or run the steps on your computer.

## Get the file
<!-- meshfox:node id="get-the-file" -->

In the [Meshfox repository](https://github.com/orofarne/meshfox), open `docs/get-started.canvas.md` and download the raw Markdown file. If you already have a checkout, use the file in `docs/`. Run the commands below from the directory containing `get-started.canvas.md`.

To explore without installing anything, open the file in the [online editor](https://meshfox-editor.orofarne.net/). You can inspect the code and edit the document there. Running the commands requires a local installation.

## Install Meshfox
<!-- meshfox:node id="install-meshfox" -->

On macOS or Linux with Homebrew, run:

```sh norun
brew install orofarne/tap/meshfox
```

For other installation methods, including Windows with WSL2 and Docker, see the [installation instructions](https://github.com/orofarne/meshfox#install).

Check that both tools are available in your terminal:

```sh norun
meshfox --version
bash --version
```

## Build then test
<!-- meshfox:node id="build-then-test" -->

A **node** is a section of the canvas. This node contains two **blocks** of runnable code. Each block has a name. The second block declares a dependency with `deps="build"`, so Meshfox checks the build step before it runs the test.

```bash name="build" cache
echo "building..."
```
<!-- meshfox:output name="build" hash="4134d4c6" -->
```text
exit code: 0 · 22ms

building...
```
<!-- /meshfox:output -->

```bash name="test" cache deps="build"
echo "testing..."
```
<!-- meshfox:output name="test" hash="e8f75462" -->
```text
exit code: 0 · 14ms

testing...
```
<!-- /meshfox:output -->

The `cache` flag lets Meshfox save output below each block in the Markdown file.

## Run the test locally
<!-- meshfox:node id="run-the-test-locally" -->

Open this file in the local web interface:

```sh norun
meshfox view get-started.canvas.md
```

Find **Build then test** and run the `test` block. On the first run in a new session, the build prints `building...` before the test prints `testing...`. If you run the test again, Meshfox can skip the unchanged build step.

You can run blocks while the document is read-only. Review commands before running them. They execute on the computer running Meshfox.

## Repeat both steps in the terminal
<!-- meshfox:node id="repeat-both-steps-in-the-terminal" -->

From a second terminal in the same directory, run:

```sh norun
meshfox get-started.canvas.md run --fresh build-then-test test
```

`build-then-test` is the node ID. The final `test` selects the block. Use `--fresh` to run the whole chain again, even if the build is up to date.

Look for these messages in order:

```text
building...
testing...
```

## Save a result in Markdown
<!-- meshfox:node id="save-a-result-in-markdown" -->

In the local web interface, select **Edit**. In **Build then test**, change `echo "testing..."` to `echo "testing version 2"`. Apply the edit and run `test` again.

Open the Markdown file in a text editor. Find the output below the test block. You should see `testing version 2` there. Someone reading the file can now see the result without running Bash.

The saved text records a previous run. To check the current state of a project, run its commands again.

## Try a dependency across nodes
<!-- meshfox:node id="try-a-dependency-across-nodes" -->

Open `examples/hello.canvas.md` in the Meshfox repository. Find **Deploy** and inspect `deps="build-then-test/test"`. The part before the slash identifies another node. The part after it names the block in that node. Which steps would run before deployment in a fresh session?
