<!-- meshfox:canvas -->
# Neovim
<!-- meshfox:node id="root" -->

Use Neovim to edit the Markdown source. The plugin highlights Meshfox markers and attributes. The optional language server checks the current buffer, including unsaved edits. Run blocks from the CLI or [terminal UI](./tui.canvas.md).

## Install the plugin
<!-- meshfox:node id="install-the-plugin" -->

Use Neovim 0.11 or later for the built-in language server setup. Highlighting alone works from 0.10. Building the parser requires the Tree-sitter CLI and a C toolchain.

Review **Install** in the [Neovim plugin guide](../../editors/neovim/README.canvas.md) first. The install block replaces plugin files in the configured destination. From the repository root:

```sh norun
meshfox lsp --help
meshfox editors/neovim/README.canvas.md run install install
nvim examples/hello.canvas.md
```

## Check the buffer
<!-- meshfox:node id="check-the-buffer" -->

Run `:set filetype?` and look for `markdown.meshfox`. The plugin recognizes `.canvas.md` filenames and Markdown files whose first line carries the Meshfox canvas marker.

Run `:checkhealth vim.lsp` to check that the `meshfox` client is attached. If highlighting works but diagnostics are absent, verify that Neovim can find the `meshfox` executable.

## Inspect a change before saving
<!-- meshfox:node id="inspect-a-change-before-saving" -->

Open the document outline with `:lua vim.lsp.buf.document_symbol()`. In a scratch copy, type a duplicate node ID and inspect the diagnostic. Undo the edit before saving.

The language server reads the current buffer. Use `meshfox validate` on the saved file to check included files and `meshfox check` to evaluate document rules.
