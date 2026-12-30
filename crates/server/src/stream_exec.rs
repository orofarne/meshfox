//! The one actual runner behind every block a person can watch run live
//! and kill: `meshfox view`'s streaming/Kill button, `meshfox run`'s own
//! live terminal output (`crates/app/src/main.rs`'s `run_async`), and the
//! TUI (`crates/app/src/tui/app.rs`). `meshfox_core::exec` handles the
//! `interpreter=` parsing/resolution these spawns build their commands
//! around, but doesn't spawn anything itself — `tokio` stays out of that
//! crate (deliberately light, runtime-agnostic) by keeping the actual
//! async, cancellable spawning here in the server crate instead.

use std::io;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::mpsc;

fn apply_run_env(command: &mut Command, env: meshfox_core::process_env::RunEnvironment) {
    for name in env.remove {
        command.env_remove(name);
    }
    command.envs(env.values);
}

/// Which pipe a `SpawnedProcess::output_rx` line came from — see
/// `SpawnedProcess`'s own doc comment for why a caller needs this at all
/// given the two are still delivered on one interleaved channel.
/// `Serialize`s to `"stdout"`/`"stderr"` — the same tag `RunEvent::Output`
/// (`crate::RunEvent`) sends over the wire, so the web UI's live view can
/// split the two apart too, not just a `cache`d run's persisted result
/// (`core::output::ExecOutput::stdout`/`.stderr`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OutputStream {
    Stdout,
    Stderr,
}

/// A running process plus its merged stdout+stderr, line by line, in
/// roughly the order they were actually emitted (same caveat as
/// `core::exec`'s sync reader threads: two separate pipes have no
/// ordering guarantee between them) — each line tagged with which pipe it
/// came from (`OutputStream`), so a caller that wants the live/text-mode
/// interleaved view can still just read every line off in order (SPEC.md's
/// "Cached output"), while one that wants `output="markdown"` mode's split
/// rendering (`core::output::render_output_block_markdown` — stderr shown
/// as its own plain-text block, *before* the markdown one, since a script
/// can freely mix `print()`/`print(..., file=sys.stderr)` calls in any
/// order and stdout is the only half meant to be parsed as Markdown) can
/// accumulate the two separately from the very same stream, with no
/// after-the-fact "which lines were whose" guessing. The channel closes
/// (yields `None`) once the process has closed both streams — not
/// necessarily the same moment `child` is waitable, so callers still need
/// `child.wait()`.
pub struct SpawnedProcess {
    pub child: Child,
    pub output_rx: mpsc::UnboundedReceiver<(OutputStream, String)>,
    /// A temp file (`spawn_interpreter`'s materialized fence body) to
    /// remove once this process is done with it — removed on drop so it's
    /// cleaned up regardless of which path the caller takes to get there
    /// (normal completion, `kill`, or the run future just getting dropped).
    cleanup: Option<PathBuf>,
}

