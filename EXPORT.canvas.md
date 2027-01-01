<!-- meshfox:canvas -->
# Export
<!-- meshfox:node id="export" -->

Choose a format based on what the reader needs to do.

| Reader’s goal | Command | Result |
| --- | --- | --- |
| Print the document or inspect its layout | [pdf](#node-pdf-export) | A canvas overview, paginated text, or both |
| Publish pages for a browser | [static](#node-usage-static) | An HTML site built from a template (experimental) |
| Open the source and its local files in Meshfox | [pack](#node-portable-archives) | A single `.canvas.tar.xz` archive |

The examples use [Hello Project](./examples/hello.canvas.md). Run the commands from the repository root. Choose new output paths to keep earlier exports.

## PDF export
<!-- meshfox:node id="pdf-export" -->

By default, Meshfox prints the canvas overview first, followed by the document on A4 pages. To get both in one file, omit `--mode`.

```sh norun
meshfox pdf examples/hello.canvas.md --out hello.pdf
meshfox pdf examples/hello.canvas.md --mode canvas --out overview.pdf
meshfox pdf examples/hello.canvas.md --mode document --out handout.pdf
```

**Canvas layout.** Use `--mode canvas` to show spatial relationships on a single page. Meshfox keeps manual positions and widths, lays out unplaced nodes automatically and expands folded bodies. Each node grows to fit its content. Arrows show parent relationships and cross-references. A dashed box encloses group members.

The overview uses a custom page size at the original scale, capped at 200 cm per side. For a large diagram, check the edges of the exported page.

**Document layout.** Use `--mode document` for a printable handout. Heading levels follow the node tree. Links below a parent take the reader to its children. Moving a node on the canvas leaves this reading order unchanged.

**Output path.** Without `--out`, Meshfox replaces the final extension beside the source file. For example, `examples/hello.canvas.md` produces `examples/hello.canvas.pdf`. Use `--force` only to replace an existing PDF.

**Browser requirement.** Meshfox runs Chrome or Chromium without opening a window. It checks `CHROME`, executable names on `PATH` and common installation directories. If it cannot find a browser, it downloads and caches a pinned Chromium build. For offline use, set `CHROME` to an installed executable before exporting.

### Try PDF export
<!-- meshfox:node id="try-pdf" -->

This example prints the document pages, checks the file type and removes its temporary directory. It needs the `file` utility and may download Chromium on the first run.

```bash name="pdf-example"
set -eu
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
meshfox pdf examples/hello.canvas.md --mode document --out "$work/hello.pdf"
file "$work/hello.pdf"
```

## Static export (experimental)
<!-- meshfox:node id="usage-static" -->

A template defines how the browser displays the document. Start with the [project page template](./site-template/) for a single page. Open `hello-site/index.html` after the command finishes.

```sh norun
meshfox static examples/hello.canvas.md --template site-template --out hello-site
```

`--template` is required. The output directory defaults to `site`. Meshfox refuses a nonempty directory unless you pass `--force`.

### Include linked files and pages
<!-- meshfox:node id="linked-pages" -->

Hello Project links to an image, a Python script and another canvas. To publish the linked canvas as a page, use both flags below.

```sh norun
meshfox static examples/hello.canvas.md --template site-template-paper --out hello-docs --copy-files --recursive
```

| Source | What appears in the site |
| --- | --- |
| Local Markdown image | Meshfox copies the image automatically. |
| File node with `display="code"` | Meshfox embeds the source text in the page. |
| Ordinary file node | The target stays a link by default. `--copy-files` copies the file and rewrites the link. |
| File node linking to a canvas | With `--copy-files`, add `--recursive` or the export fails. Meshfox renders each linked canvas once, even if several pages link to it. |
| File node linking to plain Markdown | Recursive export renders the file as a single-node page. |

Open `hello-docs/vars/index.html` to check the linked canvas. Review the output before publishing. Copied files, embedded source and cached block output can all contain information you did not intend to share.

### Choose page paths
<!-- meshfox:node id="page-routes" -->

A route assigns an output directory to an existing page. In the Meshfox repository, two VS Code guides would both become `editors/vscode/README/index.html`. The project’s `routes.toml` gives them distinct addresses.

```toml
[routes]
"editors/vscode/README.md" = "docs/interfaces/vscode/extension"
"editors/vscode/README.canvas.md" = "project/vscode"
```

From the repository root, generate the example tables first. This step requires the DuckDB CLI on `PATH`. Then build the site with the complete map.

```sh norun
meshfox run --canvas examples/tables.canvas.md events-parquet-source to-parquet
meshfox static SITE.canvas.md --template site-template-paper --out docs-site --copy-files --recursive --routes routes.toml --pretty-urls --sitemap
```

Open `docs-site/project/vscode/index.html` through a web server. Follow **Marketplace README** to `/docs/interfaces/vscode/extension/`.

- `--routes` requires `--recursive`. The map only moves pages reached by the export. It cannot add pages or move the entry document.
- Resolve source paths from the directory containing the entry document. Use output directories relative to the site root. Omit the leading slash and `index.html`. Avoid empty segments, `.` and `..`.
- If two pages collide, check the source paths and destination in the error. Choose distinct directories, including their spelling without regard to case. Check for conflicts with template assets too.

See [Routes and links](./TEMPLATES.md#routes-and-links) for relative URLs and page anchors.

### Configure a published site
<!-- meshfox:node id="published-site" -->

Meshfox renders each Tera template with the document data in `site`. For example, `index.html.tera` produces `index.html`. Files beginning with `_` can supply reusable template fragments. Meshfox copies assets such as stylesheets and fonts.

The optional `template.toml` belongs in the template directory. Meshfox reads it without copying it into the site. If present, it must declare a supported `api_version`. Unknown keys cause an error.

```toml
api_version = 1
base_url = "https://docs.example.org/"
links_base_url = "https://example.org/source/"
```

`base_url` identifies the published site. `links_base_url` prefixes relative targets that remain external to the export. Set these values for your own deployment before generating a sitemap. The template can also declare page icons.

```sh norun
meshfox static examples/hello.canvas.md --template my-template --out public --copy-files --recursive --pretty-urls --sitemap --sitemap-git-dates
```

- `--pretty-urls` writes links such as `guide/` instead of `guide/index.html`. Use it when the web server serves directory indexes. Omit it when opening files from disk.
- `--sitemap` writes `sitemap.xml` with an absolute URL for each rendered page. It requires `base_url`.
- `--sitemap-git-dates` requires `--sitemap`. It uses each source file’s last Git commit date for the page’s `lastmod` value.

See the [site build script](./scripts/build-site.sh) for a deployment example using the Paper template. The [template reference](./TEMPLATES.md) covers the [data model](./TEMPLATES.md#data-model), [escaping](./TEMPLATES.md#escaping-and-trust) and [template settings](./TEMPLATES.md#template-settings).

### Try static export
<!-- meshfox:node id="try-static" -->

This example checks for a nonempty home page, lists the generated files and removes its temporary directory.

```bash name="static-example"
set -eu
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
meshfox static examples/hello.canvas.md --template site-template --out "$work/site"
test -s "$work/site/index.html"
ls "$work/site"
```

### Static export templates
<!-- meshfox:node id="static-export-templates-doc" type="file" -->

[TEMPLATES.md](./TEMPLATES.md)

## Table previews in PDF and HTML
<!-- meshfox:node id="table-previews" -->

A file node with `display="table"` produces a grid of up to 100 rows. The caption gives the full row and column counts. For example, a table with 250 rows and five columns shows the first 100 rows and reports all 250.

Both exporters need the DuckDB command-line tool to read tables. If a table cannot be read, the export fails and names the node. Check [DuckDB configuration](./docs/reference/configuration.canvas.md) if Meshfox cannot find the executable.

## Portable archives
<!-- meshfox:node id="portable-archives" -->

A pack contains the canvas source and the local files Meshfox finds through document references. Use `--list` to review paths and sizes before creating the archive. The first command writes no archive.

```sh norun
meshfox pack examples/hello.canvas.md --list
meshfox pack examples/hello.canvas.md --out hello.canvas.tar.xz
meshfox view hello.canvas.tar.xz
```

For Hello Project, the list contains `hello.canvas.md`, `architecture.png`, `interpreters-data/seed.py` and `vars.canvas.md`.

The pack includes local images, linked files, includes and linked canvases. Meshfox follows references transitively and stores each canvas once. Use `--shallow` to omit linked canvases and files reachable only through them. The `.meshfox` state directory stays out. Cached output already in the Markdown travels with it.

By default, the canvas directory bounds the pack. If `reports/summary.canvas.md` uses `../images/chart.png`, run this from the parent of both directories to keep their relative paths intact.

```sh norun
meshfox pack reports/summary.canvas.md --root . --list
meshfox pack reports/summary.canvas.md --root . --out summary.canvas.tar.xz
```

A missing source file or a symlink outside the root stops packing. A broken reference in cached output produces a warning. Review the file list again after widening the root.

### Open or extract a pack
<!-- meshfox:node id="extract-pack" -->

`meshfox view hello.canvas.tar.xz` opens a read-only preview with execution disabled. You can also open a pack in the [online editor](./docs/interfaces/online.canvas.md).

To edit the source, extract the pack into a new or empty directory.

```sh norun
meshfox unpack hello.canvas.tar.xz hello-copy
```

Meshfox checks the archive before writing files and prints the path to the entry canvas. It refuses to overwrite existing files. The extracted canvas can run code when opened normally. Review unfamiliar blocks before running them.

## Command help
<!-- meshfox:node id="export-help" -->

These snapshots come from earlier builds. Static HTML export remains experimental. Use `meshfox pack --help` and `meshfox unpack --help` for archive options.

```bash name="pdf-help" cache
meshfox pdf -h
```
<!-- meshfox:output name="pdf-help" hash="b193c48c" -->
```text
exit code: 0 · 17ms

Export a canvas as a PDF, via a real (headless) Chrome/Chromium — a system install is used if one can be found (`CHROME` env var, common binary names on `PATH`, well-known install locations); otherwise a pinned Chromium build is downloaded once and cached for next time. Two kinds of pages, both by default: a canvas page — every node at its own box, full body always shown (never folded, regardless of the document's own fold settings); a real authored `x`/`y`/`width` is kept exactly, everything else auto-laid-out the same way the live web UI would place it, but height always auto-sizes to the node's own real content, authored or not, so nothing is ever clipped — printed at true 1:1 CSS-px scale on its own custom-sized page rather than scaled to fit a fixed paper size, with connectors for both structural parent/child and `meshfox:edge` cross-references; then the full node tree in flow/document order (headings by depth, tags, body, target, standard A4 pagination)

Usage: meshfox pdf [OPTIONS] [CANVAS]

Arguments:
  [CANVAS]  Path to the .canvas.md file. If omitted: auto-discover the single candidate in the current directory

Options:
      --canvas <CANVAS>  Same as the positional argument above, spelled as a flag — for parity with `run`/`node <op>`, which only accept this form
  -o, --out <OUT>        Output PDF path. Defaults to the canvas filename with its extension replaced by `.pdf`, in the same directory
      --read-only        Serve canvases read-only: nothing is written, whether or not the files are writable. Blocks still run. Cores started this way are private to this process, so any number of them can serve one canvas side by side. Same as `MESHFOX_READ_ONLY=1`
      --force            Overwrite an existing `--out` file
      --no-exec          Serve canvases without running anything: no blocks, services, interactive sessions or debug shells. Viewing and editing still work. Same as `MESHFOX_NO_EXEC=1`
      --mode <MODE>      Render only the canvas page or only the document page(s) instead of both (the default: canvas page first, then the document page(s)). A node with no real, authored `x`/`y`/`width`/`height` is auto-laid-out on the canvas page the same way the live web UI would place it, so this always has something to render [possible values: canvas, document]
  -h, --help             Print help (see more with '--help')
```
<!-- /meshfox:output -->

```bash name="static-help" cache
meshfox static -h
```
<!-- meshfox:output name="static-help" hash="4bb2cc22" -->
```text
exit code: 0 · 18ms

Experimental: export a canvas as a static site. Resolves includes (same as `validate`/`view`), turns the canvas's node tree into a recursive `SiteData` (context key `site`) and hands it to a user-supplied Tera template. A node with no real, authored `x`/`y`/`width`/`height` gets no computed position at all — the template renders it as an ordinary nested HTML element and the *browser* lays it out and sizes it from its real content (no pre-computed/estimated pixels to get wrong); a node that does have all four real values keeps rendering at exactly that authored pixel position. A structural (parent/child) connector between two flow-positioned nodes is drawn in pure CSS (they're always DOM-adjacent); everything else — a `meshfox:edge` cross-reference, or a structural edge touching a real-positioned node — is left for a small non-interactive JS pass in the template to measure and draw. Every `*.tera` file in `--template` (except one whose basename starts with `_`, a partial meant to be `{% import %}`ed rather than rendered standalone) is rendered and written to `--out` at the same relative path minus `.tera`; every other file is copied verbatim (CSS, fonts, ...) — except `template.toml` itself, the template's own config file (optional, but if present it must declare `api_version`, and unknown keys are an error; a template with none gets no `base_url`/`links_base_url` and no `icons`), read from `--template`'s own directory and never copied to `--out`. Every page is HTML-escaped automatically; `html_body` and `script_json` output are the markup a template marks `| safe`. What a template receives and must do is described in TEMPLATES.md. A local image referenced from a node's Markdown body is copied alongside the output automatically; a `file`-type node's `display="code"` target is read once and inlined into the HTML directly (nothing left to fetch once static). A plain `file`-node target (not `display="code"`) is left as an unresolved link unless `--copy-files` is passed — see that flag's own help. See `site-template/` in this repo for a working example, including its own `template.toml`

Usage: meshfox static [OPTIONS] --template <TEMPLATE> [CANVAS]

Arguments:
  [CANVAS]  Path to the .canvas.md file. If omitted: auto-discover the single candidate in the current directory

Options:
      --canvas <CANVAS>      Same as the positional argument above, spelled as a flag — for parity with `run`/`node <op>`, which only accept this form
      --read-only            Serve canvases read-only: nothing is written, whether or not the files are writable. Blocks still run. Cores started this way are private to this process, so any number of them can serve one canvas side by side. Same as `MESHFOX_READ_ONLY=1`
  -t, --template <TEMPLATE>  Template directory
      --no-exec              Serve canvases without running anything: no blocks, services, interactive sessions or debug shells. Viewing and editing still work. Same as `MESHFOX_NO_EXEC=1`
  -o, --out <OUT>            Output directory. Refused if it already exists and is non-empty, unless `--force` [default: site]
      --force                Overwrite an existing, non-empty `--out` directory
      --copy-files           Copy a `file`-node's own target alongside the site (same treatment a Markdown image already gets), rewriting the link to point at the copy, for every `file` node whose rendered body still carries a plain link to its target (not `display="code"` — that's inlined already, nothing left to copy). Off by default: unresolved, as-authored links are today's behavior, unchanged unless this is passed. A target that resolves to a `.canvas.md` file is refused instead of copied, unless `--recursive` is also passed — copying an inert canvas source file into `--out` wouldn't give a reader following the link a rendered page
      --recursive            Requires `--copy-files`. A `file`-node target that resolves to a `.canvas.md` file is rendered as its own page of this same site (its own worker, own template pass, own nested `--out` directory — named after its path relative to the canvas this export started from) instead of being refused; the link is rewritten to point at that page. Followed transitively — a page rendered this way can itself link to further canvases — with each distinct canvas (by its real path on disk) rendered at most once even if several nodes, in this canvas or any other one reached this way, link to it; a cycle (A links to B, B links back to A) is graceful, not an error — the back-link just resolves to A's own already-rendered page. A `file`-node target that is a plain `.md` file (not a `.canvas.md`) is rendered as a page too: a one-node "document" (`page_kind` is `document` in the template context) whose title is the file's first `# ` heading
      --sitemap              Write a `sitemap.xml` at the root of `--out`, listing every rendered page (the root canvas's own, plus — with `--recursive` — every nested canvas's). Requires `template.toml`'s own `base_url` to be set (see `TemplateConfig::base_url`) — a sitemap's `<loc>` has to be an absolute URL, and `--sitemap` refuses to guess one
      --sitemap-git-dates    Requires `--sitemap`. Each `<url>`'s `<lastmod>` is the owning canvas file's own last commit date in git (`git log -1 --format=%cI`, relative to the canvas's own directory — same mechanism `canvas_commit`/`meshfox_version` already use for the template context), rather than left unset. Off by default: not every exported canvas is necessarily in a git repository (a temp-directory/CI-checkout export, say), and a file's git date isn't necessarily closer to "when the content last really changed" than the moment of export for every author's workflow either
      --pretty-urls          Link to other pages of the site by directory (`guide/`, `guide/#node-x`) instead of `guide/index.html`, matching the URLs `--sitemap` and `page_url` already use. The files written are the same. Needs a web server that serves `index.html` for a directory: leave it off for a site opened from disk (`file://`)
      --routes <ROUTES>      A TOML file choosing where pages are published: a `[routes]` table from a source's path, relative to the input document's directory, to the page's directory in the output, e.g. `"CLI.canvas.md" = "docs/reference/cli"`. The input document stays at the root. Adds no sources to the site. Requires `--recursive`
  -h, --help                 Print help
```
<!-- /meshfox:output -->

