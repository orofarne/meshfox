<!-- meshfox:canvas -->
# Project
<!-- meshfox:node id="root" -->

Start here to build Meshfox, trace a change through the code, or work on an editor integration. The [source repository](https://github.com/orofarne/meshfox) contains the application and these documents. [Releases](https://github.com/orofarne/meshfox/releases) provide prebuilt binaries.

| Task | Start with |
| --- | --- |
| Trace a block from the browser to a saved result | [Architecture](#node-architecture) |
| Build from source or choose a test suite | [Development](#node-development) |
| Change the browser-only editor | [Online editor](#node-online-editor) |
| Build an editor integration or the macOS app | [Clients](#node-clients) |
| Check dependency notices | [Licenses](#node-licenses) |

## Architecture
<!-- meshfox:node id="architecture" type="file" -->

[Follow a test run through the coordinator, worker and document model](./ARCHITECTURE.canvas.md)

## Development
<!-- meshfox:node id="development" type="file" -->

[Build the CLI and web interface, run tests, or package a release](./DEVELOPMENT.canvas.md)

This document contains executable blocks. Read the selected block and its dependencies before running it. The full check can download tools, create a Linux virtual machine and build release binaries.

## Online editor
<!-- meshfox:node id="online-editor" type="file" -->

[Build and test the WebAssembly editor](./web/wasm-editor/README.md)

The online editor runs the document model in a browser. Use this build to test local file handling, drafts and previews with command execution disabled.

## Clients
<!-- meshfox:node id="clients" -->

Each integration keeps its build instructions beside its source files. For everyday use, see [Interfaces](./docs/interfaces.canvas.md).

### VS Code
<!-- meshfox:node id="vscode" -->

From the repository root, compile the extension and open its directory in VS Code.

```sh norun
cd editors/vscode
npm install
npm run compile
code .
```

Press F5 to open the Extension Development Host. Open a canvas in that window and check that its nodes appear. The extension needs a Meshfox binary. See the [extension development guide](https://github.com/orofarne/meshfox/blob/main/editors/vscode/README.canvas.md) for packaging and end-to-end tests.

### Neovim
<!-- meshfox:node id="neovim" type="file" -->

[Build the Tree-sitter parser and test highlighting and diagnostics](./editors/neovim/README.canvas.md)

### macOS menu-bar app
<!-- meshfox:node id="macos" type="file" -->

[Build the experimental app and its installer](./macos/app.canvas.md)

## Licenses
<!-- meshfox:node id="licenses" type="file" -->

[Read the MIT license and third-party notices](./LICENSE.canvas.md)

Run `meshfox check LICENSE.canvas.md` from the repository root after changing dependencies. The checks report missing package names. Review the license terms and notices separately.
