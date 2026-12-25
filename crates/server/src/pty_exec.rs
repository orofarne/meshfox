//! Async bridge to a real pseudo-terminal (`portable-pty`) — used only by
//! `run_block_tty` (see lib.rs) for a `tty` block's own step. Unlike
//! `stream_exec` (piped stdout/stderr, no stdin, no real terminal), this
//! gives the child a genuine pty: raw-mode input, cursor control, and
//! terminal-size queries all work the way they would in a real terminal —
//! see SPEC.md's "Interactive (`tty`) blocks".
//!
//! `portable-pty`'s API is entirely synchronous/blocking; every piece of it
//! (spawn, read, write, resize, wait) runs on a plain OS thread here,
//! bridged to async callers via channels — the same shape `stream_exec`
//! already uses for `std::process`'s blocking `Command`/pipes, just with
//! raw byte chunks instead of lines (a `tty` block's output can contain
//! control sequences that must reach the client byte-for-byte, never
//! split/buffered at `\n`).

use portable_pty::{native_pty_system, CommandBuilder, PtySize};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use tokio::sync::{mpsc, oneshot};

pub struct PtyProcess {
    /// Raw output bytes from the pty, as they're produced.
    pub output_rx: mpsc::UnboundedReceiver<Vec<u8>>,
    input_tx: mpsc::UnboundedSender<Vec<u8>>,
    resize_tx: mpsc::UnboundedSender<(u16, u16)>,
    pid: i32,
    /// Resolves once the child has actually exited. `take()`n by `wait`,
    /// so it's only meaningful to await once.
    exit_rx: Option<oneshot::Receiver<i32>>,
    /// An `interpreter=` spawn's own temp file (see `spawn`) — removed by
    /// the exit-watching thread once the child is confirmed gone, not by
    /// this struct itself; kept here only so tests can observe that it
    /// actually happened.
    #[cfg_attr(not(test), allow(dead_code))]
    cleanup: Option<PathBuf>,
}

impl PtyProcess {
    /// This session's own pid — the whole-process-group leader `kill`
    /// signals. Exposed so a caller that claimed this address's lock with
    /// a placeholder pid *before* spawning (see `crates/server/src/lib.rs`'s
    /// own up-front, queued-time locking) can correct it to the real one
    /// right after this session actually starts.
    pub fn pid(&self) -> i32 {
        self.pid
    }

