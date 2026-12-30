<!-- meshfox:canvas -->
# Runtimes and files
<!-- meshfox:node id="root" -->

Choose an interpreter, install dependencies, resolve local imports, and pass files between steps.

## Set up a Python environment
<!-- meshfox:node id="a-canvas-s-own-python-environment" -->

Open [Python environment](../../examples/python-venv.canvas.md) and inspect the requirements in the `@python_venv` block. Start with a local Python 3 installation that supports virtual environments. The first run may download packages.

Run a block that uses `interpreter="$PYTHON -u"`. Meshfox first resolves `PYTHON` through the setup block named in its `from=` declaration. Check that the interpreter points inside the canvas environment. If installation fails, check the Python version and package compatibility before retrying.

For JavaScript, follow [Node environment](../../examples/node-env.canvas.md) and look for the corresponding `NODE` variable.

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
