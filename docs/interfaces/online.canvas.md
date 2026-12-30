<!-- meshfox:canvas -->
# Online editor
<!-- meshfox:node id="root" -->

Open the [online editor](https://meshfox-editor.orofarne.net/) to read or edit a document without installing Meshfox. The editor runs in the browser. It can evaluate document constraints and computed views. It cannot run shell commands, start services, or submit workflow forms.

## Choose a file, folder, or pack
<!-- meshfox:node id="choose-a-file-folder-or-pack" -->

- **One file.** Open or drop a self-contained document such as [Single node](../../examples/single-node.canvas.md).
- **A folder.** Open the folder containing a canvas and its images, included files, or linked canvases. For example, keep `examples/constraints.canvas.md` beside `constraints-data/` and open the `examples/` folder.
- **A pack.** Open a `.canvas.tar.xz` archive created by `meshfox pack`. Download a new pack to keep related files together.

The editor reads the files you provide locally. To open an example from a website, download it first. The editor cannot import a canvas from a URL.

## Save your changes
<!-- meshfox:node id="save-your-changes" -->

Edit a node, apply the change, and use **Download** to keep a Markdown copy. In browsers that support direct file saving, **Save** lets you choose a destination. A local draft in this browser helps you recover unsaved edits. Download or save the file before moving to another device.

## Know when to switch to local Meshfox
<!-- meshfox:node id="know-when-to-switch-to-local-meshfox" -->

A result under a code block may come from an earlier run. To recompute it, save the file and open it in the [local web interface](./web.canvas.md). Use local Meshfox for interactive DuckDB table previews and link preview cards too.

If an image is missing, check that its relative path resolves inside the folder you opened. Adding the missing folder can fix the preview without changing the Markdown.
