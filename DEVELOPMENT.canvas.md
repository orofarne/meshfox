<!-- meshfox:canvas -->
# Development
<!-- meshfox:node id="development" -->

Build the browser interface before compiling the native application. Release builds embed a snapshot of `web/dist`. Debug builds read the files from disk. With an empty asset directory the server can respond to API requests, but the browser cannot display the editor.

<!-- meshfox:var name="INSTALL_PATH" prompt="Install prefix?" default="/usr/local/bin" -->

Use stable Rust from [rustup](https://rustup.rs/), Git and Node.js with npm. The release workflow uses Node.js 24. Run these commands from the repository root.

```sh norun
(cd web && npm ci && npm run build)
cargo build -p meshfox-cli
target/debug/meshfox --version
target/debug/meshfox validate examples/hello.canvas.md
```

A successful validation reports the file and node count. To open the same document, run `target/debug/meshfox view examples/hello.canvas.md`. You can also use `cargo run -p meshfox-cli -- validate examples/hello.canvas.md` before installing the CLI.

**Choose a check.** Each row names a node and block in this document. For example, `target/debug/meshfox DEVELOPMENT.canvas.md run unit-tests web` runs the frontend unit tests.

| Change | Node and block | What to expect |
| --- | --- | --- |
| Parser, worker or CLI | `unit-tests run` | Cargo runs workspace tests, including integration tests. |
| Browser logic | `unit-tests web` | Node runs the frontend tests. |
| Shared document model | `unit-tests wasm` | Setup installs the WebAssembly target and matching bindings. |
| Browser interactions | `e2e-tests run` | Playwright drives a local web interface. |
| Online editor | `e2e-tests wasm-editor` | Playwright tests the browser-only build. |
| Terminal interactions | `tui-end-to-end-tests tui-e2e-run` | Tests drive a pseudo-terminal. Table tests need DuckDB. |
| Linux integration | `linux-tests run` | Lima runs Secret Service and systemd tests in a Debian VM. |
| Package inventory | `linting license-canvas` | Meshfox checks the linked manifests against the dependency tables. |
| Optimized binary | `release-build release-build` | The output is `target/release/meshfox`. |

**Full check** also runs editor integrations, formatting, type checks and a release build. It can download toolchains and browser binaries, create a Lima VM and install guest packages. Review the individual sections before using the button.

```button name="full-check" deps="full-check/full-check"
✅ Full check
```

## Work on the browser interface
<!-- meshfox:node id="web-development" -->

For live updates, start the local backend in one terminal and Vite in another. Start both from the repository root. Use an example that is not already open in a worker on another port.

```sh norun
target/debug/meshfox view examples/hello.canvas.md --port 4590 --no-open
```

```sh norun
cd web
npm run dev
```

Open [the development server](http://localhost:5173/). Vite proxies API calls to port 4590. To serve a rebuilt frontend directly from disk, set `MESHFOX_WEB_DIR=web/dist` when starting Meshfox.

## Unit tests
<!-- meshfox:node id="unit-tests" -->

Start with the Rust workspace. For a narrower check, run `cargo test -p meshfox-core --test docs_parse` to validate the documentation structure.

```sh name="run" default
export CARGO_TERM_COLOR=always
cargo test --workspace -- --color=always
```

The web unit tests exercise logic such as routing edges, parsing block arguments and filtering table rows. Install dependencies in `web/` first.

```sh name="web"
export FORCE_COLOR=1
cd web && npm run test:unit
```

The browser-only editor uses `meshfox-model` through `meshfox-wasm`. The preparation block reads the required `wasm-bindgen` version from `Cargo.lock` and installs the matching CLI when necessary. The `wasm` block depends on this preparation step.

```sh name="wasm-prep"
set -e
rustup target add wasm32-unknown-unknown
want=$(grep -A1 '^name = "wasm-bindgen"$' Cargo.lock | sed -n 's/^version = "\(.*\)"/\1/p')
if [ "$(wasm-bindgen --version 2>/dev/null | awk '{print $2}')" != "$want" ]; then
  cargo install wasm-bindgen-cli --version "$want" --locked
fi
```

```sh name="wasm" deps="wasm-prep"
set -e
export CARGO_TERM_COLOR=always
cargo check -p meshfox-model --target wasm32-unknown-unknown
scripts/test-wasm.sh
```

## End-to-end tests
<!-- meshfox:node id="e2e-tests" -->

[Playwright](https://playwright.dev) opens the UI against local Meshfox workers. The fixtures in `web/e2e/fixtures/` keep test data separate from the examples used in documentation.

Run `e2e-tests run` for the main browser suite. It depends on `e2e-prep`, which installs the npm dependencies and Playwright’s Chromium and Firefox binaries. The npm pretest hook builds the frontend and debug CLI before Playwright starts its workers. Leave port 4590 available.

To debug a failure interactively, run `npm run test:e2e:ui` in `web/`. Set `MESHFOX_E2E_CARGO_RUN=1` to force the launcher to use Cargo.

```sh name="e2e-prep"
cd web
npm install
npx playwright install chromium firefox
```

```sh name="run" deps="e2e-prep" default
export FORCE_COLOR=1
cd web
npm run test:e2e
```

The terminal panel test renders SIXEL and iTerm2 images in Chromium and checks the pixels. It replaces the terminal end of the WebSocket with a test fixture.

```sh name="tty-images" deps="e2e-prep"
export FORCE_COLOR=1
cd web
npm run test:tty-images
```

For targeted browser checks, run the following commands in `web/`.

| Command | Coverage |
| --- | --- |
| `npm run test:table` | Sort, filter, search and scroll a generated 400,000-row CSV. Requires DuckDB. |
| `npm run test:arguments` | Block arguments. |
| `npm run test:e2e:gateway` | HTTP gateways with and without a token, live updates, links, files and sign-in. |
| `npm run test:starlark-render` | Computed views, source visibility, script errors and updates after a tag change. |

The following block runs the focused Starlark suite from the repository root.

```sh name="starlark-render"
export FORCE_COLOR=1
cd web
npm run test:starlark-render
```

The online editor suite builds the WebAssembly application and tests it in Chromium, Firefox and WebKit. Its preview server runs independently of the native Meshfox worker.

```sh name="wasm-editor" deps="unit-tests/wasm-prep,e2e-prep"
export FORCE_COLOR=1
cd web
npx playwright install webkit
npm run test:wasm-editor
```

## Editor tests
<!-- meshfox:node id="editor-tests" -->

These blocks call test targets in the [Neovim plugin](./editors/neovim/README.canvas.md) and the [VS Code extension](./editors/vscode/README.canvas.md). Check each integration’s prerequisites first. Each child canvas runs from its own directory.

```meshfox name="neovim-tests"
canvas: editors/neovim/README.canvas.md
run: testing test
```

```meshfox name="vscode-e2e"
canvas: editors/vscode/README.canvas.md
run: e2e-tests e2e-run
```

## TUI end-to-end tests
<!-- meshfox:node id="tui-end-to-end-tests" -->

These tests start Meshfox in a pseudo-terminal, send keystrokes or mouse events and inspect the resulting screen. They cover navigation, block execution, selection and table interaction. The table tests skip when DuckDB is unavailable.

The normal workspace test run skips this suite. The block below selects the ignored tests explicitly. Full check includes this block. The harness limits concurrent terminal sessions to six.

```sh name="tui-e2e-run"
export CARGO_TERM_COLOR=always
cargo test --test tui_e2e -- --ignored --color=always
```

`starlark_render.rs` covers computed tables, initially collapsed source, keyboard and mouse source toggles, script diagnostics, and automatic refresh after another CLI client changes tags or deletes a node through the worker. It also checks that viewing never writes output to the canvas. Run this focused PTY scenario with:

```sh name="starlark-render"
export CARGO_TERM_COLOR=always
cargo test -p meshfox-cli --test tui_e2e starlark_render -- --ignored --test-threads=1
```

## Linux tests
<!-- meshfox:node id="linux-tests" -->

Linux-only code (the Secret Service backend behind `secret_store = "keychain"`, systemd socket activation of `meshfox serve`) is never compiled on a macOS host, so it is built and tested in a [Lima](https://lima-vm.io) VM named `mfx` (Debian 13, 4 CPUs, 8 GiB — a 4 GiB VM gets the linker OOM-killed).

`lima-create` ensures the VM exists. The `lima` service uses a one-shot start, waits for guest shell readiness, and checks whether the VM was already running before claiming ownership. `lima-prep` leases it and installs the toolchain, `gnome-keyring` (the real Secret Service the tests talk to) and `secret-tool`. `secrets` and `systemd` keep their `lima-prep!` dependency so provisioning is checked each run.

The lease lasts through the complete root run and its cleanup: the combined `run` keeps the VM up between both test suites. If meshfox started the VM, the last lease stops it on success, failure or cancellation. A VM already running before acquisition is borrowed and left running. Explicit Stop on an active service stops even a borrowed VM. Creation is persistent: stopping the VM does not delete it or its build cache. `reuse` is a probe, not an atomic reservation against another external starter; unexpected statuses and command failures abort instead of claiming ownership.

The repo is mounted into the VM read-only at the same path, so every test builds into `$HOME/target` inside the VM (with debug info off, for the linker's sake) and `Cargo.lock` has to be up to date on the host first.

```sh name="lima-create" always
instances=$(limactl list --format '{{.Name}}')
if ! printf '%s\n' "$instances" | grep -qx mfx; then
  limactl create --name=mfx --cpus=4 --memory=8 --disk=20 --tty=false template:debian-13
fi
```

```yaml name="lima" interpreter="@service" deps="lima-create" autostop
oneshot: true
reuse: |
  status=$(limactl list mfx --format '{{.Status}}') || exit 2
  case "$status" in
    Running|Starting) exit 0 ;;
    Stopped) exit 1 ;;
    *) printf 'Unexpected Lima status: %s\n' "$status" >&2; exit 2 ;;
  esac
start: limactl start mfx --tty=false
ready: limactl shell mfx -- true
check: limactl shell mfx -- true
check_interval: 30s
stop: limactl stop mfx --tty=false
start_timeout: 10m
stop_timeout: 2m
```

```sh name="lima-prep" lease="lima"
limactl shell mfx -- bash -lc '
  set -e
  command -v gnome-keyring-daemon >/dev/null && command -v secret-tool >/dev/null && command -v cc >/dev/null || {
    sudo apt-get update -qq
    sudo DEBIAN_FRONTEND=noninteractive apt-get install -y -qq \
      build-essential pkg-config curl git gnome-keyring libsecret-tools dbus-user-session python3
  }
  [ -x "$HOME/.cargo/bin/cargo" ] || { curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal; }
  # The 20 GiB guest disk fills up with stale artifacts across runs; drop the
  # build cache once it passes 8 GiB so a build never dies with ENOSPC.
  used=$(du -sk "$HOME/target" 2>/dev/null | cut -f1); used=${used:-0}
  [ "$used" -lt 8388608 ] || rm -rf "$HOME/target"
'
```

`secrets` runs `crates/core/tests/secret_service_it.rs` and `crates/cli/tests/secret_cmd_linux.rs` against `gnome-keyring` in a throwaway session bus (`scripts/secret-service-it.sh`): the backend's round trips, `meshfox secret set/show/rm/list` through the real CLI, a `run` that reads the stored value, and the loud failure when no Secret Service is reachable. It never touches your own keyring.

```sh name="secrets" deps="lima-prep!"
limactl shell mfx -- bash -lc "
  set -e
  cd '$PWD'
  export CARGO_TARGET_DIR=\$HOME/target PATH=\$HOME/.cargo/bin:\$PATH
  export CARGO_PROFILE_DEV_DEBUG=0 CARGO_TERM_COLOR=always FORCE_COLOR=1 CARGO_INCREMENTAL=0
  scripts/secret-service-it.sh
"
```

`systemd` builds `meshfox`, installs `linux/systemd/meshfox.{socket,service}` for the VM user under a real `systemd --user` and checks socket activation end to end (`scripts/systemd-socket-activation-it.sh`): the service starts on the first connection, `stop` takes the workers down but leaves the socket, a clean `SIGTERM` doesn't restart it, and a worker the service spawned reads a secret from the keyring. The units are removed again afterwards.

```sh name="systemd" deps="lima-prep!"
limactl shell mfx -- bash -lc "
  set -e
  cd '$PWD'
  export CARGO_TARGET_DIR=\$HOME/target PATH=\$HOME/.cargo/bin:\$PATH
  export CARGO_PROFILE_DEV_DEBUG=0 CARGO_TERM_COLOR=always FORCE_COLOR=1 CARGO_INCREMENTAL=0
  cargo build -p meshfox-cli
  scripts/systemd-socket-activation-it.sh
"
```

```sh name="run" deps="secrets!,systemd!" default
echo "Linux tests passed"
```

## Linting
<!-- meshfox:node id="linting" -->

`web/`'s TypeScript type-checking (`tsc --noEmit`) — no ESLint yet, see TODO.canvas.md (not tracked in this repo) for why. `name=`d so it's runnable like any other block here, deliberately without `cache`, same reasoning as "Unit tests":

```sh name="typecheck"
cd web && npm run typecheck -- --pretty
```

Rust formatting: `cargo fmt --check` fails (and prints the diff) if any crate is not `rustfmt`-formatted; run `cargo fmt --all` to fix it. Part of `full-check`, so an unformatted change is caught before it is committed:

```sh name="rustfmt"
cargo fmt --all -- --check
```

The [dependency inventory](./LICENSE.canvas.md) checks package names against the manifests linked from its tables. A missing row fails this step. License terms still need separate review.

```sh name="license-canvas"
cargo run -q -p meshfox-cli -- check LICENSE.canvas.md
```

## Release build
<!-- meshfox:node id="release-build" -->

The release block installs the locked web dependencies, builds the UI and compiles the Rust workspace. On macOS it checks that the binary starts and retries after signing if necessary. Meshfox tracks source and build inputs so an installation can reuse an up-to-date executable.

```sh name="release-build" inputs="Cargo.toml,Cargo.lock,.cargo/config.toml,crates/*/Cargo.toml,crates/*/build.rs,crates/*/src/**,web/src/**,web/public/**,web/package*.json,web/index.html,web/vite.config.ts,web/tsconfig*.json,grammars/**" outputs="target/release/meshfox"
set -e
export CARGO_TERM_COLOR=always
(cd web && npm ci && npm run build)
cargo build --workspace --release
if [ "$(uname -s)" = "Darwin" ]; then
  if ! target/release/meshfox --version; then
    echo "release binary does not start — re-signing it ad hoc"
    codesign --force -s - target/release/meshfox
    target/release/meshfox --version
  fi
fi
echo "binary: target/release/meshfox"
```

## Full check
<!-- meshfox:node id="full-check" -->

Run unit tests (macOS host and the Linux VM), the WebAssembly model's checks, typecheck, Rust formatting (`cargo fmt --check`), the license canvas's constraints, and e2e tests (including the in-browser build's and the TUI's pty suite):

```bash name="full-check" deps="unit-tests/run!,unit-tests/web!,unit-tests/wasm!,linux-tests/run!,linting/typecheck!,linting/rustfmt!,linting/license-canvas!,e2e-tests/run!,e2e-tests/wasm-editor!,e2e-tests/tty-images!,editor-tests/neovim-tests!,editor-tests/vscode-e2e!,tui-end-to-end-tests/tui-e2e-run!,release-build/release-build!"
echo "done"
```

## Editor bundle
<!-- meshfox:node id="editor-bundle-upload" -->

**Bundle to upload.** Builds the in-browser editor into `editor-bundle/`, a plain static site (relative URLs) plus `_headers`, which Cloudflare Pages reads itself: the security headers (Content-Security-Policy, …) and the cache rules. Cloudflare compresses (brotli) and serves `.wasm` correctly on its own. Serve it from its own origin (a subdomain): drafts live in that origin's IndexedDB.

```sh name="editor-bundle" deps="unit-tests/wasm-prep"
set -euo pipefail
out=editor-bundle
export PATH="$HOME/.cargo/bin:$PATH"

(cd web && npm run build:wasm)

rm -rf "$out"
mkdir -p "$out"
cp -R web/dist-wasm/. "$out/"
echo "$(find "$out" -type f | wc -l) files, $(du -sh "$out" | cut -f1)"
```

## Install
<!-- meshfox:node id="install" -->

The `install` block copies `target/release/meshfox` to the directory in `INSTALL_PATH` and signs the copy on macOS. The default destination is `/usr/local/bin`. To install in your home directory, run the following command from the repository root. It replaces an existing `meshfox` at that destination.

```sh norun
target/debug/meshfox DEVELOPMENT.canvas.md run --var INSTALL_PATH="$HOME/.local/bin" install
```

Meshfox matches the declared input to the release build’s output. It can reuse the binary when its inputs are unchanged. Explicitly requesting `install` repeats the copy unless you pass `--skip-fresh`.

```sh name="install" inputs="target/release/meshfox" outputs="$INSTALL_PATH/meshfox" env="$INSTALL_PATH"
mkdir -p "$INSTALL_PATH"
cp target/release/meshfox "$INSTALL_PATH/meshfox"
# macOS: the linker's ad-hoc signature is flaky under AMFI (instant `killed`).
[ "$(uname -s)" = Darwin ] && codesign --force -s - "$INSTALL_PATH/meshfox"
echo "installed to $INSTALL_PATH/meshfox"
```

## Static site templates
<!-- meshfox:node id="static-site-templates" type="include" -->

[TEMPLATES.md](./TEMPLATES.md)

### Generating this repo's site
<!-- meshfox:node id="generating-this-repo-s-site" -->

The [deployment script](./scripts/build-site.sh) exports [SITE.canvas.md](./SITE.canvas.md) with the Paper template. The [route map](./routes.toml) assigns public addresses. The repository README is the entry point for GitHub.

To preview the site from the repository root, build the CLI first and put the DuckDB executable on your `PATH`. The first command generates the CSV and Parquet files used by the table examples. Choose an empty output directory.

```sh norun
target/debug/meshfox run --canvas examples/tables.canvas.md events-parquet-source to-parquet
target/debug/meshfox static SITE.canvas.md --template site-template-paper --out site-preview \
  --copy-files --recursive --routes routes.toml --sitemap --sitemap-git-dates --pretty-urls
python3 -m http.server 8000 --bind 127.0.0.1 --directory site-preview
```

Open [the preview](http://127.0.0.1:8000/) and follow **Get started**. Press Ctrl+C to stop the server. To open pages from disk, omit `--pretty-urls` and skip the server command.

The [release workflow](./.github/workflows/release.yml) updates the `site` branch after publishing the release. The deployment script downloads the released Linux binary, builds into `site-dist` and copies [the redirect rules](./_redirects) there. [Wrangler](./wrangler.toml) serves that directory. The Python preview server does not apply the redirect rules.

Run the site check below before publishing. It builds a temporary copy of the working tree with DuckDB and checks local links, anchors, files, canonical URLs and the sitemap. It also checks that the targets of the route map and redirect rules appear in the sitemap. To test a release binary, set `MESHFOX_SITE_BIN` to its absolute path.

```sh name="site-check" norun
cargo test -p meshfox-cli --test site_check -- --ignored --nocapture
```

## Build a Docker image
<!-- meshfox:node id="docker-build" -->

The [Dockerfile](./docker/Dockerfile) packages a release binary. Set `version` to a published version without a leading `v`. The example builds the slim image and runs the same [smoke test](./docker/smoke.sh) used before publication.

```sh norun
version=0.27.0
docker build -f docker/Dockerfile --build-arg MESHFOX_VERSION="$version" --target slim -t meshfox:slim docker/
docker/smoke.sh meshfox:slim slim "$version"
```

To test the full image, replace `slim` with `full` in both commands. The smoke test starts a container and checks gateway authentication, file ownership, coordinator access and table support. The [image workflow](./.github/workflows/docker.yml) builds both variants for Linux on AMD64 and ARM64.

## Package the CLI
<!-- meshfox:node id="package-cli" -->

A package that owns `<prefix>/bin/meshfox` can install a marker at `<prefix>/share/meshfox/install-method`. For example, a Debian package can ship the text `deb` in that file.

The supported hints are `homebrew`, `deb`, `pacman` and `docker`. Meshfox resolves symlinks before checking the prefix. With a marker present, `meshfox check-updates` reports the managed installation and leaves the executable unchanged, even with `--yes`. An empty, unknown or unreadable marker also disables self-updates.

Install and remove the marker with the package. Leave it out of standalone release archives.

## Cleanup
<!-- meshfox:node id="cleanup" -->
<!-- meshfox:var name="KEEP_DAYS" prompt="Keep artifacts accessed within this many days" type="int" default="3" -->

**This block deletes files.** It removes old files in Cargo’s `deps` and `incremental` directories under `target/`, then removes empty directories. `KEEP_DAYS` defaults to 3. The cutoff uses the last access time. Stop builds first. The block refuses to proceed if it detects Cargo or rustc.

For a preview with the default cutoff, run this command from the repository root.

```sh norun
find target -type f -atime +3 \( -path '*/deps/*' -o -path '*/incremental/*' \) -print
```

```sh name="cleanup" default env="KEEP_DAYS"
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"

days="${KEEP_DAYS:-3}"

# A running build would lose files it is about to link.
if pgrep -x cargo >/dev/null || pgrep -x rustc >/dev/null; then
  echo "cargo/rustc is running — finish or stop it first" >&2
  exit 1
fi
[ -d target ] || { echo "no target/ — nothing to clean"; exit 0; }

stale() {
  find target -type f -atime +"$days" \( -path '*/deps/*' -o -path '*/incremental/*' \) "$@"
}

before=$(du -sk target | cut -f1)
count=$(stale -print | wc -l | tr -d ' ')

stale -delete
find target -type d -empty -delete 2>/dev/null || true

after=$(du -sk target | cut -f1)
echo "removed $count files not accessed for $days days: target/ $((before / 1048576)) GB -> $((after / 1048576)) GB"
df -h . | tail -1
```

A shorter retention period can make the next build slower. For example, setting `KEEP_DAYS=1` removes more files than the default. The block leaves `.meshfox/` and npm installation directories alone.
