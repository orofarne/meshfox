<!-- meshfox:canvas -->
# Examples
<!-- meshfox:node id="root" -->

Explore 29 documents. Start with a page, a board, or a build you can run. Each entry links to an example and describes what to look for.

| What would you like to try? | Start here |
| --- | --- |
| Read a page or rearrange a board | [First steps](#node-first-steps) |
| Skip a step or rebuild a changed file | [Automation](#node-automation) |
| Run Python, Node.js, or Nushell | [Runtimes](#node-runtimes) |
| Collect values or repeat a command | [Inputs and forms](#node-inputs-and-forms) |
| Inspect a table, chart, map, or equation | [Data and graphics](#node-data-and-graphics) |
| Check project decisions or call an AI agent | [Checks and agents](#node-checks-and-agents) |

**Read or edit.** Choose **Open in online editor** to edit a copy of a bundled example. The browser cannot run commands or submit forms. Any results you see were saved earlier. For other examples, open a local file or folder in the [online editor](https://meshfox-editor.orofarne.net/).

**Run locally.** Clone the [repository](https://github.com/orofarne/meshfox), [install Meshfox](../docs/get-started.canvas.md#install-meshfox) and run the commands below from the repository root. Review each block before running it. The listed tools apply to the suggested activity. Other blocks in the same document may need additional tools.

## First steps
<!-- meshfox:node id="first-steps" -->

Compare three independent choices. A document can contain one node or many. You can arrange nodes by hand or let Meshfox place them. Dependencies determine which commands run together, wherever the nodes appear.

Open one example at a time in the local web interface.

```sh norun
meshfox view examples/single-node.canvas.md
meshfox view examples/nested-groups.canvas.md
meshfox view examples/hello.canvas.md
```

To try the third example from a terminal, run its Bash blocks in dependency order.

```sh norun
meshfox examples/hello.canvas.md run --fresh examples deploy-example deploy
```

The first `examples` in the command is a directory. The second is the ID of a node. Use `meshfox examples/hello.canvas.md list` to find other paths.

### Read a canvas as a page
<!-- meshfox:node id="read-a-canvas-as-a-page" type="file" -->

[single-node.canvas.md](./single-node.canvas.md)

[Open in online editor](https://meshfox-editor.orofarne.net/?example=single-node.canvas.md) · Read and edit only.

Scroll through several headings in one node. Meshfox displays it as a full page automatically. In a copy, select **Edit**, add a child and leave edit mode. The same document now opens as a canvas. Remove the child to return to the page. No command is needed.

### Explore a free-form board
<!-- meshfox:node id="explore-a-free-form-board" type="file" -->

[nested-groups.canvas.md](./nested-groups.canvas.md)

[Open in online editor](https://meshfox-editor.orofarne.net/?example=nested-groups.canvas.md) · Read and edit only.

Follow the arrow from API to UI across groups. In a copy, drag Backend in Edit mode and watch its cards move together.

### Build, test, and deploy
<!-- meshfox:node id="build-test-and-deploy" type="file" -->

[hello.canvas.md](./hello.canvas.md)

Find the `deploy` block under **Examples**. Its prerequisite lives under **Tests**. Run the full chain with Bash. These blocks only print messages. Expect `building...`, `testing...`, then `deploying...`.

## Automation
<!-- meshfox:node id="automation" -->

Start with an optional prerequisite. These two Bash commands run the same block with different inputs. Both simulate the work locally.

```sh norun
meshfox examples/optional-deps.canvas.md run --var USE_AGENT=false convert
meshfox examples/optional-deps.canvas.md run --var USE_AGENT=true --var PROVIDER=codex convert
```

### Switch a prerequisite on and off
<!-- meshfox:node id="switch-a-prerequisite-on-and-off" type="file" -->

[optional-deps.canvas.md](./optional-deps.canvas.md)

Compare two runs of `convert`. The first goes straight to conversion. The second checks the selected provider and repairs the input first. Bash simulates both extra steps with `echo`. No agent account is needed.

### Test a shared function
<!-- meshfox:node id="test-a-shared-function" type="file" -->

[extends.canvas.md](./extends.canvas.md)

Run `slug-test` with Python 3. Both tests should pass. Open `slug-defs` to find the function shared by the tests and the demo through `extends`. The Bash section shows how to combine several definitions.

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

Run **Pipeline** twice, then edit a value in `artifact-demo/source.csv` and run it again. Change `alpha,10` to `alpha,12`. Look for `alpha,24` in `artifact-demo/copied.csv`. Requires a writable directory, a shell, `awk`, and `cp`.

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

Run `seed` with Python 3. Look for `hello from python, seeded`. Compare the Node.js example or open the interactive Python prompt. Keep `interpreters-data/seed.py` for the file example.

### Compare two ways to summarize a request log
<!-- meshfox:node id="compare-two-ways-to-summarize-a-request-log" type="file" -->

[bash-vs-nu.canvas.md](./bash-vs-nu.canvas.md)

In **Summarize JSON**, compare the average time per route in Bash and Nushell. With the sample data, `export page` is slowest at 900 ms. Install Bash, jq, `column`, and Nushell to run both versions.

### Create a Python environment for a document
<!-- meshfox:node id="create-a-python-environment-for-a-document" type="file" -->

[python-venv.canvas.md](./python-venv.canvas.md)

Run **Demo** to print a two-row table with `tabulate`. Setup uses Python 3 with virtual environment support and downloads packages on first use. Keep `venv_demo_helper.py` for the local import.

### Render a diagram with Node.js and a local npm package
<!-- meshfox:node id="render-a-diagram-with-a-local-npm-package" type="file" -->

[node-env.canvas.md](./node-env.canvas.md)

Run `render` to turn a Mermaid definition into an SVG with three connected shapes. The setup block uses Node.js and npm to download `pele` on first use.

## Inputs and forms
<!-- meshfox:node id="inputs-and-forms" -->

Use Bash to try a single value and a list. The first command changes a greeting. The second runs a calculation for each item.

```sh norun
meshfox examples/vars.canvas.md run --var GREETING=Hi plain-default greet
meshfox examples/lists.canvas.md run --fresh map total
```

### Change a greeting
<!-- meshfox:node id="change-a-greeting" type="file" -->

[vars.canvas.md](./vars.canvas.md)

[Open in online editor](https://meshfox-editor.orofarne.net/?example=vars.canvas.md) · Read and edit only.

Run `greet` in **Plain default** with Bash. The default greeting is `Hello, world`. Override it for one run to print `Hi, world`. Use dummy values if you explore the secret field.

### Keep numbers and booleans typed
<!-- meshfox:node id="keep-numbers-and-booleans-typed" type="file" -->

[typed-vars.canvas.md](./typed-vars.canvas.md)

Run `report` with Python 3. The block reads typed values from `MESHFOX_ENV_JSON`. Look for `my report, final.txt` as one filename despite the spaces and comma. Set `LIMIT` to 3 to show all three files. Node.js and Nushell versions use the same inputs.

### Log a purchase without retyping the shop
<!-- meshfox:node id="log-a-purchase-without-retyping-the-shop" type="file" -->

[forms.canvas.md](./forms.canvas.md)

[Open in online editor](https://meshfox-editor.orofarne.net/?example=forms.canvas.md) · Read and edit only.

In the local web interface, choose a shop, enter an item, and select **Add**. The item clears and the shop stays selected. Bash writes purchases to a temporary TSV file.

### Compare two timestamps across time zones
<!-- meshfox:node id="compare-two-timestamps-across-time-zones" type="file" -->

[dates.canvas.md](./dates.canvas.md)

[Open in online editor](https://meshfox-editor.orofarne.net/?example=dates.canvas.md) · Read and edit only.

In **Hours between two moments**, apply the default values. The Bash calculation accounts for the two offsets and reports a difference of 11 hours and 30 minutes.

### Run a command for each item
<!-- meshfox:node id="run-a-command-for-each-item" type="file" -->

[lists.canvas.md](./lists.canvas.md)

[Open in online editor](https://meshfox-editor.orofarne.net/?example=lists.canvas.md) · Read and edit only.

Run `total` in **Map and reduce** with Bash. The `square` block runs once for each number. Look for 9, 1, and 4. The final block calculates the sum of squares from the original list and prints `sum of squares of 3 1 2 = 14`.

### Generate and inspect a video clip
<!-- meshfox:node id="generate-and-inspect-a-video-clip" type="file" -->

[ffmpeg.canvas.md](./ffmpeg.canvas.md)

Run **Test clip** and then **Inspect** to read the generated video’s metadata. Install FFmpeg and ffprobe. Choose a writable output directory and check the destination before converting a clip.

## Data and graphics
<!-- meshfox:node id="data-and-graphics" -->

Start with the equations or transparent images to explore a document without installing a plotting tool. For a chart with a source table, choose the pandas example.

To print the Reynolds number calculation as Markdown, run this command.

```sh norun
meshfox render examples/navier-stokes.canvas.md
```

### Check a chart against its source table
<!-- meshfox:node id="check-a-chart-against-its-source-table" type="file" -->

[pandas-dataframe.canvas.md](./pandas-dataframe.canvas.md)

Run **Demo** and compare Nairobi’s row with its temperature and humidity bars. Bash generates six random rows. Python 3 needs virtual environment support and network access to install pandas, tabulate, and Matplotlib.

### Filter a CSV without editing it
<!-- meshfox:node id="filter-a-csv-without-editing-it" type="file" -->

[tables.canvas.md](./tables.canvas.md)

Open **A small CSV** locally and filter `price` by `>=50`. Nine products match, including the floor lamp. This preview needs the DuckDB CLI and `tables-data/products.csv`. The larger examples generate a million rows and write CSV and Parquet files.

### Draw a map from GeoJSON
<!-- meshfox:node id="draw-a-map-from-geojson" type="file" -->

[geo.canvas.md](./geo.canvas.md)

Run **Quick look: mapshaper** with Bash, mapshaper, and `geo-data/cities.geojson`. Look for 12 cities, a Paris–Moscow route and a study area. Other sections use DuckDB spatial or Vega-Lite.

### Turn command output into an image
<!-- meshfox:node id="turn-command-output-into-an-image" type="file" -->

[svg.canvas.md](./svg.canvas.md)

[Open in online editor](https://meshfox-editor.orofarne.net/?example=svg.canvas.md) · Read and edit only.

Run `plain-svg` with Bash. Look for a green rectangle and a separate diagnostic above it. The later examples identify additional rendering tools such as Graphviz and Typst.

### Combine equations with a calculation
<!-- meshfox:node id="combine-equations-with-a-calculation" type="file" -->

[navier-stokes.canvas.md](./navier-stokes.canvas.md)

Read the equations, then open **A Reynolds number** to compare the formula with its computed value. Meshfox evaluates the Starlark expression directly. The result is approximately 7.11 million.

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

Open **One-shot via @agent** and inspect `ask` and its saved answer before running it. A new run calls the configured agent CLI and may send data to its provider. Check authentication, permissions, and possible charges first.
