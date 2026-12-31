<!-- meshfox:canvas -->
# Reference
<!-- meshfox:node id="reference" -->

Look up the syntax of a canvas, the behavior of a block, or a setting on the machine that runs it. For a worked example, start with [Guides](./docs/guides.canvas.md).

| Question | Where to look |
| --- | --- |
| Which command or flag do I need? | [Command line](./CLI.canvas.md) |
| What makes a heading a node? | [File format](./SPEC.md) · File structure and Node types |
| How do I format text, math, and images? | [Markdown extensions](./MARKDOWN.md) |
| Which blocks run, and in what order? | [Block execution](./docs/reference/blocks.canvas.md) |
| Where does a value come from? | [Variables and forms](./docs/reference/variables.canvas.md) · [Inputs and forms](./docs/guides/inputs.canvas.md) |
| How do I check a rule or generate a table? | [Starlark reference](./docs/reference/starlark.canvas.md) · [Constraints Demo](./examples/constraints.canvas.md) |
| Where do I set paths, interpreters, and session limits? | [Configuration](./docs/reference/configuration.canvas.md) |
| How do I export a PDF, build a site, or pack a canvas? | [Export](./EXPORT.canvas.md) · [Template API](./TEMPLATES.md) |

Run `meshfox spec` to read the file specification bundled with your installed version. Use `meshfox <command> --help` for that version’s command options.

## File format
<!-- meshfox:node id="file-format" type="file" -->

[SPEC.md](./SPEC.md)

## Markdown extensions
<!-- meshfox:node id="markdown-extensions-doc" type="file" -->

[MARKDOWN.md](./MARKDOWN.md)

## Block execution
<!-- meshfox:node id="block-execution" type="file" -->

[Block names, dependencies, execution flags, and output](./docs/reference/blocks.canvas.md)

## Auto-layout
<!-- meshfox:node id="auto-layout" -->

Nobody has to type `x`/`y`/`w`/`h` by hand. The web UI lays out anything still unpositioned live, in the browser.

`GET /api/canvas` sends exactly what's in the file — no computed suggestion, no `suggestedX`/etc. over the wire. `web/src/autolayout.ts` fills in a box client-side for anything still missing a real position: sections (root and its direct children) read top-to-bottom with just a small nudge to the right, same as a document's title followed by its headings — not yet a real indent. From there down it's a classic indented tree view, the same shape as a file tree or a collapsed outline: each section's own content steps fully to the right of its parent, siblings at a given depth stack vertically without overlapping, and further nesting keeps stepping right from there, with a `group`'s box always the bounding box of its resolved members. A `group` root is a free board instead (see SPEC.md's "Node types"): no nudge, its members start at the origin and auto-placed ones stack in one column. Width is tier-based: root and its direct children share one width, `60%` of the viewport; everything deeper gets `55%`, uniformly regardless of how much deeper. Viewport width is read once, when the canvas loads — it doesn't recompute on window resize. Height is never estimated: it comes from React Flow's own measurement of each node's actual rendered content, live — the layout self-corrects as soon as a real measurement lands (and again later, e.g. as a running block's output grows). A depth-≥2 node additionally gets a `max-height` cap of 60% of the viewport height, updated when the window is resized, so one long block can't drag a whole subtree far from its parent; past the cap it scrolls internally (`.mesh-node-body`'s existing `overflow: auto`) instead of growing the box further. None of this is ever written to the file just from loading it — a node only gets its box persisted once it's actually been dragged/resized (see `touchedNodeIds` in `App.tsx`).

Edit mode's toolbar has an **Auto-layout** button that clears every non-group node's stored `x`/`y`/`w`/`h` in the file outright (`POST /api/canvas/clear-layout`), reverting the whole document to auto-placed — behind a confirmation dialog, since it can't be undone from the UI. Useful for backing out of a bunch of hand-placed positions and letting the client lay everything out fresh.

Edit mode's toolbar also has an **⚙ options** button, next to Auto-layout: it toggles `meshfox:option` declarations — `unfold` (flips whether the canvas opens with every subtree expanded or folded to a compact outline by default), `document` (opens the canvas in Document mode instead of the graph) and `auto-timestamps` (opts the document in to automatic `createdAt`/`updatedAt` stamping, off by default — see SPEC.md's "Timestamps") — via `PUT /api/options`, writing the same comment hand-editing would. See SPEC.md's "Options".

## Variables
<!-- meshfox:node id="variables" -->

Declare a shared variable in the root of the canvas. A declaration inside a child node has local scope. A block can request it through `env=`. Meshfox prepares the values needed by the selected chain, including dependencies and computed values. For example, [Variables Demo](./examples/vars.canvas.md) uses `env="$GREETING"` in the `greet` block.

```sh norun
meshfox examples/vars.canvas.md run --var GREETING=Hi plain-default greet
```

The block prints `Hi, world`. Use `meshfox configure` to review variables before running a chain.