    /// Forwards `bytes` to the pty's stdin — what the client types. Real
    /// callers now go through `input_sender` instead (see its own doc
    /// comment on why — this crate's own `tty_registry` needs to keep
    /// writing after moving the whole `PtyProcess` elsewhere); kept as the
    /// simpler direct API for a caller (this module's own tests) that
    /// never needs to do that.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn write(&self, bytes: Vec<u8>) {
        let _ = self.input_tx.send(bytes);
    }

    /// A cloned handle to this session's own input channel — for a caller
    /// that needs to keep writing to this pty from elsewhere after this
    /// `PtyProcess` value itself has been moved (e.g. into the task that
    /// exclusively drains `output_rx`); functionally identical to calling
    /// `write` on the original value.
    pub fn input_sender(&self) -> mpsc::UnboundedSender<Vec<u8>> {
        self.input_tx.clone()
    }

    /// Same reasoning as `input_sender`, for `resize`.
    pub fn resize_sender(&self) -> mpsc::UnboundedSender<(u16, u16)> {
        self.resize_tx.clone()
    }

    /// Tells the pty (and whatever's reading `$COLUMNS`/`$LINES` or
    /// polling `TIOCGWINSZ` inside it) its terminal has this many
    /// columns/rows — the browser's `xterm.js` + fit-addon size, kept in
    /// sync so a full-screen program (`vim`, `htop`, ...) draws correctly.
    /// Same "real callers use `resize_sender` now" note as `write`.
    #[allow(dead_code)]
    pub fn resize(&self, cols: u16, rows: u16) {
        let _ = self.resize_tx.send((cols, rows));
    }

    /// Kills the *whole pty session* (every process in it, not just the
    /// immediate child) — same reasoning, and the same mechanism, as
    /// `stream_exec::SpawnedProcess::kill`: giving a child a controlling
    /// terminal via a pty requires it to become a new session/process-group
    /// leader, so `-pid` reaches everything it spawned too (e.g. a
    /// foreground job an interactive shell started).
    pub fn kill(&self) -> io::Result<()> {
        // SAFETY: `libc::kill` with a negative pid signals every process in
        // that process group; `pid` is this session's own leader pid.
        let ret = unsafe { libc::kill(-(self.pid as libc::pid_t), libc::SIGKILL) };
        if ret != 0 && io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH) {
            // ESRCH just means it already exited on its own — not a real
            // failure, same as `stream_exec::SpawnedProcess::kill`.
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    /// Sends `signal` to the whole pty session (see `kill` for why the whole
    /// group). `ESRCH` -- already gone -- is not an error.
    fn signal_group(&self, signal: libc::c_int) -> io::Result<()> {
        // SAFETY: as in `kill`: `pid` is this session's own group leader.
        let ret = unsafe { libc::kill(-(self.pid as libc::pid_t), signal) };
        if ret != 0 && io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH) {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    /// `SIGHUP` to the session: what the kernel sends when a terminal goes
    /// away, so a shell exits and a program with a cleanup handler runs it.
    pub fn hangup(&self) -> io::Result<()> {
        self.signal_group(libc::SIGHUP)
    }

    /// `SIGTERM` to the session: the ordinary "please stop".
    pub fn terminate(&self) -> io::Result<()> {
        self.signal_group(libc::SIGTERM)
    }

    /// Whether any process of the session is still alive.
    pub fn group_alive(&self) -> bool {
        // SAFETY: signal 0 only checks that the group exists.
        unsafe { libc::kill(-(self.pid as libc::pid_t), 0) == 0 }
    }

    /// Waits for the child to exit, returning its exit code (`-1` if it
    /// couldn't be determined, e.g. killed by a signal). Only meaningful to
    /// call once — later calls return `-1` immediately.
    pub async fn wait(&mut self) -> i32 {
        match self.exit_rx.take() {
            Some(rx) => rx.await.unwrap_or(-1),
            None => -1,
        }
    }
}

/// Spawns `code` inside a fresh pty of size `cols`x`rows` — under `bash -c`
/// by default, or under an explicit `interpreter=` command (see
/// `meshfox_core::exec::resolve_command`) when the `tty` block carries one.
/// `envs` is added on top of the inherited environment, same convention
/// `stream_exec::spawn_bash` uses — including `meshfox_core::config`'s own
/// `[process_env]` table (resolved from `cwd`), merged in *below* `envs`/
/// `resolved.extra_envs` exactly the way `spawn_bash`'s own doc comment
/// describes; this used to be the one spawn path here that didn't apply it
/// at all (confirmed live: a `tty` block invoking a Homebrew-installed
/// binary — `tio`, specifically — came back `command not found` under the
/// macOS daemon despite a `[process_env]` `PATH` override that already
/// worked for every non-`tty` block). `cwd`, when given, is the directory
/// the child starts in — a node's own canvas file's directory (see
/// `meshfox_core::canvas::Node::cwd`); `None` inherits the server's own
/// cwd unchanged, same fallback `env_overrides` itself uses when resolving
/// `[process_env]`. `origin`'s canvas path, when given, is the canvas file
/// this step's fence actually lives in — only consulted for an `@name`
/// builtin `interpreter` (see `meshfox_core::resolve_command`'s own doc
/// comment); an `origin` that carries `tangle` makes `code` a stable hidden
/// file in `cwd` instead of a temp file.
/// `(cols, rows)` is the pty's initial size, one tuple so this stays under
/// clippy's argument limit.
pub fn spawn<I, K, V>(
    code: &str,
    interpreter: Option<&str>,
    lang: Option<&str>,
    envs: I,
    cwd: Option<&Path>,
    origin: Option<meshfox_core::tangle::BlockOrigin<'_>>,
    (cols, rows): (u16, u16),
) -> io::Result<PtyProcess>
where
    I: IntoIterator<Item = (K, V)>,
    K: AsRef<str>,
    V: AsRef<str>,
{
    meshfox_core::capabilities::require_exec()?;
    let envs: Vec<(String, String)> = envs
        .into_iter()
        .map(|(k, v)| (k.as_ref().to_string(), v.as_ref().to_string()))
        .collect();
    let env_names: Vec<String> = envs
        .iter()
        .filter(|(_, v)| !meshfox_core::nullable::is_null(v))
        .filter(|(k, _)| !meshfox_core::process_env::is_run_context(std::ffi::OsStr::new(k)))
        .map(|(k, _)| k.clone())
        .collect();
    let resolved = meshfox_core::resolve_command(code, interpreter, lang, cwd, origin, &env_names)?;

    let pty_system = native_pty_system();
    let pair = pty_system
        .openpty(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(to_io_error)?;

    let mut cmd = CommandBuilder::new(&resolved.program);
    for arg in &resolved.args {
        cmd.arg(arg);
    }
    let context = meshfox_core::process_env::prepare(cwd, envs, &resolved.extra_envs);
    for name in context.remove {
        cmd.env_remove(name);
    }
    let configured: Vec<_> = context.values.iter().map(|(k, _)| k.clone()).collect();
    for (name, value) in context.values {
        cmd.env(name, value);
    }
    // The pty is rendered by xterm.js, which handles 256-color/truecolor, but
    // a server started from a GUI app (launchd) inherits neither `TERM` nor
    // `COLORTERM` — TUIs such as Claude Code then fall back to monochrome.
    for (name, value) in terminal_defaults(&configured, |n| std::env::var_os(n)) {
        cmd.env(name, value);
    }
    if let Some(cwd) = cwd {
        cmd.cwd(cwd);
    }

    let mut child = match pair.slave.spawn_command(cmd).map_err(to_io_error) {
        Ok(child) => child,
        Err(e) => {
            if let Some(path) = &resolved.cleanup {
                let _ = std::fs::remove_file(path);
            }
            return Err(e);
        }
    };
    // Only needed to spawn the child (which inherits it as its controlling
    // terminal) — dropping our own copy is what lets the master's reader
    // see EOF once the child (the only other holder) actually exits.
    drop(pair.slave);

    let pid = child
        .process_id()
        .ok_or_else(|| io::Error::other("pty child has no pid"))? as i32;

    let mut reader = pair.master.try_clone_reader().map_err(to_io_error)?;
    let mut writer = pair.master.take_writer().map_err(to_io_error)?;
    let master = pair.master;

    let (output_tx, output_rx) = mpsc::unbounded_channel::<Vec<u8>>();
    std::thread::spawn(move || {
        let mut buf = [0u8; 4096];
        loop {
            match reader.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if output_tx.send(buf[..n].to_vec()).is_err() {
                        break; // receiver gone — nobody left to read this
                    }
                }
            }
        }
    });

    let (input_tx, mut input_rx) = mpsc::unbounded_channel::<Vec<u8>>();
    std::thread::spawn(move || {
        while let Some(bytes) = input_rx.blocking_recv() {
            if writer.write_all(&bytes).is_err() || writer.flush().is_err() {
                break;
            }
        }
    });

    let (resize_tx, mut resize_rx) = mpsc::unbounded_channel::<(u16, u16)>();
    std::thread::spawn(move || {
        while let Some((cols, rows)) = resize_rx.blocking_recv() {
            let _ = master.resize(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            });
        }
    });

    let (exit_tx, exit_rx) = oneshot::channel();
    let cleanup = resolved.cleanup.clone();
    std::thread::spawn(move || {
        let code = child
            .wait()
            .map(|status| status.exit_code() as i32)
            .unwrap_or(-1);
        // Removed here, once the child is actually confirmed gone, rather
        // than relying on the caller to `.wait()` on the returned
        // `PtyProcess` — a session's driver (`tty_registry::track`) may
        // be dropped without ever awaiting it.
        if let Some(path) = cleanup {
            let _ = std::fs::remove_file(path);
        }
        let _ = exit_tx.send(code);
    });

    Ok(PtyProcess {
        output_rx,
        input_tx,
        resize_tx,
        pid,
        exit_rx: Some(exit_rx),
        cleanup: resolved.cleanup,
    })
}

