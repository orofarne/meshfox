<!-- meshfox:canvas -->
# License & Third-Party Notices
<!-- meshfox:node id="root" -->

Meshfox is distributed under the [MIT License](./LICENSE). The sections below include the license text, dependency tables, and notices for bundled fonts and example material.

## Check the inventory
<!-- meshfox:node id="check-inventory" -->

Run this command from the repository root after adding a dependency.

```sh norun
meshfox check LICENSE.canvas.md
```

Two Starlark constraints compare package names with the tables in this document.

- **Rust** checks the top-level `[dependencies]` tables of the nine linked workspace manifests. It skips local path dependencies. Target-specific, build and development sections are outside this check.
- **Web** checks `dependencies` and `devDependencies` in `web/package.json`.

If a name is missing, review the package metadata for the locked version and update the corresponding table. When adding a workspace crate, link its manifest under **Backend dependencies** so the check includes it.

These rules check names only. They do not verify license expressions, transitive dependencies or the contents of a release bundle.

## Dependency notes
<!-- meshfox:node id="dependency-notes" -->

The tables record direct dependencies. To review indirect packages such as `option-ext`, `cssparser` and `selectors`, inspect the lockfiles and the dependency tree for the target platform.

### Fonts and example material
<!-- meshfox:node id="fonts-and-examples" -->

**LaTeX math** (`$…$`/`$$…$$`). Web: `remark-math` + `rehype-katex` + `katex` (all MIT; `katex` is pinned `^0.19.1` through an `overrides` entry in `web/package.json`, since `katex` 0.11–0.18 carries an advisory (GHSA-238p-pmpm-9mq7) and `rehype-katex` 7 asks for `^0.16`). The KaTeX font files that `katex`'s CSS references ship inside the browser bundle under SIL OFL-1.1 (font-file-level attribution, same as `@fontsource/fira-code`). TUI: `ratex-parser`/`ratex-layout`/`ratex-svg`/`ratex-types` (RaTeX, pure Rust, MIT) typeset a formula to SVG, which then goes through the existing `resvg` path; with its `embed-fonts` feature `ratex-svg` pulls `ratex-katex-fonts`, which embeds the same KaTeX fonts (OFL-1.1, notice in the crate's `fonts/OFL.txt`) into the binary — the glyph outlines end up inside generated SVG. Transitive additions are `MIT`/`Apache-2.0`/`MIT OR Apache-2.0` (`ab_glyph`, `owned_ttf_parser`, `phf*`, `fancy-regex`, `regex-lite`, `memmap2`, `sys-locale`, `system-fonts`, `ratex-font*`, `ratex-lexer`, `ratex-unicode-font`); no new copyleft exception.

