<!-- meshfox:canvas -->
# Examples
<!-- meshfox:node id="root" -->

Choose an example by the result you want. Start with **First steps** to read a page, explore a board, or run three commands in order.

Each example is a Markdown file. Some files include output from an earlier run. To try an example locally, clone the [repository](https://github.com/orofarne/meshfox) and run the following command from its root. Replace the filename to open another example.

```sh norun
meshfox view examples/hello.canvas.md
```

Review the commands before running them. The [online editor](https://meshfox-editor.orofarne.net/) can open a local file or folder for reading and editing. It cannot execute the blocks. For step-by-step instructions, see [Guides](../docs/guides.canvas.md).

## First steps
<!-- meshfox:node id="first-steps" -->

The first two examples open without any extra tools. The third uses Bash to simulate a release.

### Read a canvas as a page
<!-- meshfox:node id="read-a-canvas-as-a-page" type="file" -->

[single-node.canvas.md](./single-node.canvas.md)

Open the file and scroll past several headings inside a single node. Run `hello` locally with Bash to see the greeting below the code.

### Explore a free-form board
<!-- meshfox:node id="explore-a-free-form-board" type="file" -->

[nested-groups.canvas.md](./nested-groups.canvas.md)

Follow the arrow from API to UI across groups. In a copy, drag Backend in Edit mode and watch its cards move together.

### Build, test, and deploy
<!-- meshfox:node id="build-test-and-deploy" type="file" -->

[hello.canvas.md](./hello.canvas.md)

Run `deploy` in a fresh session. Three messages appear in order. The commands use Bash and only print text. Keep `architecture.png`, `vars.canvas.md`, and `interpreters-data/` for the linked examples.

## Automation
<!-- meshfox:node id="automation" -->

Choose a step to run, control which prerequisites it needs, or pass work to another document.

### Switch a prerequisite on and off
<!-- meshfox:node id="switch-a-prerequisite-on-and-off" type="file" -->

[optional-deps.canvas.md](./optional-deps.canvas.md)

Run `convert` with `USE_AGENT` off and then on. Bash prints the repair steps only when enabled. The example simulates the agent with `echo`.

### Test a shared function
<!-- meshfox:node id="test-a-shared-function" type="file" -->

[extends.canvas.md](./extends.canvas.md)

Run `slug-test` in the Python section. The test and the example both use the definitions in `slug-defs`. Choose Python 3 or the separate Bash example.

### Start and stop a background process
<!-- meshfox:node id="start-and-stop-a-background-process" type="file" -->

[services.canvas.md](./services.canvas.md)

Run the Bash clock to see a timestamp every second. Stop it in the Services panel and look for the shutdown message. The separate Compose example needs Docker Compose and `services-data/compose.yaml`.

### Call a second canvas
<!-- meshfox:node id="call-a-second-canvas" type="file" -->

[canvas-call.canvas.md](./canvas-call.canvas.md)

Run **Call with a value** to see the child’s greeting and working directory. Requires Bash. Keep `canvas-call-data/` with the parent, including the child canvas and sequence diagrams.

### Rebuild a CSV when its input changes
<!-- meshfox:node id="rebuild-a-csv-when-its-input-changes" type="file" -->

[artifacts.canvas.md](./artifacts.canvas.md)

Run **Pipeline** twice, then edit a value in `artifact-demo/source.csv` and run it again. The transform doubles the values. Requires a writable directory, a shell, `awk`, and `cp`.

### Run an existing script
<!-- meshfox:node id="run-an-existing-script" type="file" -->

[runnable-files.canvas.md](./runnable-files.canvas.md)

Start with **Hello** to run a Bash script from `runnable-files-data/`. Open **Shown as code** to inspect the Python script before running it with Python 3.

### Import a neighboring Ruby file
<!-- meshfox:node id="import-a-neighboring-ruby-file" type="file" -->

[tangle.canvas.md](./tangle.canvas.md)

Compare the script paths printed by `where-plain` and `where-tangled`. Run `slug` to load `tangle_helper.rb`. Requires Ruby and write access beside the canvas.

## Runtimes
<!-- meshfox:node id="runtimes" -->

Start with a program already on your machine or let a setup block install packages in a local environment.

### Choose an interpreter for a block
<!-- meshfox:node id="choose-an-interpreter-for-a-block" type="file" -->

[interpreters.canvas.md](./interpreters.canvas.md)

Run `seed` with Python 3 to print a greeting. Compare the Node.js example or open the interactive Python prompt. Keep `interpreters-data/seed.py` for the file example.

### Compare two ways to summarize a request log
<!-- meshfox:node id="compare-two-ways-to-summarize-a-request-log" type="file" -->

[bash-vs-nu.canvas.md](./bash-vs-nu.canvas.md)

In **Summarize JSON**, compare the average time per route in Bash and Nushell. With the sample data, `export page` is slowest at 900 ms. Install Bash, jq, `column`, and Nushell to run both versions.

### Create a Python environment for a document
<!-- meshfox:node id="create-a-python-environment-for-a-document" type="file" -->

[python-venv.canvas.md](./python-venv.canvas.md)

Run **Demo** to print a two-row table with `tabulate`. Setup uses Python 3 with virtual environment support and downloads packages on first use. Keep `venv_demo_helper.py` for the local import.

### Render a diagram with a local npm package
<!-- meshfox:node id="render-a-diagram-with-a-local-npm-package" type="file" -->

[node-env.canvas.md](./node-env.canvas.md)

Run `render` to turn a Mermaid definition into an SVG with three connected shapes. The setup block uses Node.js and npm to download `pele` on first use.

## Inputs and forms
<!-- meshfox:node id="inputs-and-forms" -->

Try one value, submit several fields together, or pass a list to a sequence of commands.

### Change a greeting
<!-- meshfox:node id="change-a-greeting" type="file" -->

[vars.canvas.md](./vars.canvas.md)

Run `greet` in **Plain default** with Bash. The default is `Hello, world`. Set `GREETING` to `Hi` and run it again. Use dummy values if you explore the secret field.

### Keep numbers and booleans typed
<!-- meshfox:node id="keep-numbers-and-booleans-typed" type="file" -->

[typed-vars.canvas.md](./typed-vars.canvas.md)

Run `report` in the Python section and inspect the values read from `MESHFOX_ENV_JSON`. Use Python 3, Node.js, or Nushell for the corresponding version.

### Log a purchase without retyping the shop
<!-- meshfox:node id="log-a-purchase-without-retyping-the-shop" type="file" -->

[forms.canvas.md](./forms.canvas.md)

In the local web interface, choose a shop, enter an item, and select **Add**. The item clears and the shop stays selected. Bash writes purchases to a temporary TSV file.

### Compare two timestamps across time zones
<!-- meshfox:node id="compare-two-timestamps-across-time-zones" type="file" -->

[dates.canvas.md](./dates.canvas.md)

In **Hours between two moments**, apply the default values. The Bash calculation accounts for the two offsets and reports a difference of 11 hours and 30 minutes.

### Run a command for each item
<!-- meshfox:node id="run-a-command-for-each-item" type="file" -->

[lists.canvas.md](./lists.canvas.md)

Run `total` in **Map and reduce** with Bash. Watch 3, 1, and 2 become 9, 1, and 4. The last step prints their sum, 14.

### Generate and inspect a video clip
<!-- meshfox:node id="generate-and-inspect-a-video-clip" type="file" -->

[ffmpeg.canvas.md](./ffmpeg.canvas.md)

Run **Test clip** and then **Inspect** to read the generated video’s metadata. Install FFmpeg and ffprobe. Choose a writable output directory and check the destination before converting a clip.

## Data and graphics
<!-- meshfox:node id="data-and-graphics" -->

Explore the same data as a table, a chart, or a map. For static images and equations, open the document and inspect the source.

### Check a chart against its source table
<!-- meshfox:node id="check-a-chart-against-its-source-table" type="file" -->

[pandas-dataframe.canvas.md](./pandas-dataframe.canvas.md)

Run **Demo** and compare Nairobi’s row with its temperature and humidity bars. Bash generates six random rows. Python 3 needs virtual environment support and network access to install pandas, tabulate, and Matplotlib.

### Filter a CSV without editing it
<!-- meshfox:node id="filter-a-csv-without-editing-it" type="file" -->

[tables.canvas.md](./tables.canvas.md)

Open **A small CSV** locally and filter `price` by `>=50`. Requires the DuckDB CLI and `tables-data/products.csv`. The larger examples generate a million rows and write CSV and Parquet files.

### Draw a map from GeoJSON
<!-- meshfox:node id="draw-a-map-from-geojson" type="file" -->

[geo.canvas.md](./geo.canvas.md)

Run **Quick look: mapshaper** with Bash, mapshaper, and `geo-data/cities.geojson`. Look for points, a route, and a study area. Other sections use DuckDB spatial or Vega-Lite.

### Turn command output into an image
<!-- meshfox:node id="turn-command-output-into-an-image" type="file" -->

[svg.canvas.md](./svg.canvas.md)

Run `plain-svg` with Bash. Look for a green rectangle and a separate diagnostic above it. The later examples identify additional rendering tools such as Graphviz and Typst.

### Combine equations with a calculation
<!-- meshfox:node id="combine-equations-with-a-calculation" type="file" -->

[navier-stokes.canvas.md](./navier-stokes.canvas.md)

Read the equations, then open **A Reynolds number** to compare the formula with its computed value. Meshfox evaluates the Starlark expression without an external Python environment.

### Compare transparent PNG and WebP images
<!-- meshfox:node id="compare-transparent-png-and-webp-images" type="file" -->

[transparent-images.canvas.md](./transparent-images.canvas.md)

Keep `images-data/alpha.png` and `images-data/alpha.webp` beside the canvas in their folder. Switch themes and look through the center of the ring. No commands are required.

## Checks and agents
<!-- meshfox:node id="checks-and-agents" -->

The first two examples check local documents. Only the final example invokes an external AI agent.

### Check a document against its files
<!-- meshfox:node id="check-a-document-against-its-files" type="file" -->

[constraints.canvas.md](./constraints.canvas.md)

From the repository root, run `meshfox check examples/constraints.canvas.md`. The rules inspect the tree and files in `constraints-data/`. Open **Computed tag summary** to see the counts by tag.

### Keep a reason with each project decision
<!-- meshfox:node id="keep-a-reason-with-each-project-decision" type="file" -->

[second-brain.canvas.md](./second-brain.canvas.md)

Run `meshfox check examples/second-brain.canvas.md`. In a copy, remove the `**Why:**` line from the reporting decision. Checking that copy identifies the incomplete entry. No AI service is needed.

### Send a question to an agent
<!-- meshfox:node id="send-a-question-to-an-agent" type="file" -->

[agent-prompt.canvas.md](./agent-prompt.canvas.md)

Inspect `ask` and its saved answer before running it. A new run calls the configured agent CLI and may send data to its provider. Check authentication, permissions, and possible charges first.
