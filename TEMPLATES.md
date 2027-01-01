# Static site templates

**Static HTML export is experimental.** The current template API version is **1**.

A Meshfox template is a directory of [Tera](https://keats.github.io/tera/) files and assets. Tera combines HTML with values from the document. You decide how to present the node tree, whether to use canvas coordinates and how to draw connections.

Start with a single reading page. The reference below covers site settings, nested pages, the data model and escaping. For command options and other output formats, see [Export](./EXPORT.canvas.md).

## Build a reading page

From the repository root, create a directory named `my-template`. Save the following as `my-template/index.html.tera`. This page follows the document’s reading order even when nodes have manual positions.

```html
{% macro section(n) %}
<section id="node-{{ n.id }}">
  {% if n.depth == 0 %}
    <h1>{{ n.title }}</h1>
  {% else %}
    <div role="heading" aria-level="{{ n.depth + 1 }}">{{ n.title }}</div>
  {% endif %}
  {{ n.html_body | safe }}
  {% for child in n.children %}
    {{ self::section(n=child) }}
  {% endfor %}
</section>
{% endmacro section %}
<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <title>{{ site.title }}</title>
  <style>
    body { max-width: 48rem; margin: 2rem auto; padding: 0 1rem; font: 1rem/1.6 system-ui; }
    [role="heading"] { margin-top: 1.5em; font-size: 1.3rem; font-weight: bold; }
    pre { overflow: auto; padding: 1rem; background: #f2f5f7; }
    img { max-width: 100%; height: auto; }
  </style>
</head>
<body>
  <main>{{ self::section(n=site.root) }}</main>
</body>
</html>
```

Build the site in a new output directory.

```sh
meshfox static examples/hello.canvas.md --template my-template --out hello-site
```

Open `hello-site/index.html`. Look for **Hello Project**, then **Tests** and its child **Smoke Test**. Append `#node-smoke-test` to the page URL to jump to that section.

The macro is a reusable piece of markup. It starts at `site.root` and calls itself once for each child. Meshfox escapes the title as text. Only the HTML already rendered from Markdown uses `safe`.

## Directory layout

| In the template directory | What `meshfox static` does with it |
|---|---|
| `*.tera` | Rendered, and written to `--out` at the same relative path **minus `.tera`** (`index.html.tera` → `index.html`). |
| `*.tera` whose basename starts with `_` | A **partial**: loaded so other pages can `{% import %}` it, never rendered as a page. |
| `template.toml` | The template's own settings. Read, never copied to `--out`. |
| anything else | Copied to `--out` verbatim (CSS, JS, fonts, images). |

To share the macro across pages, move the entire macro definition to `_sections.html.tera`. Keep the recursive call to `self::section` inside the macro. Import the file at the top of each page and call the macro from `main`.

```html
{% import "_sections.html.tera" as sections %}
<main>{{ sections::section(n=site.root) }}</main>
```

The repository includes three larger examples.

| Template | What to inspect |
| --- | --- |
| [Project page](./site-template/) | A tree of cards with connectors |
| [Archive](./site-template-archive/) | A board with spatial groups |
| [Paper](./site-template-paper/) | A reading layout with responsive contents navigation |

## Template settings

The first example works without a configuration file. Add `my-template/template.toml` when you need canonical URLs, links to a source repository or icons. This example assumes you also put `favicon.png` in the template directory.

```toml
api_version = 1
base_url = "https://docs.example.org"
links_base_url = "https://example.org/source/"

[[icons]]
rel = "icon"
href = "favicon.png"
type = "image/png"
```

Meshfox rejects an unsupported API version, a missing version in an existing file or an unknown key. Breaking changes to field names, types, escaping or file handling require a new API version.

| Key | Type | Purpose |
| --- | --- | --- |
| `api_version` | integer, required | Use `1` for this API. |
| `base_url` | string | Public site URL. Meshfox uses it for `page_url` and requires it for `--sitemap`. |
| `links_base_url` | string | Prefix for relative links left outside the export, such as links to source files. |
| `[[icons]]` | array of tables | One icon per entry. Supply `rel` and `href`. The `type` and `sizes` strings are optional. |

Add these elements inside `head`. The template supplies the icon files. Meshfox does not download them.

```html
{% if page_url %}<link rel="canonical" href="{{ page_url }}">{% endif %}
{% for icon in icons %}
  <link rel="{{ icon.rel }}" href="{{ icon.href }}"
    {% if icon.type is defined %}type="{{ icon.type }}"{% endif %}
    {% if icon.sizes is defined %}sizes="{{ icon.sizes }}"{% endif %}>
{% endfor %}
```

## Page variables

The **context** is the set of variables Tera receives for a page. Each page gets its own `page_url`. Pages generated for the same source share the same `site`.

| Variable | Type | Meaning |
|---|---|---|
| `site` | `SiteData` | The canvas: `site.title`, `site.root` (a `NodeView` tree), `site.edges`. Described below. |
| `icons` | list of `{rel, href, sizes?, type?}` | Icon entries from `template.toml`. The list defaults to empty. A key that is not set is absent — test it with `{% if icon.sizes %}`. |
| `meshfox_version` | string | The version of the `meshfox` binary doing the export. |
| `canvas_commit` | string or null | Short Git revision of the source repository. Null when Git cannot resolve it. |
| `page_kind` | string | `"canvas"` for a `.canvas.md` page, `"document"` for a plain Markdown file rendered with `--recursive` (see below). |
| `page_url` | string or null | Absolute URL of the current template output when `base_url` is configured, otherwise null. Directory index URLs end in a slash. Path components are percent-encoded. Use `{% if page_url %}` for canonical and Open Graph URL tags. Shared with sitemap URL generation. |
| `root_href` | string | Relative URL of the site root from this page: `./` for the root page, `../` one level down, and so on. |

## Nested pages

To include the canvas linked from Hello Project, build into a second directory.

```sh
meshfox static examples/hello.canvas.md --template my-template --out hello-docs --copy-files --recursive
```

Open `hello-docs/vars/index.html`. Its title is **Variables Demo** because `site` now describes the linked canvas. With the sample `base_url`, its canonical URL is `https://docs.example.org/vars/`.

For a nested index page, use `root_href` to reach the top-level index. This example also shows how to test an optional value.

```html
{% if root_href != "./" %}<a href="{{ root_href }}index.html">Home</a>{% endif %}
{% if canvas_commit %}<small>Revision {{ canvas_commit }}</small>{% endif %}
```

Links between those pages name the file (`guide/index.html`,
`guide/index.html#node-cli`), so the site also works opened from disk. With
`--pretty-urls` they name the directory (`guide/`, `guide/#node-cli`), the form
`page_url` and the sitemap always use. This needs a web server that serves
`index.html` for a directory. The files written are the same either way, and
`root_href` already names a directory.

### Routes and links

Use a project route map to keep public URLs independent of the source tree. For example, save this as `hello-routes.toml` in the repository root.

```toml
[routes]
"vars.canvas.md" = "guides/variables"
```

```sh
meshfox static examples/hello.canvas.md --template site-template-paper --out routed-hello --copy-files --recursive --routes hello-routes.toml
```

The key is relative to `examples/`, the entry document’s directory. The root page now links to `guides/variables/index.html`. On that page, `root_href` is `../../`. Use it for links to shared assets. With `--pretty-urls`, the link becomes `guides/variables/`.

For a template with `base_url = "https://docs.example.org/"`, the routed page’s `page_url` is `https://docs.example.org/guides/variables/`. Use it for the canonical link. The same URL appears in the sitemap when you pass `--sitemap`.

### Document pages

A file node that links to plain Markdown can become a reading page. With `--copy-files` alone, Meshfox copies the file. Add `--recursive` to render it through the template. For example, `SPEC.md` becomes `SPEC/index.html`.

On a document page, `page_kind` is `"document"`. The first level-one heading supplies both `site.title` and `site.root.title`. The file name is the fallback. The remaining Markdown becomes `site.root.html_body`, including its subheadings. Both `site.root.children` and `site.edges` are empty.

Paper gives plain Markdown headings GitHub-style IDs in the exported HTML. For example, `Template settings` uses `#template-settings`. A second heading with the same text gets `#template-settings-1`. These links work with JavaScript disabled. Replace old `#heading-…` links with the heading IDs. Canvas links still use the node ID, such as `#node-page-routes` in the export guide.

The reading page above already handles this case. In the single-file example, replace the macro call inside `main` with this branch to give plain Markdown a separate layout.

```html
{% if page_kind == "document" %}
  <article><h1>{{ site.title }}</h1>{{ site.root.html_body | safe }}</article>
{% else %}
  {{ self::section(n=site.root) }}
{% endif %}
```

## Data model

### `SiteData`

| Field | Type | Meaning |
|---|---|---|
| `title` | string | The canvas's title (its root node's title). |
| `root` | `NodeView` | The root of the tree; there is always exactly one. |
| `edges` | list of `EdgeView` | Every parent-child connection and extra edge. |

