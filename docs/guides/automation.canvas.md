<!-- meshfox:canvas -->
# Automation
<!-- meshfox:node id="root" -->

Connect build steps, make a prerequisite optional, reuse code, or call another canvas. Start with the small Bash example before adapting a real workflow.

## Run a sequence of project tasks
<!-- meshfox:node id="structured-docs-instead-of-a-makefile" -->

Open [Hello Project](../../examples/hello.canvas.md) and find **Deploy**. The deploy block depends on the test, which depends on the build. To see the available tasks and then run the sequence with Bash, use:

```sh norun
meshfox examples/hello.canvas.md list
meshfox examples/hello.canvas.md run --fresh examples deploy-example deploy
```

Look for `building...`, `testing...`, then `deploying...`. These commands only print messages. In your own file, give each step a name and put `deps="build"` on a test in the same node. Across nodes, use `deps="build-then-test/test"`.

For a real project, inspect **Full check** in [Development](../../DEVELOPMENT.canvas.md) before running its tests.

## Make a repair step optional
<!-- meshfox:node id="making-a-dependency-optional" -->

In [Optional dependencies](../../examples/optional-deps.canvas.md), `deps="repair/fix?USE_AGENT"` tells the converter to request a repair only when the flag is true. Compare these runs:

```sh norun
meshfox examples/optional-deps.canvas.md run --set USE_AGENT=false convert
meshfox examples/optional-deps.canvas.md run --set USE_AGENT=true convert
```

The second run includes the repair step and may ask for a provider. The example uses Bash to print what it would do. It never contacts an agent. Calling `repair fix` directly still works with the flag off. The condition belongs to the connection from the converter.

## Test a function shared by two blocks
<!-- meshfox:node id="sharing-code-between-blocks" -->

Open [Extending blocks](../../examples/extends.canvas.md) with Python 3 available. In **Python**, compare `slug` and `slug-test`. Each uses `extends="slug-defs"` to prepend the same function definitions to its own code.

Run the test, then run the example. If a change to the function breaks a test, edit the definition once in `slug-defs`. Use `extends` when two blocks need the same source code. Use `deps` when one command must finish before another starts.

## Call an application in another canvas
<!-- meshfox:node id="calling-an-application-in-another-canvas" -->

Keep [the caller](../../examples/canvas-call.canvas.md) and its [child file](../../examples/canvas-call-data/child.canvas.md) in their original directories. In **Call with a value**, the `meshfox` fence names the child file, the application to run, and the value to pass.

```sh norun
meshfox examples/canvas-call.canvas.md run call-with-a-value
```

Look for a greeting from the child. Run **Try a child failure** to see the parent report a failed step. If a file cannot be found, check the path relative to the calling canvas. The child runs in its own working directory.
