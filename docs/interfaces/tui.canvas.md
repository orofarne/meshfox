<!-- meshfox:canvas -->
# Terminal UI
<!-- meshfox:node id="root" -->

Use the terminal UI (TUI) to browse a document, edit Markdown, and run a chain without leaving your terminal.

```sh norun
meshfox tui examples/hello.canvas.md
```

## Run a test with its prerequisites
<!-- meshfox:node id="run-a-test-with-its-prerequisites" -->

Select **Build Then Test** in the tree. Use Tab to focus the Document pane and `[` or `]` to select `test`. Press `r` to run the chain. If a picker appears, choose `test`.

| Key | Action |
| --- | --- |
| Tab / Shift+Tab | Move between the tree and Document |
| `r` | Run with dependencies |
| `R` | Run the selected block without its explicit dependencies |
| Ctrl+W | Focus the output console |
| `s` | Inspect services |
| Ctrl+P | Search commands |

In a fresh session the build message precedes the test message. An unchanged dependency may be skipped on a later run.

## Edit the source
<!-- meshfox:node id="source-editor-keybindings" -->

Press `e` in the main view to open the selected node’s file. This is a modal editor. Press `i` to insert text and Esc to return to Normal mode.

| Key | Action in the source editor |
| --- | --- |
| Ctrl+S | Validate and save |
| Ctrl+N | Turn the current heading into a node |
| Ctrl+O | Open the configured external editor |
| Ctrl+G | Insert a Unicode symbol |
| Esc in Normal mode | Leave the editor |

If validation fails, fix the reported section and save again. To work in a separate Markdown editor, see [Neovim](./neovim.canvas.md).

## Explore a board or adjust the display
<!-- meshfox:node id="explore-a-board-or-adjust-the-display" -->

Open [Nested groups](../../examples/nested-groups.canvas.md) to see how positioned cards appear in a compact spatial view. Press `d` to inspect the group frames.

For images, start with automatic detection. Set `MESHFOX_IMAGE_PROTOCOL=braille` for a text-based fallback. Use `meshfox theme-preview` to compare palettes in your terminal.