| Source or attribute | Meaning |
| --- | --- |
| `default=` | Fallback when no higher-priority value is available |
| `from=` | Compute the value with another block |
| `nullable` | Allow an absent value, written `@null` |
| `session` | Reuse the answer within one invocation without saving it to the variable cache |
| `secret` | Use the configured secret storage policy |
| `[[env]]` | Share variable defaults through configuration |
| `[process_env]` | Set the environment of spawned processes |

**Storage.** The default `secret_store = "plaintext"` can save secret answers in `.meshfox/<filename>.env`. Set `secret_store = "keychain"` to use macOS Keychain or the Linux Secret Service. See **Secret store** in the [specification](./SPEC.md) for platform requirements and behavior when the store is unavailable.

The specification also covers resolution order, type conversion, dynamic choices, and file access. See [Typed values](./examples/typed-vars.canvas.md) for the JSON representation of numbers, booleans, and lists.

### Variables and forms
<!-- meshfox:node id="variables-and-forms" type="file" -->

[Look up value precedence, types, storage, and form behavior](./docs/reference/variables.canvas.md)

## Constraints
<!-- meshfox:node id="constraints" -->

A ` ```starlark constraint ` fence is a sandboxed Starlark contract living right in a node's own Markdown body — a way to assert invariants a canvas should hold (e.g. "every node tagged `table` has exactly one `file` child"), checked by `meshfox check` rather than only by convention. See SPEC.md's "Constraint fences" (linked above, under "File format") for the full reference. The worked example below actually runs — `meshfox check examples/constraints.canvas.md` from the repo root — and shows the newest piece: a constraint reading a `file`-type node's own already-declared target (`.content()`/`.json()`/`.yaml()`/`.toml()`/`.csv()`), the same mechanism `LICENSE.canvas.md` below uses for real, to keep this project's own dependency tables honest.

`starlark render` uses the same document API to generate Markdown, such as a live table of node counts by tag. Its source starts collapsed in WebUI and TUI; the result updates with document changes and is never written back to the source file. `md.table()`, `md.text()`, `md.link()`, `md.image()`, `md.code()` and `md.raw()` return typed `MarkdownFragment` values so builders can compose markup without escaping it twice. Both fence kinds also have `json`, `re` (regular expressions), `math` and `fmt` (`fmt.float(x, 2)` for `%.2f`). See SPEC.md's "Computed Starlark views" and the tag-summary block in the example below.

### Starlark reference
<!-- meshfox:node id="starlark-reference" type="file" -->

[Inspect nodes, check rules, and generate Markdown views](./docs/reference/starlark.canvas.md)

This reference checks its own API sections and builds a table showing which ones include an example.

### Worked example
<!-- meshfox:node id="constraints-example" type="file" -->

[examples/constraints.canvas.md](./examples/constraints.canvas.md)

## Configuration
<!-- meshfox:node id="configuration" -->

See [Configuration](./docs/reference/configuration.canvas.md) for `.meshfox/config.toml` settings, defaults and examples. The sections below describe how the core starts commands and restores a session.

When a block's effective `LANG` is unset or empty, Meshfox selects an installed UTF-8 locale (`C.UTF-8`, then `en_US.UTF-8`). If neither is available, it leaves `LANG` unchanged. Explicit `LANG`, `LC_ALL`, and other `LC_*` settings retain their normal precedence.

#### What survives a core restart

Alongside the undo history, the session database (`.meshfox/<canvas>.session.sqlite3`, covered by the repo's `.meshfox/` ignore) keeps what a restarted core needs to pick up where it left off:

- **Run history**: the last `max_runs_per_block` finished runs of every block — exit code, start and end time, and output (each bounded by `max_output_bytes`). In the browser UI the clock button in a block's header (next to `‹/›`) opens the block's run history as a modal: every kept run with its start time, exit code, duration and a `stale` mark on the left, the selected run's output on the right (↑/↓ to move, Esc to close). A reloaded tab shows each block's latest current run again. A `tty` block has a history too — exit code, time and duration, but no output (a terminal session isn't stored) — and its latest run sets the node's status badge like any other block's and is written under the block (`terminal · exit 0 · 2.8s`), also in a fresh tab or after a restart. The same data is behind `GET /api/run/history?nodeId=..&block=..` (the list) and `runId` on `/api/run/subscribe` (replay one run).
- **Which blocks already ran** successfully this session and still look unchanged, so a later "run chain" doesn't redo a dependency it already ran.
- **Values of variables** a `form` fence submitted.

**`secret` variables are never written there** — neither a form's value for one, nor a `from=` block's output for one.

A run counts as *stale* — kept in the history, flagged as such, never shown as the block's latest result — when it no longer describes the document: the block's own code, interpreter or `env=`/`deps=` changed, **or any block in its `deps=`/`from=` chain did**, or the value of a non-secret variable any of them references changed, or the session was reset (the "reset session" action). Undoing an edit makes the runs made before it current again. A `secret`'s value is not part of this check (only the fact that a block references it is), since it can't be reproduced later. Only a new run of that block replaces a stale one on screen; a run still in progress at the moment of a reset isn't marked. The freshness records and form values themselves are wiped by a reset, not just flagged.

A run that was still in flight when the core died leaves no saved output, same as it leaves no process.

**Read-only canvases.** If the canvas file, or the directory its `.meshfox/` state would go in, can't be written (a read-only mount, someone else's checkout, a container image), meshfox serves it read-only instead of failing: blocks run, and nothing is written to disk. No lock file is taken (several workers can serve the same canvas side by side), the session database and variable answers live in memory only, a `cache`d block's output isn't written into the file, and edits — from the browser, TUI, CLI or MCP — are refused with a message saying why. The browser UI hides `Edit`; the TUI's `e` and `H` are unavailable. The local `.meshfox/config.toml` is still read, and a `python_venv` block's venv goes under the system temp dir. See SPEC.md's "Read-only canvases".

**Restricting a core on request.** `--read-only` (or `MESHFOX_READ_ONLY=1`) serves a canvas the same way even when it *is* writable, as a private core that never joins a running one — so any number of them can look at one canvas side by side. `--no-exec` (or `MESHFOX_NO_EXEC=1`) keeps viewing and editing but refuses to run anything: blocks, services, `tty` sessions, debug shells. Together they make a pure viewer. A read-only core doesn't start `service` blocks, and neither switch isolates what the blocks themselves do (a script that writes into the project still does). With a `server_socket` coordinator configured, `--read-only` never uses it (`view` then serves privately and says so), and a `--no-exec` command refuses any worker that can run code instead of joining it. See SPEC.md's "Restricting a core".

### Configuration reference
<!-- meshfox:node id="configuration-reference" type="file" -->

[Look up settings, defaults, and precedence](./docs/reference/configuration.canvas.md)

## Syntax grammars: built-in vs. loadable
<!-- meshfox:node id="architecture-syntax-grammars" -->

Two independent syntax-highlighting engines, one shared grammar format (mostly): the TUI uses [`syntect`](https://github.com/trishume/syntect) (Rust, via `syntect-tmlanguage` for real `.tmLanguage.json` support), the browser UI uses [Shiki](https://shiki.style/)/[Monaco](https://microsoft.github.io/monaco-editor/) (JS, via `vscode-textmate` — the same tokenizer VS Code itself runs on). Both understand plain TextMate grammars, so one `.tmLanguage.json` file usually works unmodified on either side.

- **Built-in, nothing to configure**: `syntect`'s own bundled defaults (TUI) and Shiki's own large bundled language set (web) already cover most common languages out of the box — this is what a canvas gets with zero setup.
- **meshfox's own grammar**, for `<!-- meshfox:... -->` marker comments, is compiled into *both* binaries rather than loaded from disk — `web/src/grammars/meshfox.tmLanguage.json` (a real TextMate *injection* grammar, auto-applied on top of Markdown) and `crates/app/src/grammars/meshfox.tmLanguage.json` (an `include`-based grammar, `syntect` has no injection support at all — see below). Same rules (highlight the marker keyword, its attribute names/values), two different shapes because the two engines support different mechanisms for layering on top of an existing language.
- **meshfox's own bundled grammar *pool*** (`grammars/README.md`) — complete, standalone language grammars for anything neither engine bundles by default that meshfox itself needs, currently just Starlark (for ` ```starlark constraint ` fences, SPEC.md's "Constraint fences" — neither `syntect` nor Shiki ships one). One canonical, unmodified file the web side loads directly; where that file doesn't load into `syntect` as-is, a hand-adapted copy lives in `grammars/tui/` instead (same `<dir>/tui/<name>` shape as the user-facing override below) — the *built-in* version of that same mechanism, for meshfox's own pool rather than a user-supplied grammar.
- **User-loadable custom grammars**: drop a `.tmLanguage.json` or `.sublime-syntax` file into `.meshfox/syntax/` (next to the canvas) or `~/.meshfox/syntax/` (global, every project) — one shared repository both sides read from (`crate::syntax_registry` on the TUI side, `GET /api/syntax`/`GET /api/syntax/:name` for the browser — see "Terminal UI" and "Browser UI" in [INTERFACES.canvas.md](./INTERFACES.canvas.md) for each side's own detail). Local wins over global on a same-named clash.
- **TUI-only overrides**, `.meshfox/syntax/tui/` (and `~/.meshfox/syntax/tui/`): some real, unmodified upstream grammars simply can't load into `syntect` at all, override or not — a few (confirmed by grepping the actual upstream files, not guessed) use TextMate's `begin`/`while` construct, which `syntect`'s matching engine has no equivalent for (Markdown: 72 such rules; AsciiDoc: 244; YAML: 2 — plain programming-language grammars essentially never use it). A same-named file dropped in `tui/` overrides the plain one *for the TUI specifically*, hand-rewritten to use only constructs `syntect` supports (typically `include`-ing `syntect`'s own already-loaded default for that language, the way meshfox's own grammar does for Markdown) — the browser never sees this directory (`meshfox-server`'s own listing doesn't recurse into it), so it keeps using the original, unmodified file.
