<!-- meshfox:canvas -->
# meshfox
<!-- meshfox:node id="meshfox" -->

```
 /\_/\
( ¬‿¬ )──●──●──●
  c c
```

**Documents that do things.** Meshfox is in beta (β).

Write instructions in Markdown, run commands alongside them and save the results in the same file. Meshfox calls this document a **canvas**. This README is one.

[Website](https://meshfox.orofarne.net/) · [First tutorial](./docs/get-started.canvas.md) · [Online editor](https://meshfox-editor.orofarne.net/) · [Releases](https://github.com/orofarne/meshfox/releases)

[![Quality Gate Status](https://sonarcloud.io/api/project_badges/measure?project=orofarne_meshfox&metric=alert_status)](https://sonarcloud.io/summary/new_code?id=orofarne_meshfox)

Read a canvas as a page, let Meshfox arrange its sections as a tree, or place cards by hand. Moving a test above its build changes the layout. The document keeps its reading order, and dependencies still determine which command runs first.

## Install
<!-- meshfox:node id="install" -->

On macOS or Linux with Homebrew, run these commands in a terminal.

```sh norun
brew install orofarne/tap/meshfox
meshfox --version
```

For the [installation script](./scripts/install.sh), [Docker](./docs/get-started.canvas.md#docker) or [Windows with WSL2](./docs/get-started.canvas.md#windows-with-wsl2), see [Get started](./docs/get-started.canvas.md). The online editor lets you read and edit files without installing Meshfox. Command execution is disabled there.

**From source.** For a first build, follow [Development](./DEVELOPMENT.canvas.md). If you already have Meshfox, the block below calls the install step in that document. By default it replaces `/usr/local/bin/meshfox`. Review the destination before running it.

```meshfox name="install-from-source"
canvas: DEVELOPMENT.canvas.md
run: install
```

## Try a runbook
<!-- meshfox:node id="try-a-runbook" -->

A runbook describes the steps of a task. In [Hello Project](./examples/hello.canvas.md), deployment depends on a test, and the test depends on a build. From the repository root, ask Meshfox to run the last step.

```sh norun
meshfox examples/hello.canvas.md run --fresh examples deploy-example deploy
```

The three Bash commands only print messages. The `--fresh` flag repeats the prerequisites even if you ran them earlier.

```text
building...
testing...
deploying...
```

Open the same document with `meshfox view examples/hello.canvas.md` to inspect the commands and their results in a browser.

## Documentation
<!-- meshfox:node id="documentation" -->

| Task | Start here |
| --- | --- |
| Run a single file and save output | [First tutorial](./docs/get-started.canvas.md) |
| Understand structure, layout and execution | [Concepts](./docs/concepts.canvas.md) |
| Automate a task or explore data | [Guides](./docs/guides.canvas.md) · [Examples](./examples/README.md) |
| Choose an editor or connect an agent | [Interfaces](./docs/interfaces.canvas.md) |
| Look up commands, syntax or export options | [CLI](./CLI.canvas.md) · [Reference](./REFERENCE.canvas.md) · [Export](./EXPORT.canvas.md) |
| Build Meshfox or an integration | [Project](./PROJECT.canvas.md) · [Development](./DEVELOPMENT.canvas.md) |

## License
<!-- meshfox:node id="license" -->

Meshfox is distributed under the MIT License.

### LICENSE
<!-- meshfox:node id="license-file" type="file" display="code" -->

[LICENSE](./LICENSE)

### Dependency licenses
<!-- meshfox:node id="license-deps" type="file" -->

[LICENSE.canvas.md](./LICENSE.canvas.md)