**Third-party text in `examples/`.** `examples/navier-stokes.canvas.md` adapts the text of NASA Glenn Research Center's *Beginner's Guide to Aeronautics* page "Navier-Stokes Equations" (<https://www.grc.nasa.gov/www/BGH/nseqs.html>). NASA states that its content is generally not subject to copyright in the United States and asks to be acknowledged as the source (<https://www.nasa.gov/nasa-brand-center/images-and-media/>); the example carries that acknowledgement in its own "Attribution" node, says it is an adaptation that NASA does not endorse, and uses no NASA logos or page images (the NASA insignia and third-party material are explicitly excluded from that statement). The equations are re-typeset in LaTeX, not copied as images. Checked 2026-11-22; if the page's terms change, re-check before updating the example.

### Native and browser dependencies
<!-- meshfox:node id="dependency-uses" -->

The following examples connect package names to features. The complete direct dependency tables follow the license text.

| Feature | Packages and distribution details |
| --- | --- |
| HTTPS | The CLI and server use `rustls` with the `ring` provider. |
| Linux secret storage | The Linux build uses `secret-service` with the async-io backend. |
| Services and history | `sysinfo` supplies process statistics. `rusqlite` bundles SQLite for session databases. |
| File inputs and outputs | `blake3` tracks content and `globset` matches file patterns. |
| HTTP gateway | `axum` handles requests. `serde_urlencoded` handles form data. `unicode-normalization` normalizes paths for slugs. `ignore` reads `.meshfoxignore` rules. |
| Concurrent edits | `similar` computes line differences for three-way merges. |
| Unicode palette | `unicode_names2` provides character names. Its bundled Unicode license includes the data attribution. The build uses `unicode_names2_generator` (MIT OR Apache-2.0). |
| Computed views | `allocative` accounts for memory and `regex` provides pattern matching. |
| Markdown | `pulldown-cmark` parses Markdown, including inline color spans. |
| Portable archives | `tar` handles archive entries and `lzma-rust2` handles xz compression in both native and WebAssembly builds. Model tests use `liblzma` (MIT OR Apache-2.0) as a reference implementation. |

## MIT License
<!-- meshfox:node id="license-file" type="file" display="code" -->

[LICENSE](./LICENSE)

## Backend dependencies (Rust / crates.io)
<!-- meshfox:node id="backend-deps" -->

This table lists third-party crates used by the native application and the WebAssembly editor. It also includes platform-specific entries such as `secret-service` on Linux.

| Crate | License |
|---|---|
| allocative | Apache-2.0 |
| anyhow | MIT OR Apache-2.0 |
| async-stream | MIT |
| axum | MIT |
| base64 | MIT OR Apache-2.0 |
| blake3 | CC0-1.0 OR Apache-2.0 OR Apache-2.0 WITH LLVM-exception |
| clap | MIT OR Apache-2.0 |
| clap_complete | MIT OR Apache-2.0 |
| console_error_panic_hook | Apache-2.0 OR MIT |
| crossterm | MIT |
| csv | Unlicense OR MIT |
| edtui | MIT |
| futures-util | MIT OR Apache-2.0 |
| getrandom | MIT OR Apache-2.0 |
| globset | Unlicense OR MIT |
| ignore | Unlicense OR MIT |
| headless_chrome | MIT |
| image | MIT OR Apache-2.0 |
| js-sys | MIT OR Apache-2.0 |
| libc | MIT OR Apache-2.0 |
| lopdf | MIT |
| lzma-rust2 | Apache-2.0 |
| lsp-server | MIT OR Apache-2.0 |
| lsp-types | MIT |
| mime_guess | MIT |
| open | MIT |
| portable-pty | MIT |
| pulldown-cmark | MIT |
| ratatui | MIT |
| ratatui-image | MIT |
| ratex-layout | MIT |
| ratex-parser | MIT |
| ratex-svg | MIT |
| ratex-types | MIT |
| regex | MIT OR Apache-2.0 |
| reqwest | MIT OR Apache-2.0 |
| resvg | Apache-2.0 OR MIT |
| rmcp | Apache-2.0 |
| rpassword | Apache-2.0 |
| rusqlite | MIT |
| rust-embed | MIT |
| rustls | Apache-2.0 OR ISC OR MIT |
| schemars | MIT |
| scraper | ISC |
| secret-service | MIT OR Apache-2.0 |
| self_update | MIT |
| serde | MIT OR Apache-2.0 |
| serde_json | MIT OR Apache-2.0 |
| serde_norway | MIT OR Apache-2.0 |
| serde_urlencoded | MIT OR Apache-2.0 |
| shlex | MIT OR Apache-2.0 |
| similar | Apache-2.0 |
| starlark | Apache-2.0 |
| syntect | MIT |
| syntect-tmlanguage | MIT OR Apache-2.0 |
| sysinfo | MIT |
| tar | MIT OR Apache-2.0 |
| tera | MIT |
| thiserror | MIT OR Apache-2.0 |
| time | MIT OR Apache-2.0 |
| tokio | MIT |
| tokio-tungstenite | MIT |
| toml | MIT OR Apache-2.0 |
| tower-http | MIT |
| unicode-normalization | MIT OR Apache-2.0 |
| unicode_names2 | (MIT OR Apache-2.0) AND Unicode-DFS-2016 |
| uuid | Apache-2.0 OR MIT |
| wasm-bindgen | MIT OR Apache-2.0 |

The rule reads each file node directly below this section. For example, adding a package to `crates/wasm/Cargo.toml` without a matching table row produces a failure naming the package.

```starlark constraint name="every-direct-dep-is-documented"
def _table_names(text):
    names = []
    for raw_line in text.split("\n"):
        line = raw_line.strip()
        if not line.startswith("|"):
            continue
        cells = line.split("|")
        if len(cells) < 3:
            continue
        name = cells[1].strip()
        if name == "" or name == "Crate" or name.startswith("-"):
            continue
        names.append(name)
    return names

def _real_deps(dep_table):
    names = []
    for name in dep_table:
        v = dep_table[name]
        if type(v) == "dict" and "path" in v:
            continue  # workspace-internal crate, not third-party
        names.append(name)
    return names

manifests = [c for c in self.children() if c.type == "file"]
documented = _table_names(self.text)
actual = {}
for m in manifests:
    data = m.toml()
    if data == None or "dependencies" not in data:
        fail(m.id + ": could not read/parse Cargo.toml")
    else:
        for name in _real_deps(data["dependencies"]):
            actual[name] = True

for name in actual:
    if name not in documented:
        fail(name + " is a direct dependency (cargo) but has no entry in the table above")
```

### core/Cargo.toml
<!-- meshfox:node id="core-cargo-toml" type="file" -->

[core/Cargo.toml](crates/core/Cargo.toml)

### server/Cargo.toml
<!-- meshfox:node id="server-cargo-toml" type="file" -->

[server/Cargo.toml](crates/server/Cargo.toml)

### cli/Cargo.toml
<!-- meshfox:node id="cli-cargo-toml" type="file" -->

[cli/Cargo.toml](crates/cli/Cargo.toml)

### app/Cargo.toml
<!-- meshfox:node id="app-cargo-toml" type="file" -->

[app/Cargo.toml](crates/app/Cargo.toml)

### model/Cargo.toml
<!-- meshfox:node id="model-cargo-toml" type="file" -->

[model/Cargo.toml](crates/model/Cargo.toml)

### math/Cargo.toml
<!-- meshfox:node id="math-cargo-toml" type="file" -->

[math/Cargo.toml](crates/math/Cargo.toml)

### export/Cargo.toml
<!-- meshfox:node id="export-cargo-toml" type="file" -->

[export/Cargo.toml](crates/export/Cargo.toml)

### wasm/Cargo.toml
<!-- meshfox:node id="wasm-cargo-toml" type="file" -->

[wasm/Cargo.toml](crates/wasm/Cargo.toml)

### webui/Cargo.toml
<!-- meshfox:node id="webui-cargo-toml" type="file" -->

[webui/Cargo.toml](crates/webui/Cargo.toml)

## UI dependencies (npm)
<!-- meshfox:node id="ui-deps" -->

The first table covers `dependencies` in `web/package.json`. The second covers development tools. The Fira Code font files are distributed under SIL OFL-1.1.

| Package | License |
|---|---|
| @fontsource/fira-code | OFL-1.1 |
| @monaco-editor/react | MIT |
| @shikijs/monaco | MIT |
| @xterm/addon-fit | MIT |
| @xterm/addon-image | MIT |
| @xterm/xterm | MIT |
| @xyflow/react | MIT |
| anser | MIT |
| katex | MIT |
| monaco-editor | MIT |
| react | MIT |
| react-dom | MIT |
| react-markdown | MIT |
| rehype-katex | MIT |
| remark-gfm | MIT |
| remark-math | MIT |
| shiki | MIT |

Build and test tools from `devDependencies` follow.

| Package | License |
|---|---|
| @playwright/test | Apache-2.0 |
| @types/katex | MIT |
| @types/node | MIT |
| @types/react | MIT |
| @types/react-dom | MIT |
| @vitejs/plugin-react | MIT |
| binaryen | Apache-2.0 |
| typescript | Apache-2.0 |
| vite | MIT |

Cross-checked against `package.json` below (`web/package.json`, read via `.json()`): every key under both `dependencies` and `devDependencies` must have a row in one of the two tables above.

```starlark constraint name="every-direct-dep-is-documented"
def _table_names(text):
    names = []
    for raw_line in text.split("\n"):
        line = raw_line.strip()
        if not line.startswith("|"):
            continue
        cells = line.split("|")
        if len(cells) < 3:
            continue
        name = cells[1].strip()
        if name == "" or name == "Package" or name.startswith("-"):
            continue
        names.append(name)
    return names

pkg_nodes = [c for c in self.children() if c.type == "file"]
pkg = pkg_nodes[0].json() if len(pkg_nodes) == 1 else None
if pkg == None:
    fail("package.json: could not find/read/parse web/package.json")
else:
    documented = _table_names(self.text)
    actual = list(pkg.get("dependencies", {}).keys()) + list(pkg.get("devDependencies", {}).keys())
    for name in actual:
        if name not in documented:
            fail(name + " is a direct dependency (npm) but has no entry in either table above")
```

### package.json
<!-- meshfox:node id="package-json" type="file" -->

[package.json](web/package.json)

## Static-site fonts
<!-- meshfox:node id="static-site-fonts" -->

The continuous-paper site template (`site-template-paper/`) bundles unmodified upstream WOFF2 font files. These are static assets, not additional Rust or npm dependencies.

| Font | Weights | License | Copyright |
|---|---|---|---|
| DotMatrix Code | Regular (400) | SIL OFL-1.1 | Copyright 2026 The DotMatrix Project Authors |
| IBM Plex Sans | Regular (400), Medium (500), SemiBold (600) | SIL OFL-1.1 | Copyright © 2017 IBM Corp.; Reserved Font Name "Plex" |

Original copyright and license texts are preserved byte-for-byte beside the font files:

- [DotMatrix license](site-template-paper/fonts/LICENSE-dotmatrix.txt)
- [IBM Plex Sans license](site-template-paper/fonts/LICENSE-ibm-plex-sans.txt)
- [Original download sources, retrieval date and SHA-256 checksums](site-template-paper/fonts/SOURCES.txt)

The font files remain under their original OFL-1.1 terms; the site's code and documents keep their own licenses. Each exported page references the site's root `fonts/fonts.css`, so font loading requires no Google Fonts or jsDelivr requests.