impl Drop for SpawnedProcess {
    fn drop(&mut self) {
        if let Some(path) = self.cleanup.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

impl SpawnedProcess {
    /// Kills the *whole process group* this child leads (see
    /// `spawn_bash`'s `process_group(0)`), not just the `bash` PID itself
    /// — a hung script is exactly the case where `bash` has spawned (and
    /// is blocked waiting on) a child of its own, e.g. a bare `sleep 30`
    /// or a server it started; `Child::start_kill()` alone only kills
    /// `bash`, leaving that child running as an orphan.
    pub fn kill(&self) -> io::Result<()> {
        let Some(pid) = self.child.id() else {
            return Ok(()); // already reaped, nothing to signal
        };
        // SAFETY: `libc::kill` with a negative pid signals every process in
        // that process group; `pid` is this child's own pid, and it was
        // made the leader of its own group at spawn time, so `-pid` reaches
        // exactly this subtree and nothing else.
        let ret = unsafe { libc::kill(-(pid as libc::pid_t), libc::SIGKILL) };
        if ret != 0 && io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH) {
            // ESRCH ("no such process") just means it already exited on its
            // own between the caller deciding to kill it and this call —
            // not a real failure.
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

/// Whether `block` has a streaming executor — either its `lang` is one
/// `core::exec::executor_for` already knows (today: bash/sh), or it
/// carries its own `interpreter=` attribute naming one explicitly. See
/// `spawn_block`.
pub fn supports(block: &meshfox_core::CodeBlock) -> bool {
    // A `form` fence is addressable (`scan_runnable_blocks` picks it up,
    // same as `button`, so a form's own `field var=`/`send=` can be
    // resolved/submitted by id+name) but never *runnable* in this sense —
    // it has no real code, and (unlike `button`) no `deps=` chain either,
    // since `crate::deps::validate` rejects both `deps=` and `autorun` on
    // one. Rejecting it here, rather than letting it fall through to
    // `is_supported_lang`'s otherwise-true answer, is what makes `meshfox
    // run`/`POST /api/run` against a form block fail with a clear
    // error (`run_block_impl` says a form is sent, not run) instead of silently
    // spawning a no-op the way a `button` fence legitimately does.
    if meshfox_core::is_form(&block.lang) {
        return false;
    }
    block.interpreter.is_some() || meshfox_core::is_supported_lang(&block.lang)
}

/// Spawns `code` under `bash -c`, as the leader of a fresh process group
/// (`process_group(0)`) so `SpawnedProcess::kill` can reach every process
/// the script itself spawns, not just `bash`. `kill_on_drop(true)` means
/// dropping the returned `Child` without an explicit wait (e.g. the server
/// task itself getting cancelled) still reaps `bash` rather than leaking
/// it — it does not, on its own, reach the rest of the group; that's what
/// `kill` is for.
///
/// `envs` is added on top of the inherited environment (never replaces
/// it) — this is how resolved `meshfox:var` values reach a block, see
/// `meshfox_core::vars`. `cwd`, when given, is the directory the child
/// starts in — a node's own canvas file's directory (see
/// `meshfox_core::canvas::Node::cwd`), not necessarily wherever the
/// server process itself happens to be running from; `None` inherits the
/// server's own cwd unchanged. Also where `meshfox_core::config`'s
/// `[process_env]` table (if any, resolved from `cwd`) gets merged in,
/// *below* `envs` — see `config::env_overrides`'s own doc comment for why
/// a worker's inherited environment (e.g. launchd's minimal one for a
/// macOS-daemon-spawned worker) sometimes needs this at all.
pub fn spawn_bash<I, K, V>(code: &str, envs: I, cwd: Option<&Path>) -> io::Result<SpawnedProcess>
where
    I: IntoIterator<Item = (K, V)>,
    K: AsRef<std::ffi::OsStr>,
    V: AsRef<std::ffi::OsStr>,
{
    let mut command = Command::new("bash");
    // `-e`: a script that doesn't check its own exit codes (a bare
    // `cp`/`mkdir`/`mv` failing partway through) would otherwise silently
    // continue past the failure and report whatever its last line's exit
    // code happens to be — usually success — instead of the real one.
    command.arg("-e").arg("-c").arg(code);
    apply_run_env(
        &mut command,
        meshfox_core::process_env::prepare(cwd, envs, &[]),
    );
    if let Some(cwd) = cwd {
        command.current_dir(cwd);
    }
    spawn_bash_command(command)
}

/// Run a lifecycle command using the environment captured at service start.
/// It deliberately does not reload process_env from a possibly edited config.
pub(crate) fn spawn_bash_frozen(
    code: &str,
    environment: &[(std::ffi::OsString, std::ffi::OsString)],
    cwd: &Path,
) -> io::Result<SpawnedProcess> {
    let mut command = Command::new("bash");
    command
        .arg("-e")
        .arg("-c")
        .arg(code)
        .current_dir(cwd)
        .env_clear()
        .envs(environment.iter().map(|(k, v)| (k, v)));
    spawn_bash_command(command)
}

fn spawn_bash_command(mut command: Command) -> io::Result<SpawnedProcess> {
    meshfox_core::capabilities::require_exec()?;
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .process_group(0)
        .spawn()?;

    let (tx, output_rx) = mpsc::unbounded_channel();
    spawn_line_reader(
        child.stdout.take().expect("piped stdout"),
        OutputStream::Stdout,
        tx.clone(),
    );
    spawn_line_reader(
        child.stderr.take().expect("piped stderr"),
        OutputStream::Stderr,
        tx,
    );

    Ok(SpawnedProcess {
        child,
        output_rx,
        cleanup: None,
    })
}

/// Spawns `program` (found via `PATH`, no shell involved) with `args`, as
/// the leader of a fresh process group — same cancellable/streamed shape as
/// `spawn_bash`, just without a shell or caller-supplied environment
/// variables in between (`meshfox_core::config`'s `[process_env]` table still
/// applies, same as every other spawn function here — see
/// `spawn_bash`'s own doc comment). Used to run a `file` node's
/// `interpreter target` (see `meshfox_core::Node::is_runnable_file`),
/// where `target` is a plain path string that has no business being
/// interpreted by a shell.
/// Starts `argv` in the background for "open this file": no terminal, not
/// waited for by the caller, in its own process group. Runs with the same
/// environment a block gets (`process_env::prepare`, so `[[env]]` in the
/// config applies), from `cwd`. Refused on a `--no-exec` core.
pub fn spawn_detached(argv: &[String], cwd: &Path) -> io::Result<()> {
    meshfox_core::capabilities::require_exec()?;
    let mut command = Command::new(&argv[0]);
    command.args(&argv[1..]);
    apply_run_env(
        &mut command,
        meshfox_core::process_env::prepare(Some(cwd), [] as [(&str, &str); 0], &[]),
    );
    let mut child = command
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()?;
    // Reaped, so a long-lived worker doesn't collect zombies.
    tokio::spawn(async move {
        let _ = child.wait().await;
    });
    Ok(())
}

pub fn spawn_process<I, S>(program: &str, args: I, cwd: Option<&Path>) -> io::Result<SpawnedProcess>
where
    I: IntoIterator<Item = S>,
    S: AsRef<std::ffi::OsStr>,
{
    meshfox_core::capabilities::require_exec()?;
    let mut command = Command::new(program);
    command.args(args);
    apply_run_env(
        &mut command,
        meshfox_core::process_env::prepare(cwd, [] as [(&str, &str); 0], &[]),
    );
    if let Some(cwd) = cwd {
        command.current_dir(cwd);
    }
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .process_group(0)
        .spawn()?;

    let (tx, output_rx) = mpsc::unbounded_channel();
    spawn_line_reader(
        child.stdout.take().expect("piped stdout"),
        OutputStream::Stdout,
        tx.clone(),
    );
    spawn_line_reader(
        child.stderr.take().expect("piped stderr"),
        OutputStream::Stderr,
        tx,
    );

    Ok(SpawnedProcess {
        child,
        output_rx,
        cleanup: None,
    })
}

/// Spawns `code` under an explicit `interpreter=` command (see
/// `meshfox_core::exec::split_interpreter`): `code` is written to a fresh
/// temp file first (shebang-style — works for interpreters that care about
/// `__file__`/script-relative paths, and sidesteps shell quoting entirely),
/// then run as `program args... tmpfile`, as the leader of a fresh process
/// group like every other spawn function here. The temp file is removed
/// once the returned `SpawnedProcess` is dropped (see its `Drop` impl).
///
/// `interpreter` is resolved through `meshfox_core::resolve_with_env`
/// first — an `@name` builtin (see `meshfox_core::builtin_interpreter`)
/// becomes `bash -c '<its script>' <name>` before anything below ever
/// sees it, with its `MESHFOX_*` env vars (config, and — for
/// `@python_venv` specifically — `MESHFOX_BLOCK_LANG` and, when
/// `origin` is given, `MESHFOX_VENV_DIR`) merged into `envs`; a plain, non-`@` `interpreter=`
/// never pays for any of that at all. `origin`'s canvas path, when given, is
/// the canvas file this block's fence actually lives in — not necessarily
/// derivable from `cwd` alone, since two unrelated canvases can share one
/// directory (see `meshfox_core::builtin_interpreter::resolve_with_env`'s
/// own doc comment for why that distinction matters). An `origin` that
/// carries `tangle` makes `code` a stable hidden file in `cwd` instead of a
/// temp file, left in place afterwards (`meshfox_core::tangle`).
pub fn spawn_interpreter<I, K, V>(
    interpreter: &str,
    code: &str,
    lang: Option<&str>,
    envs: I,
    cwd: Option<&Path>,
    origin: Option<meshfox_core::tangle::BlockOrigin<'_>>,
) -> io::Result<SpawnedProcess>
where
    I: IntoIterator<Item = (K, V)>,
    K: AsRef<std::ffi::OsStr>,
    V: AsRef<std::ffi::OsStr>,
{
    spawn_interpreter_on(
        interpreter,
        ScriptSource::Code(code),
        &[],
        lang,
        envs,
        cwd,
        origin,
    )
}

/// What `spawn_interpreter_on` hands its interpreter as the script argument.
pub enum ScriptSource<'a> {
    /// Inline code (a fence): written to a temp (or tangled) file first.
    Code(&'a str),
    /// An existing file (a `file` node's target), passed through as is —
    /// never copied, never removed.
    File(&'a Path),
}

/// `spawn_interpreter`'s body, generalized over where the script comes
/// from — a fence's inline code, or the file a runnable `file` node points
/// at (`meshfox_core::CodeBlock::target`).
///
/// `script_args` follow the script path on the command line — a block's
/// `--name=value` argument flags (`meshfox_core::CodeBlock::argv`).
pub fn spawn_interpreter_on<I, K, V>(
    interpreter: &str,
    source: ScriptSource<'_>,
    script_args: &[String],
    lang: Option<&str>,
    envs: I,
    cwd: Option<&Path>,
    origin: Option<meshfox_core::tangle::BlockOrigin<'_>>,
) -> io::Result<SpawnedProcess>
where
    I: IntoIterator<Item = (K, V)>,
    K: AsRef<std::ffi::OsStr>,
    V: AsRef<std::ffi::OsStr>,
{
    meshfox_core::capabilities::require_exec()?;
    let envs: Vec<(std::ffi::OsString, std::ffi::OsString)> = envs
        .into_iter()
        .map(|(k, v)| (k.as_ref().to_os_string(), v.as_ref().to_os_string()))
        .collect();
    // Snapshotted *before* any builtin extras are added below — exactly
    // the caller's own block-level `env=` locals, nothing else (no
    // `$PATH`/`$MESHFOX_CONFIG_*` leaking into `MESHFOX_ENV_NAMES`).
    let env_names: Vec<String> = envs
        .iter()
        .filter(|(_, v)| v.to_str() != Some(meshfox_core::nullable::NULL))
        .filter(|(k, _)| !meshfox_core::process_env::is_run_context(k))
        .map(|(k, _)| k.to_string_lossy().into_owned())
        .collect();

    let resolved_interpreter;
    let mut extra_envs = Vec::new();
    let interpreter = match meshfox_core::resolve_with_env(
        interpreter,
        lang,
        cwd,
        origin.map(|o| o.canvas_path),
        &env_names,
    )? {
        Some((path, builtin_envs)) => {
            extra_envs = builtin_envs;
            resolved_interpreter = path;
            resolved_interpreter.as_str()
        }
        None => interpreter,
    };

    let (program, args) = meshfox_core::split_interpreter(interpreter).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("interpreter={interpreter:?} isn't a valid shell-word command"),
        )
    })?;

    let (path, cleanup) = match source {
        ScriptSource::Code(code) => meshfox_core::script_file(code, lang, cwd, origin)?,
        ScriptSource::File(path) => (path.to_path_buf(), None),
    };

    let mut command = Command::new(&program);
    command.args(&args).arg(&path).args(script_args);
    apply_run_env(
        &mut command,
        meshfox_core::process_env::prepare(cwd, envs, &extra_envs),
    );
    if let Some(cwd) = cwd {
        command.current_dir(cwd);
    }
    let spawned = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .process_group(0)
        .spawn();

    let mut child = match spawned {
        Ok(child) => child,
        Err(e) => {
            if let Some(path) = &cleanup {
                let _ = std::fs::remove_file(path);
            }
            return Err(e);
        }
    };

    let (tx, output_rx) = mpsc::unbounded_channel();
    spawn_line_reader(
        child.stdout.take().expect("piped stdout"),
        OutputStream::Stdout,
        tx.clone(),
    );
    spawn_line_reader(
        child.stderr.take().expect("piped stderr"),
        OutputStream::Stderr,
        tx,
    );

    Ok(SpawnedProcess {
        child,
        output_rx,
        cleanup,
    })
}

/// Spawns `block`'s code under its own `interpreter=` if it has one,
/// otherwise under plain `bash` — the single dispatch point every caller
/// running a fenced code block (as opposed to a `file` node's
/// `interpreter target`, which always has an interpreter and goes through
/// `spawn_process` directly) should use, so a new interpreter-aware caller
/// never has to duplicate this branch. See `supports` for the matching
/// eligibility check.
///
/// `canvas_path`, when given, is threaded straight through to
/// `spawn_interpreter` — see its own doc comment.
pub fn spawn_block<I, K, V>(
    block: &meshfox_core::CodeBlock,
    envs: I,
    cwd: Option<&Path>,
    canvas_path: Option<&Path>,
) -> io::Result<SpawnedProcess>
where
    I: IntoIterator<Item = (K, V)>,
    K: AsRef<std::ffi::OsStr>,
    V: AsRef<std::ffi::OsStr>,
{
    // A variable's value travels in the process environment, which the OS
    // bounds; say which variable is to blame instead of a bare E2BIG.
    let envs: Vec<(std::ffi::OsString, std::ffi::OsString)> = envs
        .into_iter()
        .map(|(k, v)| (k.as_ref().to_os_string(), v.as_ref().to_os_string()))
        .collect();
    spawn_block_with(block, envs.iter().map(|(k, v)| (k, v)), cwd, canvas_path)
        .map_err(|e| meshfox_core::process_env::explain_env_too_large(e, &envs))
}

fn spawn_block_with<I, K, V>(
    block: &meshfox_core::CodeBlock,
    envs: I,
    cwd: Option<&Path>,
    canvas_path: Option<&Path>,
) -> io::Result<SpawnedProcess>
where
    I: IntoIterator<Item = (K, V)>,
    K: AsRef<std::ffi::OsStr>,
    V: AsRef<std::ffi::OsStr>,
{
    if meshfox_core::is_button(&block.lang) {
        // A `button` fence has no real code of its own — its whole point is
        // its `deps=` chain, already run before this by the same caller
        // that runs any other block's dependencies. Spawn a genuine (if
        // trivial, instant, silent) process rather than fabricating a
        // `SpawnedProcess` by hand, so kill/output-streaming/exit-code
        // handling stay exactly the same as for any other block.
        // `crate::deps::validate` already rejects `interpreter=` alongside
        // `button`, so this never needs to consider one.
        return spawn_bash(":", envs, cwd);
    }
    if let (Some(target), Some(interpreter)) = (&block.target, &block.interpreter) {
        // A runnable `file` node: the target is the script. A relative path
        // is taken against the block's working directory (callers that
        // confine paths resolve it to an absolute one first).
        let path = cwd
            .map(|dir| dir.join(&target.path))
            .unwrap_or_else(|| Path::new(&target.path).to_path_buf());
        return spawn_interpreter_on(
            interpreter,
            ScriptSource::File(&path),
            &block.argv,
            Some(&block.lang),
            envs,
            cwd,
            block_origin(block, canvas_path),
        );
    }
    match &block.interpreter {
        Some(interpreter) => spawn_interpreter_on(
            interpreter,
            ScriptSource::Code(&block.source()),
            &block.argv,
            Some(&block.lang),
            envs,
            cwd,
            block_origin(block, canvas_path),
        ),
        None => spawn_bash(&block.source(), envs, cwd),
    }
}

/// `block`'s [`BlockOrigin`](meshfox_core::tangle::BlockOrigin): its canvas
/// file, plus its name when it carries `tangle`. `None` without a canvas
/// path — there is nothing to name a tangled file after.
pub fn block_origin<'a>(
    block: &'a meshfox_core::CodeBlock,
    canvas_path: Option<&'a Path>,
) -> Option<meshfox_core::tangle::BlockOrigin<'a>> {
    let origin = meshfox_core::tangle::BlockOrigin::new(canvas_path?);
    Some(match (block.tangle(), block.name.as_deref()) {
        (true, Some(name)) => origin.with_tangle(name),
        _ => origin,
    })
}

