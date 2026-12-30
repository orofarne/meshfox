<!-- meshfox:canvas -->
# Checks and publishing
<!-- meshfox:node id="root" -->

Check a document before sharing it, then export a static site. Static HTML export is experimental.

## Catch missing information before publishing
<!-- meshfox:node id="checking-that-documentation-stays-consistent" -->

Run two checks on [the project memory example](../../examples/second-brain.canvas.md):

```sh norun
meshfox validate examples/second-brain.canvas.md
meshfox check examples/second-brain.canvas.md
```

The first checks the document structure. The second evaluates its rules. In a copy, remove the `**Why:**` line from the reporting pipeline decision. Repeat both commands with the copy’s path. The structure should still pass, while the rule reports the missing reason.

For a repository-wide example, see how [Dependency licenses](../../LICENSE.canvas.md) checks manifests against documented dependencies. Keep the referenced files available when running these checks in CI.

## Export a static site
<!-- meshfox:node id="publishing-a-canvas-as-a-static-site" -->

Use the [Hello Project](../../examples/hello.canvas.md) canvas and the paper template in this repository. Choose a new output directory to keep earlier exports intact.

```sh norun
meshfox static examples/hello.canvas.md --template ./site-template-paper --out ./hello-site
```

Open `hello-site/index.html` and compare the saved build output with the source. The exported page shows a snapshot. Running a block locally requires exporting again to publish its new output.

For a site with linked documents, review `--copy-files` and `--recursive` in [Export](../../EXPORT.canvas.md). Check which files will be published. [Templates](../../TEMPLATES.md) explains how to supply your own layout.
