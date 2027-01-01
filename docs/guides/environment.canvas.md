<!-- meshfox:canvas -->
# Runtimes and files
<!-- meshfox:node id="root" -->

Meshfox can set up **Python** and **Node.js** dependencies separately for each document. You provide the runtime. The canvas lists the packages it needs.

Run either example from the Meshfox repository root. The first run may download packages.

## Set up a Python environment
<!-- meshfox:node id="a-canvas-s-own-python-environment" -->

Use Python 3 with virtual environment support. In the [Python example](../../examples/python-venv.canvas.md), the `venv-setup` block uses `@python_venv` to install `tabulate` in a virtual environment for this canvas.

```sh norun
meshfox examples/python-venv.canvas.md run demo
```

The `demo` block uses `interpreter="$PYTHON -u"`. Meshfox gets `PYTHON` from `venv-setup` before running the block. Look for a two-row table with the headings `a` and `b`.

## Set up a Node.js environment
<!-- meshfox:node id="set-up-a-nodejs-environment" -->

Use Node.js 20.6 or later with npm. In the [Node.js example](../../examples/node-env.canvas.md), the `node-setup` block uses `@node_env` to install `pele` in a separate `node_modules` directory for this canvas.

```sh norun
meshfox examples/node-env.canvas.md run render-node render
```

The JavaScript block uses `interpreter="$NODE"`. Meshfox gets `NODE` from `node-setup` and runs the script with the installed package available. Open the canvas in the local web interface to see the resulting SVG diagram.

## Choose how a command runs
<!-- meshfox:node id="running-a-block-under-a-different-language-tool" -->

Open [Interpreters](../../examples/interpreters.canvas.md). Run the Python example with Python 3 on your path, then compare the command with flags. An explicit `interpreter="python3 -u"` runs the script with unbuffered output. The command must be installed on the machine running Meshfox.

If the script already lives in a file, follow [Runnable files](../../examples/runnable-files.canvas.md). For a process that stays alive, see [Services](../../examples/services.canvas.md). To compare shell syntax, the [Bash and Nushell examples](../../examples/bash-vs-nu.canvas.md) require Bash, jq, and Nushell.

## Import a file beside the canvas
<!-- meshfox:node id="importing-a-file-that-sits-beside-the-canvas" -->

With Ruby installed, open [Relative imports](../../examples/tangle.canvas.md). Run `where-plain` and `where-tangled` and compare the script paths. The `tangle` flag puts the generated script beside the canvas so Ruby can resolve `require_relative`.

Run `slug` with [the helper file](../../examples/tangle_helper.rb) in place. If Ruby cannot load it, check that the helper is beside the canvas and the directory is writable.

## Pass files between steps
<!-- meshfox:node id="files-as-a-pipeline-s-inputs-and-outputs" -->

In [Artifacts](../../examples/artifacts.canvas.md), follow `artifact-demo/source.csv` from the `outputs` of **Seed** to the `inputs` of **Transform**. Matching paths let Meshfox identify the producer.

Run **Pipeline** in a writable checkout. Inspect `result.csv` and `copied.csv` in the example’s `artifact-demo` directory. If a step cannot find its input, compare both path declarations and check that the producer actually writes the file.