### `NodeView`

Meshfox omits optional fields when they have no value. Test for their presence with `{% if n.position is defined %}`.

| Field | Type | Meaning |
|---|---|---|
| `id` | string | The node id. |
| `title` | string | The node title, plain text. |
| `level` | integer | The Markdown heading level the node was written at. It can differ from `depth`. |
| `depth` | integer | Depth in the tree. The root is `0`. |
| `node_type` | string | `"text"`, `"file"`, `"link"` or `"group"`. (`"include"` only appears for a canvas that was never resolved, which `meshfox static` always does first.) For a root group, a board layout can show the title in the page header and draw only the members. |
| `position` | `Position`, optional | Present only when the node has all of `x`, `y`, `width` and `height` authored. Use these pixels for an absolute layout. A reading layout can ignore them. `x`/`y` are absolute: for a member of a `group` they are its group-relative coordinates resolved against the group's. Absent when a group above the node has no position of its own to resolve against. |
| `authored_position` | `Position`, optional | The four coordinates and dimensions before group offsets are applied. A group can lay its children out on its own local board with these. |
| `spatial_children` | boolean | The node has children and every direct child has an authored box, so the template may draw them on a coordinate board inside this node. |
| `color` | string, optional | The node's own `color`, or one derived from its tags and the canvas's `meshfox:tag-color` defaults, as a CSS color. A numbered preset (`1`–`6`) has already been turned into its hex value. |
| `tags` | list of strings | Tags attached to the node. |
| `html_body` | string | The node's Markdown body as HTML. Empty for a `group`. Render with `\| safe` as shown in the reading page. |
| `target` | string, optional | The target of a `file` or `link` node. |
| `link_row` | object | Optional. A single link in a `file` or `link` node without children. See the example below. |
| `foldable` | boolean | Whether folding would hide anything: `false` for a title-only node without children. |
| `folded` | boolean | Whether the node starts collapsed. A starting point only; never `true` when `foldable` is `false`. |
| `children` | list of `NodeView` | Direct children in document order. Walk the tree with a recursive macro (see the shipped `_macros.html.tera`). |