/// `TERM`/`COLORTERM` defaults for a pty child, only for the names neither
/// configured explicitly (`[process_env]` / block locals) nor inherited
/// non-empty from the server's own environment.
fn terminal_defaults(
    configured: &[std::ffi::OsString],
    inherited: impl Fn(&str) -> Option<std::ffi::OsString>,
) -> Vec<(&'static str, &'static str)> {
    [("TERM", "xterm-256color"), ("COLORTERM", "truecolor")]
        .into_iter()
        .filter(|(name, _)| {
            !configured.iter().any(|c| c == std::ffi::OsStr::new(name))
                && inherited(name).is_none_or(|v| v.is_empty())
        })
        .collect()
}

fn to_io_error(e: anyhow::Error) -> io::Error {
    io::Error::other(e)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn no_envs() -> [(&'static str, &'static str); 0] {
        []
    }

    #[test]
    fn terminal_defaults_only_fill_what_is_missing() {
        let none = |_: &str| None;
        assert_eq!(
            terminal_defaults(&[], none),
            [("TERM", "xterm-256color"), ("COLORTERM", "truecolor")]
        );
        let configured = ["TERM".into()];
        assert_eq!(
            terminal_defaults(&configured, none),
            [("COLORTERM", "truecolor")]
        );
        let inherited = |n: &str| (n == "COLORTERM").then(|| "24bit".into());
        assert_eq!(
            terminal_defaults(&[], inherited),
            [("TERM", "xterm-256color")]
        );
        let empty = |_: &str| Some("".into());
        assert_eq!(terminal_defaults(&[], empty).len(), 2);
    }

    #[tokio::test]
    async fn runs_bash_and_captures_output() {
        let mut proc = spawn("echo hello", None, None, no_envs(), None, None, (80, 24)).unwrap();
        let mut collected = Vec::new();
        while let Some(chunk) = proc.output_rx.recv().await {
            collected.extend_from_slice(&chunk);
            if String::from_utf8_lossy(&collected).contains("hello") {
                break;
            }
        }
        assert!(String::from_utf8_lossy(&collected).contains("hello"));
        assert_eq!(proc.wait().await, 0);
    }

    /// `tangle` on a `tty` block: the pty session runs the code from the stable
    /// hidden file in `cwd`, and — unlike a temp file — the exit watcher
    /// leaves it in place.
    #[tokio::test]
    async fn a_tangle_block_runs_from_a_stable_file_in_cwd_and_keeps_it() {
        let dir = std::env::temp_dir().join(format!("meshfox-tangle-pty-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let dir = dir.canonicalize().unwrap();
        let canvas = dir.join("doc.canvas.md");
        let expected = dir.join(".meshfox-tangle-doc.canvas.md__t.sh");

        let origin = meshfox_core::tangle::BlockOrigin::new(&canvas).with_tangle("t");
        let mut proc = spawn(
            "echo \"script=$0\"",
            Some("bash"),
            Some("bash"),
            no_envs(),
            Some(&dir),
            Some(origin),
            (200, 24),
        )
        .unwrap();
        let mut collected = Vec::new();
        while let Some(chunk) = proc.output_rx.recv().await {
            collected.extend_from_slice(&chunk);
        }
        assert_eq!(proc.wait().await, 0);
        let output = String::from_utf8_lossy(&collected);
        assert!(
            output.contains(&format!("script={}", expected.display())),
            "ran from the tangled file: {output}"
        );
        assert_eq!(
            std::fs::read_to_string(&expected).unwrap(),
            "echo \"script=$0\"",
            "the tangled file outlives the session"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn reports_nonzero_exit_code() {
        let mut proc = spawn("exit 7", None, None, no_envs(), None, None, (80, 24)).unwrap();
        while proc.output_rx.recv().await.is_some() {}
        assert_eq!(proc.wait().await, 7);
    }

    #[tokio::test]
    async fn stdin_is_writable() {
        let mut proc = spawn(
            "read line; echo \"got: $line\"",
            None,
            None,
            no_envs(),
            None,
            None,
            (80, 24),
        )
        .unwrap();
        proc.write(b"hi there\n".to_vec());
        let mut collected = Vec::new();
        while let Some(chunk) = proc.output_rx.recv().await {
            collected.extend_from_slice(&chunk);
            if String::from_utf8_lossy(&collected).contains("got: hi there") {
                break;
            }
        }
        assert!(String::from_utf8_lossy(&collected).contains("got: hi there"));
    }

    #[tokio::test]
    async fn injects_extra_env_vars_on_top_of_the_inherited_ones() {
        let mut proc = spawn(
            "echo \"$INSTALL_PATH\"",
            None,
            None,
            [("INSTALL_PATH", "/opt/meshfox")],
            None,
            None,
            (80, 24),
        )
        .unwrap();
        let mut collected = Vec::new();
        while let Some(chunk) = proc.output_rx.recv().await {
            collected.extend_from_slice(&chunk);
            if String::from_utf8_lossy(&collected).contains("/opt/meshfox") {
                break;
            }
        }
        assert!(String::from_utf8_lossy(&collected).contains("/opt/meshfox"));
    }

    #[tokio::test]
    async fn kill_terminates_a_long_running_process() {
        let proc = spawn("sleep 30", None, None, no_envs(), None, None, (80, 24)).unwrap();
        proc.kill().unwrap();
        // Draining output_rx (dropped instead here, deliberately) isn't
        // needed to confirm the kill worked — `wait` below is enough.
        let mut proc = proc;
        let code = proc.wait().await;
        assert_ne!(code, 0);
    }

    #[tokio::test]
    async fn runs_under_an_explicit_interpreter() {
        // `tail -f` as a stand-in "interpreter" — no assumption about python
        // being installed, just proves a `tty` block's own `interpreter=`
        // actually reaches the pty instead of always running under `bash`
        // (bash would only report "hello: command not found"). It prints the
        // script file and then stays alive: a child that prints and exits at
        // once can lose its output to a reader that has not drained the pty
        // yet, which made this test flaky under a loaded full run. The test
        // kills it once it has seen the text.
        let mut proc = spawn(
            "hello from a tty interpreter",
            Some("tail -f"),
            None,
            no_envs(),
            None,
            None,
            (80, 24),
        )
        .unwrap();
        let mut collected = Vec::new();
        let seen = tokio::time::timeout(std::time::Duration::from_secs(30), async {
            while let Some(chunk) = proc.output_rx.recv().await {
                collected.extend_from_slice(&chunk);
                if String::from_utf8_lossy(&collected).contains("hello from a tty interpreter") {
                    return true;
                }
            }
            false
        })
        .await
        .unwrap_or(false);
        let _ = proc.kill();
        assert!(
            seen,
            "interpreter output never arrived: {:?}",
            String::from_utf8_lossy(&collected)
        );
    }

    #[tokio::test]
    async fn interpreter_temp_file_is_removed_once_the_child_exits() {
        let mut proc = spawn(
            "temp contents",
            Some("cat"),
            None,
            no_envs(),
            None,
            None,
            (80, 24),
        )
        .unwrap();
        let path = proc
            .cleanup
            .clone()
            .expect("interpreter spawn sets cleanup");
        assert!(path.exists());
        while let Some(chunk) = proc.output_rx.recv().await {
            if String::from_utf8_lossy(&chunk).contains("temp contents") {
                break;
            }
        }
        proc.wait().await;
        assert!(!path.exists());
    }

    #[tokio::test]
    async fn runs_in_the_given_cwd() {
        let dir = std::env::temp_dir();
        let mut proc = spawn("pwd -P", None, None, no_envs(), Some(&dir), None, (80, 24)).unwrap();
        let want = dir.canonicalize().unwrap().to_string_lossy().into_owned();
        let mut collected = Vec::new();
        while let Some(chunk) = proc.output_rx.recv().await {
            collected.extend_from_slice(&chunk);
            if String::from_utf8_lossy(&collected).contains(&want) {
                break;
            }
        }
        assert!(String::from_utf8_lossy(&collected).contains(&want));
    }

    /// The bug this test would have caught: a `tty` block used to be the
    /// one spawn path in this crate that never applied `[process_env]` at
    /// all (`stream_exec::spawn_bash`'s own equivalent test —
    /// `spawn_bash_extends_an_inherited_variable_via_local_env_config` —
    /// already covered every other one), so a `PATH` extension that fixed
    /// every plain block still left a `tty` block unable to find a
    /// Homebrew-installed binary under the macOS daemon's own minimal
    /// inherited `PATH`.
    #[tokio::test]
    async fn spawn_extends_an_inherited_variable_via_local_env_config() {
        let dir = std::env::temp_dir().join(format!(
            "meshfox-pty-env-override-test-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(dir.join(".meshfox")).unwrap();
        std::fs::write(
            dir.join(".meshfox").join("config.toml"),
            "[process_env]\nMESHFOX_PTY_ENV_OVERRIDE_TEST = \"$MESHFOX_PTY_ENV_OVERRIDE_TEST:added\"\n",
        )
        .unwrap();

        // A name no other test or real code reads, so mutating it here
        // can't race anything else in this test binary.
        std::env::set_var("MESHFOX_PTY_ENV_OVERRIDE_TEST", "base");
        let mut proc = spawn(
            "echo \"$MESHFOX_PTY_ENV_OVERRIDE_TEST\"",
            None,
            None,
            no_envs(),
            Some(&dir),
            None,
            (80, 24),
        )
        .unwrap();
        std::env::remove_var("MESHFOX_PTY_ENV_OVERRIDE_TEST");

        let mut collected = Vec::new();
        while let Some(chunk) = proc.output_rx.recv().await {
            collected.extend_from_slice(&chunk);
            if String::from_utf8_lossy(&collected).contains("base:added") {
                break;
            }
        }
        std::fs::remove_dir_all(&dir).ok();

        assert!(String::from_utf8_lossy(&collected).contains("base:added"));
    }
}
