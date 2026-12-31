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

## Navigate a spatial map
<!-- meshfox:node id="tui-spatial" -->

Expand a node with at least two children that all have saved `x` and `y` coordinates. The tree pane shows a compact map. A root group always opens as a board.

In Nested groups, select **Backend** and press Enter to expand or fold its frame. Esc folds the enclosing group. Press `d` to expand all groups, then press it again to fold them. Select a card to inspect its incoming and outgoing connections. Press `a` to toggle all extra arrows. A marker such as `×2` represents multiple arrows between the same cards.

## Inspect output and history
<!-- meshfox:node id="tui-history" -->

Run `test` twice in Hello Project. In Document, select the block and press `L`. Choose a run with `j` or `k`. Compare the exit codes and durations. Page Up and Page Down scroll the saved output. Press Esc or `q` to close history.

| Key | While Document has focus |
| --- | --- |
| `[` and `]` | Select the previous or next block. |
| Enter | Fold or expand the selected block and its output. |
| `c` | Fold only the source to keep the result visible. |
| Esc | Clear the selection and return to node actions. |
| Ctrl+W | Focus Output. Press again to return to the previous pane. |
| `?` | Open the key reference. |

An interactive `tty` block takes over the terminal until it exits. Its history includes the exit status and duration. Terminal contents are not recorded. A stale run remains in history after its inputs change. To clear remembered results and submitted form values, use Ctrl+P and select **Reset session**.

## Select and copy text
<!-- meshfox:node id="tui-copy" -->

In Document or Output, press `v`, move to the first character, press Space and extend the selection with the arrow keys. Press `y` to copy and Esc to leave cursor mode. You can also drag over text or double-click a word. In a full-screen table, `y` copies the selected cell.

The default clipboard method sends an OSC 52 escape sequence to the terminal. If your terminal blocks clipboard requests over SSH, open Ctrl+P and choose **Copy selection: show as plain text**. Copy with the terminal’s own controls, then press Enter or Esc to return. The system clipboard option acts on the machine running Meshfox.

## Edit with another program
<!-- meshfox:node id="tui-editor" -->

Set the editor in `.meshfox/config.toml`. For example, use Neovim at the selected node’s line.

```toml
[tui]
editor = "nvim +{line} {file}"
```

With this setting, `e` opens Neovim directly. Ctrl+O sends an already open built-in editor buffer to the configured program. Meshfox gives the program a temporary `.canvas.md` file. Save it and exit to submit the change. A graphical editor must wait until the file closes, for example `code --wait -g {file}:{line}:{col}`.

Meshfox splits quoted arguments and substitutes `{file}`, `{line}` and `{col}`. Shell expansions and pipes are unavailable. If the command omits `{file}`, Meshfox appends the path and supplies position arguments for recognized editors.

### Resolve concurrent changes
<!-- meshfox:node id="tui-conflicts" -->

If another client saved the file, Meshfox can merge changes to separate lines. Overlapping edits or an unavailable original revision open a comparison. The disk version appears on the left and your buffer on the right.

- Use `n` and `N` to jump between conflicts marked `!`. Use `h` and `l` to pan.
- Press Esc to return to the buffer and reconcile the changes yourself.
- Press `t` to replace your buffer with the disk version. Press `m` only if you intend to overwrite the current file with your buffer.

### Complete attributes and edit structure
<!-- meshfox:node id="tui-completion" -->

In the built-in editor, move to a node marker or a runnable fence and press Ctrl+Space. Use Ctrl+T if the terminal intercepts Ctrl+Space. Choose an attribute to insert it. Inside a `tags` value, the editor can suggest tags already in the document.

Save before using Ctrl+P for structural edits such as creating a sibling, moving a node or changing its ID. The editor stays open on the updated source. Ctrl+G searches Unicode symbols by name or code point. In Normal mode, Esc warns about unsaved edits. Pressing it again discards them.

## Open links and files
<!-- meshfox:node id="tui-links" -->

Press `o` on a text or link node to list destinations. Use the arrow keys and Enter or select a row with `1` through `9`. Web and email links open in the system handler. Relative links in this list are displayed only.

On a file node, `o` opens the target. A linked canvas opens inside the TUI. To choose a viewer for other files, add opening rules to `.meshfox/config.toml`.

```toml
[tui.open]
pdf = "zathura {file} &"
"csv,tsv" = "system"
```

The trailing `&` leaves the terminal available while Zathura runs. See [Configuration](../reference/configuration.canvas.md) for rule precedence and clipboard settings.

## Themes and image rendering
<!-- meshfox:node id="tui-themes" -->

Compare themes in the current terminal or write an HTML preview. Then try a light theme for one session.

```sh norun
meshfox theme-preview
meshfox theme-preview --html --out tui-editor-themes.html
MESHFOX_TUI_THEME=lightfox meshfox tui examples/hello.canvas.md
```

The default is `darkfox`. Meshfox looks for a named theme in the project’s `.meshfox/themes/tui/`, then in `~/.meshfox/themes/tui/`, then among the built-in themes.

Save this as `.meshfox/themes/tui/notes.toml` beside a canvas. To use it, set `theme = "notes"` in the `[tui]` table of that project’s configuration.

```toml
name = "notes"
extends = "darkfox"

[ui]
accent = "#a7c080"

[editor]
keyword = "#83c6d9"
```

The `ui` table controls the interface and rendered output. The `editor` table controls syntax colors. Use a hex color, an ANSI value such as `ansi:light-green` or `ansi:120`, or `default` for the terminal color. See the [default palette](https://github.com/orofarne/meshfox/blob/main/crates/core/src/themes/darkfox.toml) for the keys.

For an image test, open the same document twice with different renderers.

```sh norun
MESHFOX_IMAGE_PROTOCOL=braille meshfox tui examples/svg.canvas.md
MESHFOX_IMAGE_PROTOCOL=halfblocks meshfox tui examples/svg.canvas.md
```

Automatic detection uses Braille when a graphics protocol is unavailable. Braille needs a font with the corresponding glyphs. You can force `kitty`, `sixel` or `iterm2` if the terminal supports it. Linked canvases keep the same renderer and font metrics. If colors look wrong over SSH or tmux, try `MESHFOX_IMAGE_COLORS=256` for one session.
