<!-- meshfox:canvas -->
# Data and visual output
<!-- meshfox:node id="root" -->

Choose how readers see a result. A small table can live in Markdown. A large dataset can stay on disk while you browse a few rows at a time.

## Display a DataFrame and a chart
<!-- meshfox:node id="rendering-rich-output-a-pandas-dataframe-preview" -->

Open [the pandas example](../../examples/pandas-dataframe.canvas.md) locally. Run **Demo** with Bash and Python 3 available. The first run installs pandas, tabulate, and Matplotlib in a virtual environment.

The block prints a Markdown table and an embedded image. With `output="markdown"`, you see six rows followed by two charts. If you see pipe characters instead of columns in your own example, check the output attribute. Keep diagnostics on standard error.

## Browse a large CSV or Parquet file
<!-- meshfox:node id="browsing-a-huge-table-csv-parquet" -->

Install the DuckDB CLI and check that `duckdb --version` works in the environment running Meshfox. Open [Browsing tables](../../examples/tables.canvas.md) in the local web interface. Start with **A small CSV**, which uses the bundled products file.

Click a column header to sort, then enter a filter below it. A `file` node with `display="table"` requests the visible rows from DuckDB. Sorting leaves the source file unchanged. For the larger examples, run the generation and conversion steps before opening the corresponding tables.

## Render SVG output
<!-- meshfox:node id="showing-a-diagram-formula-or-chart-svg" -->

Compare **output=image** and **output=markdown** in [the SVG examples](../../examples/svg.canvas.md). Choose `output="image"` for a command that emits an image directly. To include a caption or surrounding text, print Markdown with an embedded image and use `output="markdown"`.

Keep log messages off standard output when emitting image data. A diagnostic before the SVG can prevent the image from rendering.

## Write a formula in Markdown
<!-- meshfox:node id="writing-math-formulas-latex" -->

Open [the equations example](../../examples/navier-stokes.canvas.md) and compare the source with the rendered page. Put a short expression such as `$x^2$` inside a sentence. Use `$$` on separate lines around a longer equation to give it its own row.

The web interface uses KaTeX. If a formula fails, try the smallest expression first and add commands back one at a time.

## Check an image on light and dark backgrounds
<!-- meshfox:node id="images-with-transparency-png-webp" -->

Open [Images with transparency](../../examples/transparent-images.canvas.md). Compare the PNG and WebP versions of the same picture. The page background should show through the ring and the fading area.

When preparing your own images, export with an alpha channel and keep the image files beside the document at the paths used in the Markdown. Check the contrast on both backgrounds.

## Draw a map from GeoJSON
<!-- meshfox:node id="showing-a-map-geojson" -->

Open [Maps from GeoJSON](../../examples/geo.canvas.md) with its `geo-data` directory. Inspect **Quick look: mapshaper**, then run it with mapshaper installed. The command reads the city data and emits an SVG. Meshfox displays it through `output="image"`.

For a different view of the same data, compare **A query as a map** and **A chart over geography**. Each example lists its own external tools. If the map is missing, check the tool and data path first.