fn spawn_line_reader<R>(
    reader: R,
    stream: OutputStream,
    tx: mpsc::UnboundedSender<(OutputStream, String)>,
) where
    R: AsyncRead + Unpin + Send + 'static,
{
    tokio::spawn(async move {
        let mut lines = BufReader::new(reader).lines();
        // EOF or a read error either way ends this stream.
        while let Ok(Some(line)) = lines.next_line().await {
            if tx.send((stream, line)).is_err() {
                break; // receiver gone — nobody left to read this
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn no_envs() -> [(&'static str, &'static str); 0] {
        []
    }

    #[tokio::test]
    async fn merges_stdout_and_lets_the_child_be_waited_on() {
        let mut proc = spawn_bash("echo one; echo two", no_envs(), None).unwrap();
        let mut lines = Vec::new();
        while let Some((_, line)) = proc.output_rx.recv().await {
            lines.push(line);
        }
        let status = proc.child.wait().await.unwrap();
        assert_eq!(lines, vec!["one", "two"]);
        assert_eq!(status.code(), Some(0));
    }

    #[tokio::test]
    async fn interleaves_stdout_and_stderr_in_emission_order() {
        let mut proc = spawn_bash(
            "echo out1; sleep 0.05; echo err1 >&2; sleep 0.05; echo out2; sleep 0.05; echo err2 >&2",
            no_envs(),
            None,
        )
        .unwrap();
        let mut lines = Vec::new();
        while let Some((_, line)) = proc.output_rx.recv().await {
            lines.push(line);
        }
        let _ = proc.child.wait().await.unwrap();
        assert_eq!(lines, vec!["out1", "err1", "out2", "err2"]);
    }

    #[tokio::test]
    async fn each_line_is_tagged_with_the_pipe_it_came_from() {
        // Same `sleep`-between-lines trick `interleaves_stdout_and_stderr_
        // in_emission_order` above uses — stdout/stderr are two separate
        // pipes with no ordering guarantee between them, so without an
        // artificial gap the three `echo`s can (and did, flakily) land in
        // any relative order.
        let mut proc = spawn_bash(
            "echo out1; sleep 0.05; echo err1 >&2; sleep 0.05; echo out2",
            no_envs(),
            None,
        )
        .unwrap();
        let mut tagged = Vec::new();
        while let Some(pair) = proc.output_rx.recv().await {
            tagged.push(pair);
        }
        let _ = proc.child.wait().await.unwrap();
        assert_eq!(
            tagged,
            vec![
                (OutputStream::Stdout, "out1".to_string()),
                (OutputStream::Stderr, "err1".to_string()),
                (OutputStream::Stdout, "out2".to_string()),
            ]
        );
    }

    #[tokio::test]
    async fn captures_output_with_no_trailing_newline() {
        let mut proc = spawn_bash("printf 'no newline'", no_envs(), None).unwrap();
        let mut lines = Vec::new();
        while let Some((_, line)) = proc.output_rx.recv().await {
            lines.push(line);
        }
        let _ = proc.child.wait().await.unwrap();
        assert_eq!(lines, vec!["no newline"]);
    }

    #[tokio::test]
    async fn reports_nonzero_exit_code() {
        let mut proc = spawn_bash("exit 7", no_envs(), None).unwrap();
        while proc.output_rx.recv().await.is_some() {}
        let status = proc.child.wait().await.unwrap();
        assert_eq!(status.code(), Some(7));
    }

    /// Regression test: `spawn_bash` used to run without `-e`, so a script
    /// with an early failing command that never checks its own exit code
    /// (a bare `cp`/`mkdir`/`mv` to a path it can't write) silently kept
    /// going — the final reported exit code came from whatever its *last*
    /// line happened to be, not the real failure. Multi-line scripts (like
    /// README.md's own "Install" block) rely on `-e` to stop and report the
    /// actual failure instead.
    #[tokio::test]
    async fn a_failing_command_stops_the_script_instead_of_being_silently_ignored() {
        let mut proc = spawn_bash(
            "echo before; false; echo after-should-not-print",
            no_envs(),
            None,
        )
        .unwrap();
        let mut lines = Vec::new();
        while let Some((_, line)) = proc.output_rx.recv().await {
            lines.push(line);
        }
        let status = proc.child.wait().await.unwrap();
        assert_eq!(lines, vec!["before"], "unexpected output: {lines:?}");
        assert_ne!(status.code(), Some(0));
    }

    #[tokio::test]
    async fn spawn_interpreter_runs_code_via_the_named_program() {
        // `cat` as a stand-in "interpreter" — no assumption about python
        // being installed, just proves the temp-file-plus-args plumbing.
        let mut proc =
            spawn_interpreter("cat", "hello from a temp file", None, no_envs(), None, None)
                .unwrap();
        let mut lines = Vec::new();
        while let Some((_, line)) = proc.output_rx.recv().await {
            lines.push(line);
        }
        let status = proc.child.wait().await.unwrap();
        assert_eq!(lines, vec!["hello from a temp file"]);
        assert_eq!(status.code(), Some(0));
    }

    #[tokio::test]
    async fn spawn_interpreter_rejects_malformed_command() {
        // `SpawnedProcess` (the `Ok` side) doesn't implement `Debug` — it
        // owns a live child process/channel, nothing worth debug-printing
        // — so this matches instead of `.unwrap_err()`.
        match spawn_interpreter(r#"unterminated ""#, "code", None, no_envs(), None, None) {
            Err(e) => assert_eq!(e.kind(), io::ErrorKind::InvalidInput),
            Ok(_) => panic!("expected an error for a malformed interpreter command"),
        }
    }

    /// End-to-end through the real `@agent` builtin (its embedded script,
    /// `spawn_interpreter`'s own `@`-detection, config-env merge) without
    /// ever actually invoking a real `claude`/`codex` binary: an unknown
    /// `MESHFOX_CONFIG_INTERPRETERS_AGENT_PROVIDER` value hits `agent.sh`'s
    /// own `*)` branch and exits 1 before either provider's command is
    /// ever reached.
    ///
    /// Forces that value via a *local* `.meshfox/config.toml` in a fresh
    /// temp `cwd`, not a plain `envs` override — config-derived vars are
    /// merged in *after* the caller's own `envs` (see `spawn_interpreter`'s
    /// own doc comment on precedence), so an env override alone would lose
    /// to whatever this machine's real `~/.meshfox/config.toml` happens to
    /// say; a local override, per `meshfox_core::config`'s own "local wins"
    /// precedence, reliably wins over that same global file instead,
    /// keeping this deterministic regardless of the developer's own
    /// machine (a real, unrelated `provider` setting there used to make
    /// this test flaky/fail outright).
    #[tokio::test]
    async fn spawn_interpreter_resolves_the_agent_builtin_and_merges_config_env() {
        let dir = std::env::temp_dir().join(format!(
            "meshfox-agent-builtin-test-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(dir.join(".meshfox")).unwrap();
        std::fs::write(
            dir.join(".meshfox").join("config.toml"),
            "[interpreters.agent]\nprovider = \"bogus-provider\"\n",
        )
        .unwrap();

        let mut proc = spawn_interpreter(
            "@agent",
            "an unused prompt",
            None,
            no_envs(),
            Some(&dir),
            None,
        )
        .unwrap();
        let mut lines = Vec::new();
        while let Some((_, line)) = proc.output_rx.recv().await {
            lines.push(line);
        }
        let status = proc.child.wait().await.unwrap();
        assert_ne!(status.code(), Some(0));
        assert!(
            lines.iter().any(|l| l.contains("bogus-provider")),
            "expected agent.sh's own unknown-provider message, got: {lines:?}"
        );

        std::fs::remove_dir_all(&dir).ok();
    }

    /// The concrete motivating case for `[process_env]`: a worker whose own
    /// inherited `PATH` is missing something a block needs (a macOS-daemon-
    /// spawned worker inherits launchd's minimal `PATH`, not a login
    /// shell's — see `meshfox_core::config::env_overrides`'s own doc
    /// comment) can extend it via a local `.meshfox/config.toml`, using
    /// `$NAME` to splice in whatever this process already had rather than
    /// clobbering it outright.
    #[tokio::test]
    async fn spawn_bash_extends_an_inherited_variable_via_local_env_config() {
        let dir = std::env::temp_dir().join(format!(
            "meshfox-env-override-test-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(dir.join(".meshfox")).unwrap();
        std::fs::write(
            dir.join(".meshfox").join("config.toml"),
            "[process_env]\nMESHFOX_ENV_OVERRIDE_TEST = \"$MESHFOX_ENV_OVERRIDE_TEST:added\"\n",
        )
        .unwrap();

        // `MESHFOX_ENV_OVERRIDE_TEST` is a name no other test or real code
        // reads, so mutating it here can't race anything else in this test
        // binary.
        std::env::set_var("MESHFOX_ENV_OVERRIDE_TEST", "base");
        let mut proc =
            spawn_bash("echo \"$MESHFOX_ENV_OVERRIDE_TEST\"", no_envs(), Some(&dir)).unwrap();
        std::env::remove_var("MESHFOX_ENV_OVERRIDE_TEST");

        let mut lines = Vec::new();
        while let Some((_, line)) = proc.output_rx.recv().await {
            lines.push(line);
        }
        let status = proc.child.wait().await.unwrap();
        std::fs::remove_dir_all(&dir).ok();

        assert_eq!(lines, vec!["base:added"]);
        assert_eq!(status.code(), Some(0));
    }

    /// A block's own explicit `envs` (resolved `meshfox:var`s) still wins
    /// over a same-named `[process_env]` config entry — config is a base extension,
    /// not something a block author has to fight around.
    #[tokio::test]
    async fn spawn_bash_lets_caller_envs_override_a_same_named_env_config_entry() {
        let dir = std::env::temp_dir().join(format!(
            "meshfox-env-override-precedence-test-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(dir.join(".meshfox")).unwrap();
        std::fs::write(
            dir.join(".meshfox").join("config.toml"),
            "[process_env]\nFOO = \"from-config\"\n",
        )
        .unwrap();

        let mut proc = spawn_bash("echo \"$FOO\"", [("FOO", "from-caller")], Some(&dir)).unwrap();
        let mut lines = Vec::new();
        while let Some((_, line)) = proc.output_rx.recv().await {
            lines.push(line);
        }
        let status = proc.child.wait().await.unwrap();
        std::fs::remove_dir_all(&dir).ok();

        assert_eq!(lines, vec!["from-caller"]);
        assert_eq!(status.code(), Some(0));
    }

    #[tokio::test]
    async fn spawn_interpreter_rejects_an_unknown_builtin_name() {
        match spawn_interpreter("@nonexistent", "code", None, no_envs(), None, None) {
            Err(e) => assert_eq!(e.kind(), io::ErrorKind::InvalidInput),
            Ok(_) => panic!("expected an error for an unknown @builtin name"),
        }
    }

    #[tokio::test]
    async fn spawn_interpreter_cleans_up_its_temp_file_on_drop() {
        let mut proc =
            spawn_interpreter("cat", "temp contents", None, no_envs(), None, None).unwrap();
        let path = proc
            .cleanup
            .clone()
            .expect("interpreter spawn sets cleanup");
        while proc.output_rx.recv().await.is_some() {}
        proc.child.wait().await.unwrap();
        drop(proc);
        assert!(!path.exists());
    }

    #[tokio::test]
    async fn spawn_block_runs_a_button_fence_as_a_silent_no_op() {
        // A `button` fence's own "code" is just a description, never
        // executed — `spawn_block` should ignore it entirely and still
        // succeed with no output, same as any other block's caller expects
        // (only its already-run `deps=` chain is the real payload).
        let block = test_block("button", None, "this is prose, not code — never run");
        let mut proc = spawn_block(&block, no_envs(), None, None).unwrap();
        let mut lines = Vec::new();
        while let Some((_, line)) = proc.output_rx.recv().await {
            lines.push(line);
        }
        assert!(lines.is_empty());
        let status = proc.child.wait().await.unwrap();
        assert!(status.success());
    }

    #[tokio::test]
    async fn spawn_block_dispatches_to_interpreter_when_set() {
        let block = test_block("cat", Some("cat"), "via interpreter");
        let mut proc = spawn_block(&block, no_envs(), None, None).unwrap();
        let mut lines = Vec::new();
        while let Some((_, line)) = proc.output_rx.recv().await {
            lines.push(line);
        }
        assert_eq!(lines, vec!["via interpreter"]);
    }

    /// `tangle`: the code runs from a stable hidden file in `cwd` and the
    /// file outlives the run; without the flag it is a temp file, removed.
    #[tokio::test]
    async fn spawn_block_runs_a_tangle_block_from_a_stable_file_in_cwd() {
        let dir = std::env::temp_dir().join(format!("meshfox-tangle-spawn-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let dir = dir.canonicalize().unwrap();
        let canvas = dir.join("doc.canvas.md");

        let md = "```bash name=\"x\" interpreter=\"bash\" tangle\necho \"$0\"\n```\n";
        let block = meshfox_core::scan_code_blocks(md).remove(0);
        assert!(block.tangle());
        let expected = dir.join(".meshfox-tangle-doc.canvas.md__x.sh");

        for _ in 0..2 {
            let mut proc = spawn_block(&block, no_envs(), Some(&dir), Some(&canvas)).unwrap();
            let mut lines = Vec::new();
            while let Some((_, line)) = proc.output_rx.recv().await {
                lines.push(line);
            }
            let _ = proc.child.wait().await;
            drop(proc);
            assert_eq!(lines, vec![expected.display().to_string()]);
            assert_eq!(
                std::fs::read_to_string(&expected).unwrap(),
                "echo \"$0\"",
                "the tangled file stays after the run"
            );
        }

        let plain = test_block("bash", Some("bash"), "echo \"$0\"");
        assert!(!plain.tangle());
        let mut proc = spawn_block(&plain, no_envs(), Some(&dir), Some(&canvas)).unwrap();
        let mut lines = Vec::new();
        while let Some((_, line)) = proc.output_rx.recv().await {
            lines.push(line);
        }
        assert_eq!(lines.len(), 1);
        assert!(
            !lines[0].starts_with(dir.to_str().unwrap()),
            "a block without `tangle` still runs from the temp dir: {}",
            lines[0]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The documented side effect of running from the project directory: Node
    /// reads the nearest `package.json`, so a `"type": "module"` project turns
    /// a tangled CommonJS block (`require`) into an ES module, while the same
    /// block from the temp dir — outside any project — stays CommonJS.
    #[tokio::test]
    async fn a_tangle_block_follows_the_projects_package_json_type() {
        if std::process::Command::new("node")
            .arg("--version")
            .output()
            .is_err()
        {
            return; // no Node on this machine
        }
        let dir = std::env::temp_dir().join(format!("meshfox-tangle-pkg-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let dir = dir.canonicalize().unwrap();
        std::fs::write(dir.join("package.json"), "{\"type\": \"module\"}").unwrap();
        let canvas = dir.join("doc.canvas.md");

        async fn run(block: &meshfox_core::CodeBlock, dir: &Path, canvas: &Path) -> (String, i32) {
            let mut proc = spawn_block(block, no_envs(), Some(dir), Some(canvas)).unwrap();
            let mut text = String::new();
            while let Some((_, line)) = proc.output_rx.recv().await {
                text.push_str(&line);
                text.push('\n');
            }
            let code = proc.child.wait().await.unwrap().code().unwrap_or(-1);
            (text, code)
        }
        let source = "console.log(typeof require)";
        let tangled = meshfox_core::scan_code_blocks(&format!(
            "```javascript name=\"c\" interpreter=\"node\" tangle\n{source}\n```\n"
        ))
        .remove(0);
        let plain = meshfox_core::scan_code_blocks(&format!(
            "```javascript name=\"c\" interpreter=\"node\"\n{source}\n```\n"
        ))
        .remove(0);

        let (text, code) = run(&tangled, &dir, &canvas).await;
        assert_eq!((text.trim(), code), ("undefined", 0), "an ES module here");
        let (text, code) = run(&plain, &dir, &canvas).await;
        assert_eq!((text.trim(), code), ("function", 0), "CommonJS from /tmp");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn spawn_block_falls_back_to_bash_with_no_interpreter() {
        let block = test_block("bash", None, "echo via bash");
        let mut proc = spawn_block(&block, no_envs(), None, None).unwrap();
        let mut lines = Vec::new();
        while let Some((_, line)) = proc.output_rx.recv().await {
            lines.push(line);
        }
        assert_eq!(lines, vec!["via bash"]);
    }

    fn test_block(lang: &str, interpreter: Option<&str>, code: &str) -> meshfox_core::CodeBlock {
        let md = match interpreter {
            Some(i) => format!("```{lang} name=\"x\" interpreter=\"{i}\"\n{code}\n```\n"),
            None => format!("```{lang} name=\"x\"\n{code}\n```\n"),
        };
        meshfox_core::scan_code_blocks(&md).remove(0)
    }

    #[test]
    fn supports_true_for_bash_or_interpreter_regardless_of_lang() {
        assert!(supports(&test_block("bash", None, "echo hi")));
        assert!(supports(&test_block("python", Some("python3"), "print(1)")));
    }

    #[tokio::test]
    async fn injects_extra_env_vars_on_top_of_the_inherited_ones() {
        let mut proc = spawn_bash(
            "echo \"$INSTALL_PATH\"",
            [("INSTALL_PATH", "/opt/meshfox")],
            None,
        )
        .unwrap();
        let mut lines = Vec::new();
        while let Some((_, line)) = proc.output_rx.recv().await {
            lines.push(line);
        }
        assert_eq!(lines, vec!["/opt/meshfox"]);
    }

    #[tokio::test]
    async fn kill_terminates_a_long_running_process() {
        let mut proc = spawn_bash("sleep 30", no_envs(), None).unwrap();
        proc.kill().unwrap();
        let status = proc.child.wait().await.unwrap();
        assert!(!status.success());
    }

    #[tokio::test]
    async fn kill_reaches_the_whole_process_group_not_just_bash() {
        // A script with a preceding command forces bash to actually fork a
        // child for `sleep` rather than exec-replacing itself — the exact
        // shape of a real "hung block" (bash blocked waiting on something
        // it spawned). `Child::start_kill()` alone only kills `bash`,
        // leaving `sleep` running as an orphan — this is the bug `kill`
        // exists to avoid.
        //
        // The script prints `sleep`'s own pid only once it has been forked,
        // and the test waits for that line before killing: a bare
        // "starting" line printed *before* the fork leaves a window where
        // `kill` lands while bash is still mid-fork, bash dies, and the
        // not-yet-signalled `sleep` is born into the group afterwards and
        // survives (seen when the whole suite ran under load).
        let mut proc = spawn_bash("sleep 30 & echo $!; wait", no_envs(), None).unwrap();
        while let Some((_, line)) = proc.output_rx.recv().await {
            if line.trim().parse::<u32>().is_ok() {
                break;
            }
        }
        let pgid = proc.child.id().expect("still running") as libc::pid_t;

        proc.kill().unwrap();
        proc.child.wait().await.unwrap();
        // Give the OS a moment to actually deliver/process the signal.
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;

        // `kill(pid, 0)` sends no signal — it just checks whether anything
        // in that group still exists.
        let still_alive = unsafe { libc::kill(-pgid, 0) } == 0;
        assert!(
            !still_alive,
            "a process in the killed group is still running"
        );
    }

    #[tokio::test]
    async fn unsupported_language_is_not_reported_as_supported() {
        // `ruby` with no `interpreter=` would never actually reach here in
        // practice — the fence scanner already excludes it as a candidate
        // (see `fence::candidate_fences`) — but `supports` is tested here
        // in isolation regardless, hence a hand-built `CodeBlock` rather
        // than one scanned out of markdown.
        assert!(!supports(&block_with_lang("ruby")));
        assert!(supports(&test_block("bash", None, "echo hi")));
        assert!(supports(&test_block("sh", None, "echo hi")));
    }

    #[test]
    fn a_form_fence_is_never_reported_as_supported() {
        // Unlike `button` (a legitimate no-op target, run for its `deps=`
        // chain), a `form` fence has no real code and no `deps=` chain —
        // `meshfox run`/`POST /api/run` against one should fail loudly,
        // not silently spawn a no-op.
        let md = "```form name=\"x\"\nfield var=\"Y\"\n```\n";
        let block = meshfox_core::scan_code_blocks(md).remove(0);
        assert!(!supports(&block));
        // `button` stays a supported no-op, unaffected by this.
        let md = "```button name=\"go\"\nRun it\n```\n";
        let block = meshfox_core::scan_code_blocks(md).remove(0);
        assert!(supports(&block));
    }

    fn block_with_lang(lang: &str) -> meshfox_core::CodeBlock {
        meshfox_core::CodeBlock {
            arguments: Default::default(),
            argument_types: Default::default(),
            lang: lang.to_string(),
            name: Some("x".to_string()),
            cache: false,
            default: false,
            tty: false,
            autoclose: false,
            service: false,
            always: false,
            autorun: false,
            render: None,
            fold: false,
            deps: Vec::new(),
            env: Vec::new(),
            interpreter: None,
            attrs: std::collections::HashMap::new(),
            code: "echo hi".to_string(),
            extends: Vec::new(),
            inherited: String::new(),
            argv: Vec::new(),
            target: None,
            span: 0..0,
        }
    }

    #[tokio::test]
    async fn spawn_process_runs_a_program_directly_with_args() {
        let mut proc = spawn_process("echo", ["one", "two"], None).unwrap();
        let mut lines = Vec::new();
        while let Some((_, line)) = proc.output_rx.recv().await {
            lines.push(line);
        }
        let status = proc.child.wait().await.unwrap();
        assert_eq!(lines, vec!["one two"]);
        assert_eq!(status.code(), Some(0));
    }

    #[tokio::test]
    async fn spawn_process_kill_terminates_it() {
        let mut proc = spawn_process("sleep", ["30"], None).unwrap();
        proc.kill().unwrap();
        let status = proc.child.wait().await.unwrap();
        assert!(!status.success());
    }

    #[tokio::test]
    async fn spawn_bash_runs_in_the_given_cwd() {
        let dir = std::env::temp_dir();
        let mut proc = spawn_bash("pwd -P", no_envs(), Some(&dir)).unwrap();
        let mut lines = Vec::new();
        while let Some((_, line)) = proc.output_rx.recv().await {
            lines.push(line);
        }
        assert_eq!(lines, vec![dir.canonicalize().unwrap().to_string_lossy()]);
    }

    #[tokio::test]
    async fn spawn_interpreter_runs_in_the_given_cwd() {
        // `bash` as the "interpreter", run against a temp file containing
        // `pwd -P` — proves `cwd` reaches the actual spawned child, not
        // just whatever `bash -c` would've inherited.
        let dir = std::env::temp_dir();
        let mut proc =
            spawn_interpreter("bash", "pwd -P", None, no_envs(), Some(&dir), None).unwrap();
        let mut lines = Vec::new();
        while let Some((_, line)) = proc.output_rx.recv().await {
            lines.push(line);
        }
        assert_eq!(lines, vec![dir.canonicalize().unwrap().to_string_lossy()]);
    }

    #[tokio::test]
    async fn spawn_process_runs_in_the_given_cwd() {
        let dir = std::env::temp_dir();
        let mut proc = spawn_process("pwd", ["-P"], Some(&dir)).unwrap();
        let mut lines = Vec::new();
        while let Some((_, line)) = proc.output_rx.recv().await {
            lines.push(line);
        }
        assert_eq!(lines, vec![dir.canonicalize().unwrap().to_string_lossy()]);
    }
}
