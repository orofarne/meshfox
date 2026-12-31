<!-- meshfox:canvas -->
# Starlark reference
<!-- meshfox:node id="root" -->

Meshfox embeds Starlark, a small scripting language for inspecting a document. Use a **constraint** to report a broken rule or a **computed view** to display information derived from the same data.

| Fence | What it does | How to inspect it |
| --- | --- | --- |
| `starlark constraint` | Reports violations with `fail()` | `meshfox check` |
| `starlark render` | Builds Markdown with `print()` | `meshfox render` |
| Plain `starlark` | Displays example code only | Read the source |

This page uses both active forms. Open it in Meshfox to see the computed table, or run the commands below from the repository root. No separate Starlark installation is needed.

## Check this reference
<!-- meshfox:node id="check-this-reference" -->

Each API section below carries the tag `api`. This rule checks for a line starting with the literal Markdown label `**Example.**`. It checks the presence of the label. You still need to test the code itself.

```starlark constraint name="examples-required"
for n in doc.nodes_with_tag("api"):
    if not any([line.startswith("**Example.**") for line in n.text.splitlines()]):
        fail(n.id + ": missing example")
```

`fail()` records a violation and lets the loop continue. One run can report several incomplete sections. A syntax error or an evaluation error also fails the check.

```sh norun
meshfox check docs/reference/starlark.canvas.md
```

## Display the same information
<!-- meshfox:node id="display-the-same-information" -->

The view below reads the same nodes. In a copy of this document, remove the example label from one API section. Its row changes to **Missing** and the check reports the section ID.

```starlark render name="coverage"
rows = []
for n in doc.nodes_with_tag("api"):
    present = any([line.startswith("**Example.**") for line in n.text.splitlines()])
    rows.append([n.title, "Present" if present else "Missing"])
print(md.table(headers=["API section", "Example label"], rows=rows))
```

```sh norun
meshfox render docs/reference/starlark.canvas.md --name coverage
```

The web and terminal interfaces show the result below the source. The table stays out of the Markdown file and the saved output cache. A static HTML or PDF export captures a snapshot. Export again after changing the source.

## Nodes and navigation
<!-- meshfox:node id="nodes-and-navigation" tags="api" -->

**Example.** `[n.title for n in self.children()]` lists the titles directly beneath the node containing the script.

| Expression | Result |
| --- | --- |
| `doc` | Root node |
| `self` | Node containing this fence |
| `n.id`, `n.title`, `n.type` | Identifier, heading, and node type |
| `n.parent` | Parent ID, or `None` for the root |
| `n.tags`, `n.text` | Tag list and the node’s own raw Markdown body |
| `n.created_at`, `n.updated_at` | RFC 3339 strings, or `None` when absent |
| `n.created_at_ts`, `n.updated_at_ts` | Unix timestamps in seconds, or `None` |
| `n.children()` | Direct children in the document tree |
| `n.descendants()` | All levels below the node, excluding the node itself |
| `n.node(id)` | Node anywhere in the document, or `None` |
| `n.nodes_with_tag(tag)` | Matches across the entire document |

Extra arrows do not change the tree. For a local rule, filter `self.descendants()` by tag. Even `self.nodes_with_tag("api")` searches the whole document.

## Variables
<!-- meshfox:node id="variables" tags="api" -->

**Example.** Test membership before reading a value. This distinguishes an unanswered variable from an explicit null.

```starlark
if "LIMIT" in vars:
    print(vars["LIMIT"])
else:
    print("No limit supplied")
```

`vars` is a read-only dictionary. Integers and booleans retain their types, lists retain their elements, and null becomes `None`. Dates, paths, and selections are strings.

- Reading a value never prompts the reader or runs a producer.
- Secret variables are absent. A variable declared in a child node is visible only in its subtree.
- A running worker can see submitted form answers and values already computed in its session.
- Static HTML and PDF exports supply an empty `vars` dictionary. Provide a fallback for views that rely on interactive input.

See [Variables and forms](./variables.canvas.md) for value resolution and scope.

## File nodes
<!-- meshfox:node id="file-nodes" tags="api" -->

**Example.** In [Constraints Demo](../../examples/constraints.canvas.md), the **Dependency audit** section reads a TOML manifest through a child file node. A rule can treat an unreadable manifest as a violation.

```starlark
for child in self.children():
    if child.type == "file" and child.toml() == None:
        fail(child.id + ": expected a TOML file")
```

| Method | Result |
| --- | --- |
| `n.content()` | Target file as text |
| `n.json()`, `n.yaml()`, `n.toml()` | Parsed data |
| `n.csv()` | List of row dictionaries keyed by header |

All five methods operate on the file linked by the node. They return `None` for a non-file node or an unavailable target. A parser also returns `None` when it cannot parse the content. An empty CSV result can be a valid empty list, so check explicitly for `None`.

## Markdown builders
<!-- meshfox:node id="markdown-builders" tags="api" -->

**Example.** In a render fence, `print(md.link("Open the guide", "../guides.canvas.md"))` emits a link. Builders return Markdown fragments that can be nested. Pass ordinary strings for data that needs escaping.

| Builder | Result |
| --- | --- |
| `md.text(value)` | Escaped literal text |
| `md.raw(text)` | Markdown supplied verbatim |
| `md.color(value, color)` | Text with a foreground color |
| `md.background_color(value, color)` | Text with a background color |
| `md.link(label, url)` | Link with an escaped label |
| `md.code(text, lang="")` | Code block with a matching fence |
| `md.table(headers, rows)` | Table with one cell per header in every row |
| `md.image(alt, source, attrs="")` | Image from a URL or SVG source |

Both color functions accept `#rgb` and `#rrggbb`. Use `md.raw` only when you intend the text to be interpreted as Markdown. For a table that combines colored cells and numbers, see **Computed tag summary** in [Constraints Demo](../../examples/constraints.canvas.md).

## Shared functions
<!-- meshfox:node id="shared-functions" tags="api" -->

**Example.** `fmt.float(math.sqrt(9), 2)` produces `"3.00"`. Use `fmt.compact` to omit trailing zeros.

| Name | Operations |
| --- | --- |
| `sum(items, start=0)` | Add values, returning the starting value for an empty iterable |
| `json` | `encode`, `decode`, `indent` |
| `re` | `search`, `fullmatch`, `findall`, `sub`, `split` |
| `math` | `pi`, `e`, `floor`, `ceil`, `round`, `sqrt`, `pow`, `sin`, `cos`, `tan`, `atan2`, `radians`, `degrees` |
| `fmt` | `float`, `compact`, `pad_left`, `pad_right` |

A successful `re.search` returns a list containing the full match followed by capture groups. An unmatched group is `None`. The pattern syntax excludes look-around and backreferences.

## Evaluation and limits
<!-- meshfox:node id="evaluation-and-limits" -->

Each fence gets a fresh environment. It can inspect the document and permitted file targets. It cannot modify nodes, launch a process, read an arbitrary path, or make network requests.

- Use either `constraint` or `render` on a fence. A computed view cannot be a dependency of a runnable block.
- Each evaluation has instruction, memory, and call-depth limits. A render fence can emit up to 1 MiB. An error discards partial output.
- `meshfox check` also evaluates computed views. A render error fails the command even when all document rules pass.
- Rendered text never becomes input to another fence. Generated code blocks are display content.

For full signatures and evaluation rules, see **Constraint fences** and **Computed Starlark views** in the [file specification](../../SPEC.md).
