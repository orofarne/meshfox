<!-- meshfox:canvas -->
# macOS menu-bar app
<!-- meshfox:node id="root" -->

**Experimental.** Meshfox.app lives in the macOS menu bar. It opens canvases from Finder and manages running sessions. The canvas itself opens in a browser. You can use the CLI and web interface without installing the app.

## Install the app
<!-- meshfox:node id="install-the-app" -->

The standalone CLI archive does not include the graphical installer. Follow [Build and package](../../macos/app.canvas.md) to create `Meshfox.pkg` and the ZIP containing the uninstaller.

Building the package leaves installation to you. The installer places the app in `/Applications` and registers a login agent for all users. Each account has its own coordinator.

## Connect the CLI
<!-- meshfox:node id="connect-the-cli" -->

On first launch, accept the offer to set `server_socket` in `~/.meshfox/config.toml`, or choose **Connect CLI to Daemon…** from the menu later. An existing setting is preserved.

Use **Open With** in Finder to open a `.canvas.md` file in Meshfox. Check the menu for the running session. Use `meshfox cores list` to inspect sessions from the connected CLI.

## Diagnose a missing command
<!-- meshfox:node id="diagnose-a-missing-command" -->

A process started by the menu-bar app inherits the macOS launch environment. It may lack paths added in your shell profile. If a block can find a tool in a terminal but fails through the app, check the `[process_env]` settings in the [app guide](../../macos/app.canvas.md). Restart the affected session after changing its environment.

## Remove the app
<!-- meshfox:node id="remove-the-app" -->

Use `Uninstall.command` from the installer ZIP to remove the app and its login agents. If you keep using the CLI, review the `server_socket` setting so it points to an available coordinator or remove the setting.