`Position` is `{x, y, width, height}`, all numbers.

### Single-link rows

Paper makes the entire row clickable when `link_row` is present. For example, **Get started** on the home page links directly to the tutorial. Its caption appears below the title. Check `link_row` before `foldable` so a long caption still opens the page in one click.

This example uses the exported opening tag to keep the resolved address and link attributes. Only `open_tag` contains pre-escaped HTML. Leave the title and caption autoescaped.

```html
{% if n.link_row %}
  {{ n.link_row.open_tag | safe }}
    {{ n.title }}
    <span aria-hidden="true">{% if n.link_row.external %}↗{% else %}→{% endif %}</span>
    {% if n.link_row.label %}<small>{{ n.link_row.label }}</small>{% endif %}
  </a>
{% endif %}
```

The caption is empty if the link text repeats the title. For nodes without `link_row`, keep your usual heading, body and children.

### `EdgeView`

`site.edges` lists every structural (parent → child) edge and every
`meshfox:edge`. The scripts in the shipped templates read exactly this list as
JSON.

| Field | Type | Meaning |
|---|---|---|
| `from`, `to` | string | Node ids. |
| `kind` | string | `"tree"` for a parent → child edge, `"extra"` for a `meshfox:edge`. |
| `label` | string, optional | Text displayed on the connection. |
| `color` | string, optional | A CSS color, set only on an `"extra"` edge (a numbered preset is already hex). |
| `label_at` | integer or `null` | Label position along the edge, `0`–`1000`; `null` means the middle. |
| `source_side`, `target_side` | `"left"`, `"right"`, `"top"`, `"bottom"` or `null` | The side the author pinned; `null` means choose automatically. |
| `via` | list of `{x, y}` | Authored waypoints, relative to the source port. May be empty. |
| `style` | string | `"solid"`, `"dashed"` or `"dotted"`. A `"tree"` edge is always `"solid"`. |
| `arrow_start`, `arrow_end` | boolean | Whether to draw an arrowhead at each endpoint. |

`label` and `color` are absent when unset, while `label_at`, `source_side` and
`target_side` are `null`; keep that in mind when testing them in a template
(the JSON handed to a script has the same shape).

## Escaping and trust

