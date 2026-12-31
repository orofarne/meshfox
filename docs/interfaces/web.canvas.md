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

A **coordinator** manages one worker process per open document. The HTTP gateway gives browsers a single address for all those workers. Each worker listens on its own local port. The macOS menu-bar coordinator does not start an HTTP gateway.

### Start a local index
<!-- meshfox:node id="gateway-index" -->

From the repository root, start a gateway for the examples. This command disables execution and editing for the workers it starts.

```sh norun
mkdir -p "$HOME/.meshfox"
meshfox --read-only --no-exec serve --socket "$HOME/.meshfox/examples.sock" --http 127.0.0.1:4590 --root examples
```

Open [the local index](http://127.0.0.1:4590/). Select **hello.canvas.md**. The first request starts its worker. The worker can exit automatically after the last tab closes. Stop the coordinator with Ctrl+C.

| Address | Response |
| --- | --- |
| `/` | Searchable list with running canvases first |
| `/_/index.json` | Machine-readable index |
| `/c/<slug>/` | One canvas. The slug combines its file name with eight characters derived from its path relative to the root. |

Copy a canvas URL from the index. Moving the whole tree preserves the address if its relative path stays the same. Renaming a file changes its address. A missing trailing slash redirects to the canonical path.

The default root is the current directory. The index includes `*.canvas.md` and other Markdown files whose first line is the Meshfox canvas marker. It skips hidden entries and symlinks.

### Exclude generated directories
<!-- meshfox:node id="gateway-ignore" -->

Place a `.meshfoxignore` file in the served directory. For example, exclude dependencies and build products from a large checkout mounted in Docker or WSL2.

```gitignore
node_modules/
target/
build/
/drafts/
```

Patterns follow Git ignore syntax. A leading slash anchors a pattern to the directory containing the ignore file. A deeper file can override earlier rules. Meshfox does not automatically exclude `target` or `node_modules`.

Scanning runs in the background. The index refreshes while it displays **Scanning…**. If a request returns HTTP 503 during the initial scan, wait for the interval in `Retry-After`. A partial index or slow scan is a reason to check the server log and narrow the root.

### Sign in and restrict access
<!-- meshfox:node id="gateway-access" -->

For a health check, request `/_/ping`. The Docker image uses this endpoint to check that the gateway responds.

The default listener is `127.0.0.1:4590`. A loopback listener accepts local connections without a token unless you configure one. The Windows helper configures a token even on loopback. The Docker image listens on all interfaces inside the container and publishes the port locally in the [tutorial](../get-started.canvas.md).

For other listening addresses, Meshfox requires a token. It uses the first available source in this order.

1. A nonempty `MESHFOX_TOKEN` environment variable.
2. The first line of the file supplied with `--token-file`.
3. A token generated and printed once when the gateway starts.

In a browser, enter the token at the index. The browser receives an `HttpOnly`, `SameSite=Strict` session cookie used for requests and live updates. Scripts can send a bearer token. For example, with the token already in your shell environment, request the local index as JSON.

```sh norun
curl -fsS -H "Authorization: Bearer $MESHFOX_TOKEN" http://127.0.0.1:4590/_/index.json
```

Repeated failures from the same address trigger HTTP 429 after ten failed attempts in a minute. Check the token before retrying.

**Execution permissions.** With execution enabled, a signed-in user can run commands as the gateway’s operating system user. The file picker stays under `--root`, but commands can access other paths available to that user. Use `--no-exec` to disable commands. Add `--read-only` to prevent document edits too.

### Connect through a reverse proxy
<!-- meshfox:node id="gateway-proxy" -->

The gateway serves plain HTTP. For remote access, terminate HTTPS at a reverse proxy and keep the gateway reachable only from that proxy. The example assumes a proxy on the same host and an existing private token file.

```sh norun
meshfox --no-exec serve --socket "$HOME/.meshfox/notes.sock" \
  --http 127.0.0.1:4590 --root notes \
  --token-file "$HOME/.meshfox/notes.token" \
  --allowed-host notes.example.org --public-url https://notes.example.org/ \
  --trust-proxy
```

- Preserve the public `Host` and forward WebSocket upgrades for live updates. For a path prefix, strip it before forwarding and include it in the public URL.
- Repeat `--allowed-host` for additional names. Loopback listeners accept local names as well. A non-loopback listener with no list accepts any host name. A supplied browser `Origin` must match the page origin.
- Enable `--trust-proxy` only when the proxy sets the forwarding headers itself. The last `X-Forwarded-For` address identifies the client for rate limits. `X-Forwarded-Proto: https` enables the cookie’s `Secure` attribute.
- `--public-url` controls the link opened or printed by `meshfox view` and `meshfox cores open`. It does not change the listener or configure routing.

### Work with remote files
<!-- meshfox:node id="gateway-files" -->

The browser opens a linked canvas in a new tab at its gateway address. A link to another file opens as a normal browser link. Actions that would open an application or folder on the server are hidden.

The TUI, CLI and MCP server use the coordinator’s Unix socket. For a container named `meshfox`, run `docker exec meshfox meshfox cores list` on the host to query the coordinator from inside the container.

## Add syntax highlighting
<!-- meshfox:node id="web-syntax" -->

The browser uses Shiki for previews and Monaco for editing. To add a TextMate grammar for a project, place its `.tmLanguage.json` file under `.meshfox/syntax/` beside the canvas. Use `~/.meshfox/syntax/` for a personal grammar shared across projects. See [Reference](../../REFERENCE.canvas.md) for supported formats.
