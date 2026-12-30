<!-- meshfox:canvas -->
# Web UI
<!-- meshfox:node id="root" -->

Use the local web interface to arrange cards, inspect results, or run a workflow. The browser displays the document. The Meshfox process on your computer reads the files and runs the commands.

From a Meshfox checkout, open [Hello Project](../../examples/hello.canvas.md):

```sh norun
meshfox view examples/hello.canvas.md
```

## Read the page or explore the graph
<!-- meshfox:node id="read-the-page-or-explore-the-graph" -->

Select **Document** to read the sections in order. Switch back to the graph to see their positions and arrows. A canvas with just one node opens as a page automatically.

Find **Build Then Test**. Inspect the two Bash commands and run the dependency chain for `test`. On a fresh run, look for `building...` followed by `testing...`. See [Concepts](../concepts.canvas.md) for how the order is determined.

## Edit and save
<!-- meshfox:node id="edit-and-save" -->

Select **Edit** to move a card or change a node. Use **Apply** to save the title and body while keeping the editor open. **Cancel** discards changes since the last save. Use **Source** to work on the Markdown file as a whole.

By default you can run commands before entering Edit mode. Enable editing if you want to write the output of a block marked `cache` back to the file.

## Open a file without running commands
<!-- meshfox:node id="open-a-file-without-running-commands" -->

To inspect a canvas with both editing and command execution disabled, start a restricted session:

```sh norun
meshfox --read-only --no-exec view examples/hello.canvas.md
```

Use `--no-exec` alone if you want to edit the document. The `--read-only` flag alone still allows commands to run.

## Serve a directory over HTTP
<!-- meshfox:node id="serve-http" -->

Use `meshfox serve --http` when you need a browser index of multiple canvases. The gateway lists files under `--root`. A command runs on the machine hosting the gateway, and file pickers refer to that machine.

Start with `meshfox serve --help` to review socket and address settings. The default HTTP address is `127.0.0.1:4590`. For a non-loopback address, review the token settings in `meshfox serve --help`. The gateway serves plain HTTP. Meshfox supports TLS termination at a reverse proxy. The macOS menu-bar app does not provide an HTTP gateway.
