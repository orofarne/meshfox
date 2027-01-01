<!-- meshfox:canvas -->
# Run your first Meshfox canvas
<!-- meshfox:node id="root" -->

This tutorial is itself a **canvas**, a Markdown file that Meshfox can display and run. You’ll ask Meshfox to run one command and see why it runs two.

The example uses Bash to print two messages. It simulates a build and a test without compiling anything. You can read the saved output below or run the steps on your computer.

## Get the file
<!-- meshfox:node id="get-the-file" -->

Open [get-started.canvas.md on GitHub](https://github.com/orofarne/meshfox/blob/main/docs/get-started.canvas.md) and choose **Download raw file**. Save it in an empty folder. This tutorial needs no other project files.

If you already have a copy of the repository, use the file in `docs/`. Open a terminal in the folder containing `get-started.canvas.md`.

To explore without installing anything, open the file in the [online editor](https://meshfox-editor.orofarne.net/). You can inspect the code and edit the document there. To run the commands, choose a setup below.

## Install Meshfox
<!-- meshfox:node id="install-meshfox" -->

| Setup | Where the commands run |
| --- | --- |
| [macOS or Linux](#node-install-local) with Homebrew or the install script | On your computer |
| [Docker](#node-docker-image) | In a container with access to the folder you mount |
| [Windows with WSL2](#node-windows-wsl2) | In a Linux distribution that can access your Windows folder |

Docker and WSL2 start the web interface for you. Follow the linked steps, then continue at **Build then test**.

### macOS and Linux
<!-- meshfox:node id="install-local" -->

Homebrew installs the command-line interface (CLI), web interface and terminal interface together.

```sh norun
brew install orofarne/tap/meshfox
```

For updates, use `brew update` followed by `brew upgrade orofarne/tap/meshfox`.

Without Homebrew, download and review the [installation script](https://github.com/orofarne/meshfox/blob/main/scripts/install.sh). Run it from the directory where you saved it. The default destination is `~/.local/bin`.

```sh norun
sh install.sh
```

If your shell cannot find `meshfox` after running the script, add the installation directory to the current shell’s search path.

```sh norun
export PATH="$HOME/.local/bin:$PATH"
```

Return to the folder containing `get-started.canvas.md`. Check that Meshfox and Bash are available.

```sh norun
meshfox --version
bash --version
```

### Docker
<!-- meshfox:node id="docker-image" -->

Use this setup if you have Docker and a shell on macOS or Linux. Meshfox runs inside the container. The browser runs on your computer.

#### Start the container
<!-- meshfox:node id="docker-start" -->

Open a terminal in the directory containing `get-started.canvas.md`. Mount only the files you want the container to access. The mount is writable, so saving an edit changes the file on your computer.

```sh norun
docker run --rm --name meshfox --user "$(id -u):$(id -g)" \
  -p 127.0.0.1:4590:4590 -v "$PWD:/work" ghcr.io/orofarne/meshfox:slim
```

1. Keep the terminal open. Copy the access token printed at startup.
2. Open [the local index](http://127.0.0.1:4590/) and enter the token.
3. Select `get-started.canvas.md` and return to [Build then test](#node-build-then-test).

The image starts `meshfox serve` on port 4590 inside the container. Publishing the port on `127.0.0.1` limits access to the local host. Anyone with access to the gateway and token can run commands as the container user. Keep the token private.

If the port is busy, change the mapping to `127.0.0.1:4600:4590` and open [port 4600](http://127.0.0.1:4600/). The last number is the container port.

#### Run from a second terminal
<!-- meshfox:node id="docker-terminal" -->

The image configures `MESHFOX_SERVER_SOCKET` so commands inside the container share the running coordinator. Use paths under `/work`. In `docker exec meshfox meshfox`, the first `meshfox` names the container and the second is the command.

```sh norun
docker exec meshfox meshfox /work/get-started.canvas.md run --fresh build-then-test test
docker exec -it meshfox meshfox tui /work/get-started.canvas.md
```

The first command prints `building...` and `testing...`. The second opens the terminal interface. Press Ctrl+C in the original terminal to stop the container. With `--rm`, Docker removes the stopped container. Files in the mounted directory remain.

#### Choose an image and keep settings
<!-- meshfox:node id="docker-images" -->

Both images support `linux/amd64` and `linux/arm64`. The tutorial uses only Bash.

| Tag | Included tools |
| --- | --- |
| `slim` or `latest` | Meshfox, Bash, Git, curl, DuckDB for tables, and tini |
| `full` | Everything in slim plus Python 3, venv, pip, Node.js, npm and Chromium for PDF export |

The full image disables Chromium’s own sandbox. Use trusted documents when exporting PDFs. To pin a release, use its version tag, such as `X.Y.Z` or `X.Y.Z-full`, replacing the letters with the release numbers.

The image runs as user ID 1000 by default. The example passes your user and group IDs to keep file ownership consistent. To keep home-directory settings across runs, add a writable mount for `/tmp/meshfox-home` before the image name. Per-document state under `/work/.meshfox` stays with the mounted files.

For a stable sign-in, supply `MESHFOX_TOKEN` from the host environment with `-e MESHFOX_TOKEN`. To update, pull the selected image and recreate the container.

```sh norun
docker pull ghcr.io/orofarne/meshfox:slim
```

### Windows with WSL2
<!-- meshfox:node id="windows-wsl2" -->

Meshfox runs as a Linux program inside Windows Subsystem for Linux 2 (WSL2). The Windows browser and Linux process use the same document. The helper starts the server and keeps it running in the foreground.

#### Prepare Windows
<!-- meshfox:node id="wsl-prepare" -->

In PowerShell, run `wsl.exe --list --verbose` to check the distribution and WSL version. If WSL is missing, follow [Microsoft’s WSL installation instructions](https://learn.microsoft.com/windows/wsl/install). Restart Windows if prompted.

The helper defaults to `Ubuntu-24.04`. The Linux binary needs glibc 2.39 or newer. Ubuntu 24.04 and Debian 13 meet that requirement. If you select an existing distribution, check that its WSL version is 2.

#### Start from PowerShell
<!-- meshfox:node id="wsl-start" -->

Open PowerShell in the directory containing `get-started.canvas.md`. Download the [PowerShell helper](https://github.com/orofarne/meshfox/blob/main/scripts/meshfox-wsl.ps1) and review it before running it. If you have a checkout, skip the download and replace `.\meshfox-wsl.ps1` with `..\scripts\meshfox-wsl.ps1` when running from `docs`.

```powershell norun
Invoke-WebRequest -Uri "https://raw.githubusercontent.com/orofarne/meshfox/main/scripts/meshfox-wsl.ps1" -OutFile ".\meshfox-wsl.ps1"
```

```powershell norun
.\meshfox-wsl.ps1 -CanvasDir $PWD.Path
```

If PowerShell blocks the script, check your organization’s script execution policy before continuing.

1. If the distribution is missing, the helper starts its installation and exits. Complete the Linux account setup, then repeat the last command.
2. The helper installs Meshfox in `~/.local/bin` and sets up the DuckDB CLI for table previews. It checks for updates on subsequent runs.
3. Sign in at [the local index](http://localhost:4590/) with the token printed in PowerShell. The helper reuses the token in `%LOCALAPPDATA%\meshfox\token`.
4. Select `get-started.canvas.md` and continue at [Build then test](#node-build-then-test). Keep PowerShell open. Press Ctrl+C there to stop the server.

#### Change the folder or port
<!-- meshfox:node id="wsl-options" -->

For example, serve `D:\notes` on port 4600 without opening a browser automatically.

```powershell norun
.\meshfox-wsl.ps1 -CanvasDir "D:\notes" -Port 4600 -NoBrowser
```

| Option | Default or effect |
| --- | --- |
| `-CanvasDir` | Defaults to `%USERPROFILE%\meshfox`. The helper creates the directory if missing. |
| `-Distro` | Linux distribution name as shown by `wsl.exe --list --verbose`. |
| `-Port` | Defaults to 4590. |
| `-NoBrowser` | Open the printed URL yourself. |
| `-SkipUpdate` | Skip update checks for installed tools. Missing tools still install. |
| `-DuckDbVersion` | Pin the DuckDB CLI version. The default is the latest stable release. |

#### Use a WSL terminal
<!-- meshfox:node id="wsl-terminal" -->

In a second PowerShell window, open the same distribution with `wsl.exe -d Ubuntu-24.04`. In its Linux shell, connect to the helper’s coordinator. Replace the example path with your Windows folder as seen from Linux.

```sh norun
export MESHFOX_SERVER_SOCKET="$HOME/.meshfox/serve.sock"
cd /mnt/d/notes
"$HOME/.local/bin/meshfox" get-started.canvas.md run --fresh build-then-test test
```

The socket stays on the Linux filesystem. Large Windows directories can be slow to scan, and Windows edits may not trigger Linux file watchers. Use `.meshfoxignore` to exclude generated directories. For a large project, consider keeping it inside Linux and opening it from Windows via `\\wsl$\Ubuntu-24.04\home`.

If DuckDB setup fails, the Bash tutorial still works. Check that `curl`, `gzip` and `tar` are installed in the distribution. The optional `keychain` secret store also requires a running Linux Secret Service.

## Build then test
<!-- meshfox:node id="build-then-test" -->

A **node** is a section of the canvas. This node contains two **blocks** of runnable code. Each block has a name. The second block declares a dependency with `deps="build"`, so Meshfox checks the build step before it runs the test.

```bash name="build" cache
echo "building..."
```
<!-- meshfox:output name="build" hash="4134d4c6" -->
```text
exit code: 0 · 22ms

building...
```
<!-- /meshfox:output -->

```bash name="test" cache deps="build"
echo "testing..."
```
<!-- meshfox:output name="test" hash="e8f75462" -->
```text
exit code: 0 · 14ms

testing...
```
<!-- /meshfox:output -->

The `cache` flag lets Meshfox save output below each block in the Markdown file.

## Run the test locally
<!-- meshfox:node id="run-the-test-locally" -->

Review both commands first. They run wherever Meshfox is running, even when the document is read-only.

**Terminal only?** For a local installation, skip to [Run both steps in the terminal](#node-repeat-both-steps-in-the-terminal).

**Web interface.** If you started Docker or the WSL2 helper, select `get-started.canvas.md` in the browser index. For a local installation, open the file from its directory.

```sh norun
meshfox view get-started.canvas.md
```

Find **Build then test** and choose **⛓ run chain: test**. A chain runs a block with its dependencies. On the first run in a new session, the build prints `building...` before the test prints `testing...`. If you run the test again, Meshfox can skip the unchanged build step.

## Run both steps in the terminal
<!-- meshfox:node id="repeat-both-steps-in-the-terminal" -->

Run this command from the folder containing the tutorial. If `meshfox view` is still running, use a second terminal. For [Docker](#node-docker-terminal) or [WSL2](#node-wsl-terminal), follow the terminal instructions for that setup.

```sh norun
meshfox get-started.canvas.md run --fresh build-then-test test
```

`build-then-test` is the node ID. The final `test` selects the block. Use `--fresh` to run the whole chain again, even if the build is up to date.

Look for these messages in order:

```text
building...
testing...
```

## Save a result in Markdown
<!-- meshfox:node id="save-a-result-in-markdown" -->

In **Build then test**, change the command inside the `test` block from `echo "testing..."` to `echo "testing version 2"`. Leave the saved output alone.

- **Web interface.** Select **Edit** before making the change. Choose **Apply** and run the test chain again with editing enabled.
- **Local CLI.** Save the change in a text editor, then run the command below. Without `--fresh`, Meshfox can skip the unchanged build.

```sh norun
meshfox get-started.canvas.md run build-then-test test
```

Open the Markdown file in a text editor. Find the output below the test block. You should see `testing version 2` there. Someone reading the file can now see the result without running Bash.

The saved text records a previous run. To check the current state of a project, run its commands again.

## Try a dependency across nodes
<!-- meshfox:node id="try-a-dependency-across-nodes" -->

Open [Hello Project on GitHub](https://github.com/orofarne/meshfox/blob/main/examples/hello.canvas.md). Find **Deploy** and inspect `deps="build-then-test/test"`. The part before the slash identifies another node. The part after it names the block in that node. Which steps would run before deployment in a fresh session?

To check your answer, run this command from the root of a Meshfox checkout. The example prints three messages. It does not deploy anything.

```sh norun
meshfox examples/hello.canvas.md run --fresh examples deploy-example deploy
```

Look for `building...`, `testing...` and `deploying...`, in that order.
