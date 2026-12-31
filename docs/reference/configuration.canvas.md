<!-- meshfox:canvas -->
# Configuration
<!-- meshfox:node id="root" -->

Meshfox reads optional settings from TOML files. Use `~/.meshfox/config.toml` for personal defaults and `.meshfox/config.toml` in a project directory for settings shared by its canvases.

Meshfox reads the personal file first. It then walks from the filesystem root to the directory containing the canvas, following the resolved path after symlinks. It reads each configuration file once.

A closer file replaces individual keys, including keys inside tables. Arrays are replaced as a whole. [Shared variables](#node-shared-variables) and [file opening rules](#node-file-opening-rules) have additional matching rules.

For example, set a theme and an output height in your personal file.

```toml
[tui]
theme = "lightfox"
output_height_pct = 30
```

In the project file, change just the height.

```toml
[tui]
output_height_pct = 40
```

A canvas in the project uses the lightfox theme and gives output 40% of the height.

## File access
<!-- meshfox:node id="file-access" -->

By default, `[files] allow` grants no extra paths. To share assets with a canvas in `project/child/`, put this in `project/.meshfox/config.toml`.

```toml
[files]
allow = ["docs"]
```

The canvas can now use `![sensor](../docs/sensor.webp)`. Relative paths start in the directory containing `.meshfox`. Absolute paths and paths starting with `~/` also work. Meshfox resolves symlinks before checking access.

Set `allow = []` in a closer file to clear inherited grants. The canvas directory and files or directories explicitly selected by the user remain available. These checks apply to Meshfox file reads. Commands still run with the permissions of their process.

## Shared variables
<!-- meshfox:node id="shared-variables" -->

Each `[[env]]` entry supplies defaults for [variables](./variables.canvas.md) requested by blocks through `env=`. With no entries, there are no shared defaults.

```toml
[[env]]
vars = { LOG_LEVEL = "info", REGION = "eu" }

[[env]]
path = ["services/api", "services/jobs"]
vars = { LOG_LEVEL = "debug" }
```

Under `services/api`, both entries match. The block gets `debug` for `LOG_LEVEL` and keeps `eu` for `REGION` if no higher-priority source supplies them.

Omit `path` to match all canvases in scope. A string or list of strings matches whole path components relative to the directory containing `.meshfox`. For the personal file this is your home directory.

For each variable, the closest matching file wins. Within that file, the most specific path wins. Later entries break ties. For ordinary inputs, explicit values, process variables, cached values and saved secrets take priority over shared defaults. Shared defaults precede the declaration's default and an interactive prompt.

## Process environment
<!-- meshfox:node id="process-environment" -->

Use `[process_env]` to set environment variables for spawned commands. By default Meshfox adds no settings from this table. Only strings count.

```toml
[process_env]
PATH = "$TOOLS/bin:$PATH"
TOOLS = "${HOME}/tools"
```

Meshfox expands `$NAME` and `${NAME}` in any declaration order. Here `$PATH` refers to the previous value, so the command searches your tools first. Cyclic references fall back to lower-priority values. Missing values expand to empty strings. Block-specific values take priority.

## Coordinator and secrets
<!-- meshfox:node id="coordinator-and-secrets" -->

Put these keys before the first table header.

```toml
server_socket = ""
secret_store = "keychain"

[[env]]
secrets = ["API_TOKEN"]
```

By default, `server_socket` is unset. Set it to the control socket of an external coordinator to let commands use that daemon. An empty string disables an inherited socket. For debugging, `MESHFOX_SERVER_SOCKET` overrides the setting for one invocation, including an empty value.

The default `secret_store` is `plaintext`. It stores saved secrets in the canvas's `.meshfox/*.env` file. Choose `keychain` to use macOS Keychain or Linux Secret Service. This enables shared secret names in `[[env]]` and the `meshfox secret` commands. The example shares the name of a stored secret without putting its value in TOML. An unknown store is an error.

## Interpreters
<!-- meshfox:node id="interpreters" -->

An interpreter macro is a named recipe for running a block. These settings select the programs used by two macros.

```toml
[interpreters.agent]
provider = "custom"
command = 'my-agent --prompt "$1"'

[interpreters.python_venv]
python = "python3.12"
```

`@agent` uses `claude` by default. Other providers are `codex`, `opencode` and `custom`. For a custom provider, supply a Bash command in `command`. The prompt is available as `$1` and `$MESHFOX_PROMPT`. Interactive sessions use `tty_command` when set and otherwise use `command`.

`@python_venv` accepts a Python command or path. If unset, Meshfox uses the project’s `requires-python` constraint from the TOML block when available, then falls back to `python3` on `PATH`. Meshfox rebuilds an incompatible virtual environment.

Macro processes receive scalar settings as environment variables. For example, the provider above becomes `MESHFOX_CONFIG_INTERPRETERS_AGENT_PROVIDER=custom`. Arrays are omitted.

## Terminal interface
<!-- meshfox:node id="terminal-interface" -->

The terminal user interface (TUI) reads these settings from `[tui]`.

| Key | Default | Behavior |
| --- | --- | --- |
| `theme` | `"darkfox"` | Select a color theme. `MESHFOX_TUI_THEME` takes priority. |
| `output_height_pct` | `20` | Initial output pane height in percent. Values outside 1–90 are ignored. |
| `editor` | unset | Command for opening the source in an external editor. |
| `clipboard` | `"terminal"` | Send the OSC 52 clipboard sequence to the terminal. Use `"system"` for the machine running Meshfox or `"text"` for manual selection. |
| `image_protocol` | `"auto"` | Choose how to draw images. Options include `iterm2`, `sixel`, `kitty`, `halfblocks` and `braille`. `MESHFOX_IMAGE_PROTOCOL` takes priority. |
| `image_colors` | `"auto"` | Select `"truecolor"` (also `"24bit"`), `256` or `16`. `MESHFOX_IMAGE_COLORS` takes priority. |

```toml
[tui]
editor = "nvim +{line} {file}"
clipboard = "text"
image_protocol = "halfblocks"
image_colors = 256
```

Press `e` to open the selected node’s source in Neovim. From the built-in editor, Ctrl+O opens the configured external editor. With this clipboard setting, you can copy text manually even if your terminal blocks OSC 52.

## File opening rules
<!-- meshfox:node id="file-opening-rules" -->

By default there are no custom rules. Use `[open]` for both clients, `[tui.open]` for the terminal or `[web.open]` for the web interface.

```toml
[open]
"*" = false
"pdf" = "system"
"png,jpg" = 'my-viewer "{file}"'

[tui.open]
"pdf" = 'my-reader "{file}" &'
```

Here the terminal launches a PDF reader in the background. The web interface uses the system PDF application. Both clients refuse unmatched files.

Matching ignores case. Meshfox ranks extension matches (including `tar.gz`) above filename patterns with `*` or `?`, then considers the catch-all `*`. Longer matches win within a class. Next come client-specific rules, then closer files. A personal `pdf` rule can therefore beat a project's `*`. Different keys tied in the same table produce an error.

Meshfox splits a command into arguments using shell quoting rules without running a shell. Use `{file}` for the path, `{name}` for the filename and `{dir}` for the containing directory. Meshfox appends the path if `{file}` is absent. A trailing `&` detaches a terminal command. Web commands always run detached.

## Session history
<!-- meshfox:node id="session-history" -->

A chain is a sequence of blocks run together. Meshfox keeps separate histories for individual blocks and chains.

| Key in `[session]` | Default | Limit |
| --- | --- | --- |
| `max_runs_per_block` | `10` | Finished runs per block, at least one. |
| `max_output_bytes` | `262144` (256 KiB) | Bytes retained from the end of each finished run's output. |
| `max_chain_runs` | `100` | Chain runs retained, at least one. |
| `max_chain_output_bytes` | `1048576` (1 MiB) | Output per chain transcript, including the output passed on to other blocks. |

```toml
[session]
max_runs_per_block = 5
max_chain_runs = 20
max_output_bytes = 0
```

This keeps run records without saving output in session history. Setting `max_output_bytes` to zero also forces the chain output budget to zero. These limits do not control output written into the Markdown file by a block with `cache`.

## Table cache
<!-- meshfox:node id="table-cache" -->

Meshfox uses the DuckDB command-line tool for `display="table"`. To limit disk use to 1 GiB and select a specific executable, set both keys in `[tables]`.

```toml
[tables]
cache_max_bytes = 1073741824
duckdb_path = "/opt/tools/bin/duckdb"
```

`cache_max_bytes` defaults to 4294967296 bytes (4 GiB). It covers imported tables and temporary files DuckDB writes to disk. Meshfox evicts unopened tables in order of least recent use. A single table larger than the budget produces an error.

`duckdb_path` is unset by default. A nonempty `MESHFOX_DUCKDB` takes priority over this setting. An invalid explicit path stops the search.

With neither override, Meshfox searches `PATH`, then checks `~/.duckdb/cli/latest/duckdb` and looks for `duckdb` in `/opt/homebrew/bin`, `/usr/local/bin` and `/usr/bin`, in that order.
