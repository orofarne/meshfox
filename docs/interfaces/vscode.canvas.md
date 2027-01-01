<!-- meshfox:canvas -->
# VS Code
<!-- meshfox:node id="root" -->

The VS Code extension embeds the Meshfox web interface in an editor tab. Install it on macOS or Linux to open a visual canvas alongside project files.

## Install and open a file
<!-- meshfox:node id="install-and-open-a-file" -->

1. Install the [Meshfox CLI](../get-started.canvas.md#install-meshfox) and check `meshfox --version` in a terminal.
2. Install [Meshfox for VS Code](https://marketplace.visualstudio.com/items?itemName=Orofarne.meshfox-vscode) from the Marketplace.
3. Open `examples/hello.canvas.md`. VS Code selects the canvas editor for `.canvas.md` files.

For a marked Markdown file such as `examples/README.md`, use **Open as meshfox canvas**. To inspect the raw Markdown, choose **Open With… → Text Editor**.

## Run a block and edit the canvas
<!-- meshfox:node id="run-a-block-and-edit-the-canvas" -->

In **Build Then Test**, inspect the Bash commands and run the test chain. The embedded interface uses a local Meshfox process. Select **Edit** inside the canvas to move a node or save cached results.

To start a blank document, run **meshfox: New canvas** from the Command Palette.

## Locate the executable
<!-- meshfox:node id="locate-the-executable" -->

If Meshfox works in a terminal but the extension cannot find it, set `meshfox.executablePath` to the full path of the binary. A desktop launcher may supply a different search path from your shell.

See the [extension README](../../editors/vscode/README.md) for file associations and platform details. The [development canvas](../../editors/vscode/README.canvas.md) covers building and testing the extension.