Meshfox enables HTML escaping on every `.tera` page. It escapes `&`, `<`, `>`, `"` and `'`. Slashes remain literal in URLs and MIME types. Quote attribute values and leave titles, tags and labels escaped. HTML escaping alone does not protect JavaScript or CSS contexts.

| Value | How to render it |
| --- | --- |
| A title or tag | Use normal Tera interpolation, such as `{{ n.title }}`. |
| Rendered Markdown | Use `{{ n.html_body \| safe }}` inside an HTML element. |
| Data for a script | Apply `script_json` followed by `safe` inside a JSON script element. |

### Filters

Meshfox adds `script_json` to the built-in Tera filters. It accepts any serializable value. For example, expose the connections to a script that draws arrows.

```html
<script id="mesh-edge-data" type="application/json">{{ site.edges | script_json | safe }}</script>
```

Tera’s `json_encode` can leave a literal `</script>` in an edge label. A browser would treat that string as the end of the element. `script_json` encodes angle brackets, ampersands and the two Unicode line separators as JSON escape sequences. Parsing restores the original characters.

### Rendered Markdown

- **Raw HTML is dropped.** `<script>`, `<div onclick=…>` and every other raw
  HTML tag, block or inline, written in a node's Markdown is removed, not
  shown and not sanitized. (HTML that meshfox itself generates is kept: image
  sizes, `<sub>`/`<sup>`, and the code and table markup Markdown produces.)
- **Link and image URLs are restricted.** A URL with a scheme must be
  `http`, `https`, `irc`, `ircs`, `mailto` or `xmpp`; a relative URL, a
  root-relative path, `#anchor` or `?query` is fine. Anything else —
  `javascript:`, `vbscript:`, `data:text/html`, … — becomes an empty URL. An
  image may additionally be a `data:image/…` URI.
- **External links** open in a new tab with `rel="noopener noreferrer"`.

Anything a template writes *outside* these values is the template's own
responsibility; the markup it hard-codes, and its own scripts, are trusted.

## Files referenced from a canvas

- A local image in a node's Markdown is copied into `--out` and its `src`
  rewritten to the copy. It must live inside the canvas's directory (or, for
  a node spliced in by an `include`, inside that include's directory).
- A `file` node with `display="code"` has its target read once at export time
  and its content is part of `html_body` — there is nothing to fetch later.
- A `file` node with `display="table"` becomes a plain HTML grid inside
  `html_body` — a `div.file-table` holding a `p.file-table-status` caption
  (`1,234 rows × 5 cols · first 100 shown`) and a
  `table.file-table-grid` of the table's first 100 rows (`th`/`td` carry
  `num` for number columns, `row-num` for the counter, `null` for SQL NULL;
  each `th` ends in `span.type`). The rows come from the `duckdb` the worker
  drives, so an export needs it: when a table can't be fetched (no `duckdb`,
  an unreadable file, a table over the cache limit) the export fails with the
  reason rather than leaving a placeholder. A template's stylesheet decides how
  the grid looks.
- Any other relative reference is left alone, or prefixed with
  `links_base_url` when the template sets one. `--copy-files` additionally
  copies a `file` node's target next to the site; with `--recursive` a
  `.canvas.md` target is rendered as a page of its own.

## Connecting arrows

The reading page needs no drawing script. For a diagram, the Project and Archive templates use the following convention to match edges to elements after browser layout.

1. Embed the JSON element from the Filters section.
2. Give every node an ID such as `node-{{ n.id }}`, as in the reading page.
3. Resolve each endpoint after layout. Skip connections whose nodes are absent, for example when a subtree is collapsed.

```js
const data = document.getElementById("mesh-edge-data");
for (const edge of JSON.parse(data.textContent)) {
  const source = document.getElementById("node-" + edge.from);
  const target = document.getElementById("node-" + edge.to);
  if (!source || !target) continue;
  console.log(source.getBoundingClientRect(), target.getBoundingClientRect());
}
```

This example logs the endpoint rectangles. To draw arrows, see [edges.js](./site-template/edges.js). It creates SVG overlays and replaces them when redrawing. Meshfox leaves the CSS classes and overlay structure to the template.

## Check a template before publishing

- Open the root and a nested page. Verify styles, images, icons and the link home.
- Render plain Markdown and a canvas with several levels of children. Check a leaf node and a group with manually positioned members.
- Try titles and tags containing `<` and `&`. Check that a label containing `</script>` survives JSON parsing as text.
- Check a page without optional values such as `color`, `canvas_commit` or `page_url`.
- Review copied assets and cached output before publishing.
