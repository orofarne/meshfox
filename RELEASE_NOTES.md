# Release notes for the next Meshfox release

## Migrating existing documents and scripts

### Run inputs

Replace `meshfox project.canvas.md run --set REGION=eu build` with
`meshfox project.canvas.md run --var REGION=eu build`. The value applies to
one run. Use `meshfox project.canvas.md configure` to save a setting.
The `form submit --set` command keeps its spelling.

A matching environment variable no longer supplies a declared variable
automatically. Pass it explicitly, for example with
`meshfox project.canvas.md run --var-from-env REGION:CI_REGION build`.
The command fails if `CI_REGION` is missing.

### Answers and resets

Replace the deprecated variable flag `session` with `ephemeral`. Both
spellings still work. Validation warns about the old spelling.

- Node-scoped answers now persist until reset. Add `ephemeral` to ask again
  on later runs. Paths chosen for ephemeral files and directories no longer
  supply later previews.
- A form remembers the fields you edit. Sending an untouched field does
  not save a one-time override. Sending a required default confirms it.
- A form reset removes answers for its fields. A session reset keeps root
  answers and configured values, forgets node-scoped answers, clears
  `@tmp` and marks finished runs stale.
- Use `meshfox project.canvas.md configure --clear REGION` to remove both
  the configured value and the remembered answer.

### Included files

An `include` node displays the referenced Markdown. Its blocks, forms,
computed tables, constraints and variable declarations no longer participate
in the host document. Open the original canvas or use a `canvas` block to
run it. Move declarations needed by the host into the host.

### Static HTML export (experimental)

- Replace `#heading-*` links on plain Markdown pages with GitHub-style
  heading IDs. For example, **Template settings** uses `#template-settings`.
  Canvas pages keep `#node-<id>`.
- Export now rejects page collisions, including paths differing only in
  case. Use `--recursive --routes routes.toml` to assign distinct paths.
  See [the export guide](./EXPORT.canvas.md) for the two VS Code guides.

## Security: other web pages can no longer reach a running canvas

A worker, as started by `meshfox view`, answered any page open in your
browser, which could read, change and run the canvas. It now answers only
its own web interface, the VS Code webview and local programs. Opening a
worker under a host name other than `127.0.0.1`, `localhost` or `[::1]`,
for example through a forwarded port with its own domain, is refused; an SSH
tunnel to `localhost` works. `meshfox serve` is the way to share over a
network.

## Typing in the web editor no longer scrambles the text

On a busy machine, or in a large node, the cursor of the node editor and of
Source mode could jump to the end of the text while you typed, and the rest
of what you typed landed there.

## The failure mark follows the latest run of a block

A block with arguments no longer keeps its node and every parent marked as
failed because of one old set of arguments: a later run of the block clears
the mark, whatever arguments it used. Runs made by one request don't clear
each other. The web UI now marks a stopped block as failed too, as the
terminal UI does.

## Online editor

The editor bundles seven examples. Open one from the launcher or use
`?example=forms.canvas.md`. You can edit a local copy. Execution stays disabled.
