//! `meshfox tui`: an ncurses-style terminal viewer for a canvas — browse
//! the node tree, read a node's rendered Markdown body (syntax-highlighted
//! code, local images), and run blocks with live streamed output, same
//! deps-chain/cache/`meshfox:var` handling as `meshfox run`/`meshfox view`.
//! A `tty` block hands the real terminal over to its process, same as
//! `meshfox run` does (see `run_tty_handoff` below) — no in-app terminal
//! emulator. `e` opens a fullscreen raw-source editor on the selected
//! node's own file (`source_editor`) — the terminal counterpart to the
//! web UI's Source mode; still no *structural* editing (that's `meshfox
//! node ...`/the browser UI's Edit mode's dedicated node operations).

mod ansi;
mod app;
mod backend;
mod braille;
mod clipboard;
mod color_depth;
mod date_picker;
mod document_layout;
mod external_editor;
mod image_metrics;
mod image_render;
mod image_scroll;
mod markdown;
mod math;
mod open_file;
mod palette;
mod path_picker;
mod search;
mod selection;
mod source_diff;
mod source_editor;
mod spatial;
mod status_message;
mod svg_raster;
mod table;
#[cfg(test)]
mod table_layout_tests;
mod terminal_colors;
mod terminal_status;
pub(crate) mod theme;
mod tree;
mod unicode_picker;
// `pub(crate)` (not the default private) so `syntax_registry.rs`'s own
// tests can reference `ui::SOURCE_EDITOR_THEME` directly rather than
// hardcoding a second copy of it that could silently drift out of sync.
pub(crate) mod ui;

use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use backend::PositionedBackend;
use crossterm::event::{DisableMouseCapture, EnableMouseCapture, Event, KeyEventKind};
use crossterm::execute;
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use ratatui::Terminal;

use app::{App, BackgroundMsg};
use meshfox_core::deps::BlockAddr;

pub async fn run(canvas_path: PathBuf, initial_node: Option<String>) -> io::Result<()> {
    // Raw mode + the alternate screen go up *before* `App::new` — it calls
    // `Picker::from_query_stdio()` (see `app::App::new`), which queries the
    // terminal for its graphics-protocol support by writing an escape
    // sequence and reading the reply directly off stdin. That only works
    // reliably once the terminal is already in raw mode (no line buffering,
    // no local echo racing the reply) — querying first and only enabling
    // raw mode afterward leaves the query's own answer sitting in a
    // line-buffered read that nothing then consumes correctly, and (worse)
    // leaves the terminal in whatever half-toggled state the query left it,
    // which is what silently ate every keypress before this fix.
    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen, EnableMouseCapture)?;
    // Before `App::new`: its `Picker` query and this one both read stdin.
    terminal_colors::query();
    svg_raster::warm_up_fonts();
    let backend = PositionedBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    let (background_tx, mut background_rx) =
        tokio::sync::mpsc::unbounded_channel::<BackgroundMsg>();

    // TUI is always a client of *some* worker for this file from here on —
    // its own embedded one if nobody else's is running, someone else's
    // otherwise (a local sibling `view`/`tui` session, or an externally-
    // configured coordinator — see `crate::coordinator`'s own doc comment
    // for why both feed the same decision) — never both parsing/writing the
    // file directly the way it used to. `coordinator::resolve` is called
    // directly here (rather than letting `meshfox_server::run` do its own
    // `worker_lock` internally, as `view_worker` does) specifically so this
    // can learn the resolved port *synchronously*, needed before any of
    // `App`'s own HTTP calls can work — see `meshfox_server::serve_as_worker`'s
    // own doc comment for why that's a separate, lower-level entry point
    // from `run` for exactly this reason. A resolve failure (a configured
    // `server_socket` that's unreachable, or the local lock file itself
    // couldn't be read) is a real, printed error, not a silent degrade to
    // today's direct-file/local-process behavior — matching every other
    // core-launch operation's own "no silent fallback" posture.
    let mut embedded_worker = false;
    let worker_port = match crate::coordinator::resolve(&canvas_path).await {
        Ok(crate::coordinator::Resolved::Us(guard)) => {
            embedded_worker = true;
            let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
            // `auto_exit: false` matters here specifically — with `true`, a
            // browser tab that peeked at this worker and then closed would
            // eventually call `std::process::exit(0)` (`TabGuard`), killing
            // this whole TUI session, not just the embedded worker.
            // `quiet: true` — a stray write to the shared stdout this
            // process's own alt-screen rendering owns would corrupt it.
            let worker = tokio::spawn(meshfox_server::serve_as_worker(
                canvas_path.clone(),
                0,
                false,
                None,
                true,
                guard,
                Some(ready_tx),
            ));
            match crate::coordinator::ready_port(worker, ready_rx).await {
                Ok(port) => Some(port),
                Err(e) => {
                    disable_raw_mode()?;
                    execute!(
                        terminal.backend_mut(),
                        LeaveAlternateScreen,
                        DisableMouseCapture
                    )?;
                    return Err(e);
                }
            }
        }
        Ok(crate::coordinator::Resolved::Other(port)) => Some(port),
        Err(e) => {
            disable_raw_mode()?;
            execute!(
                terminal.backend_mut(),
                LeaveAlternateScreen,
                DisableMouseCapture
            )?;
            eprintln!("meshfox tui: couldn't reach a worker for this canvas: {e}");
            return Err(e);
        }
    };

    spawn_signal_terminal_restore(embedded_worker);

    let result = match App::new(
        canvas_path,
        background_tx,
        initial_node.as_deref(),
        worker_port,
    )
    .await
    {
        Ok(mut app) => {
            // `crossterm::event::read()` is blocking, so reading happens on
            // its own OS thread — the main loop stays async and can
            // select! between keyboard/mouse input and a running block's
            // streamed output (see `app::App::on_output_line`). `paused`
            // is what makes a `tty` handoff (see `run_tty_handoff`) safe:
            // while it's set, this thread only ever calls the
            // non-consuming `poll()`, never `read()`, so it can't steal a
            // byte of input out from under the child process that's about
            // to inherit the real terminal — a blocked `read()` call can't
            // be cancelled once started, so staying out of it entirely
            // during a handoff is the only reliable way to avoid the race.
            let (input_tx, mut input_rx) = tokio::sync::mpsc::unbounded_channel::<Event>();
            let paused = Arc::new(AtomicBool::new(false));
            let reader_paused = Arc::clone(&paused);
            std::thread::spawn(move || loop {
                if reader_paused.load(Ordering::Acquire) {
                    std::thread::sleep(Duration::from_millis(50));
                    continue;
                }
                match crossterm::event::poll(Duration::from_millis(50)) {
                    Ok(true) => match crossterm::event::read() {
                        Ok(ev) => {
                            if input_tx.send(ev).is_err() {
                                break;
                            }
                        }
                        Err(_) => break,
                    },
                    Ok(false) => continue,
                    Err(_) => break,
                }
            });

            let (reload_tx, mut reload_rx) = tokio::sync::mpsc::unbounded_channel::<Reload>();
            let (external_run_tx, mut external_run_rx) =
                tokio::sync::mpsc::unbounded_channel::<ExternalMsg>();
            // `app.worker_port` (not the outer `worker_port` this function
            // resolved before constructing `App`) is the authoritative
            // answer — `App::new`'s own canvas-load fallback can still turn
            // a resolved port back into `None` if the very first HTTP call
            // against it failed (see its own doc comment), and that's
            // exactly the case this should also fall back to mtime-polling
            // for. No worker-reachable case for `external_run_tx` at all —
            // a passive "watch a run I didn't start" only makes sense
            // against a shared worker; fallback (no-worker) mode has no
            // such thing to discover, so `external_run_rx` just never
            // receives anything then.
            if let Some(port) = app.worker_port {
                spawn_worker_watcher(port, reload_tx, external_run_tx);
            }

            main_loop(
                &mut terminal,
                &mut app,
                &mut input_rx,
                &paused,
                &mut reload_rx,
                &mut background_rx,
                &mut external_run_rx,
            )
            .await
        }
        Err(e) => Err(e),
    };

    disable_raw_mode()?;
    execute!(
        terminal.backend_mut(),
        LeaveAlternateScreen,
        DisableMouseCapture
    )?;
    terminal.show_cursor()?;

    if embedded_worker {
        if let Some(port) = worker_port {
            if let Ok(services) = crate::worker_client::list_services(port).await {
                let results = futures_util::future::join_all(
                    services
                        .iter()
                        .map(|s| crate::worker_client::stop_service(port, &s.node_id, &s.block)),
                )
                .await;
                for error in results.into_iter().filter_map(Result::err) {
                    eprintln!("meshfox tui: service shutdown failed: {error}");
                }
            }
        }
    }
    result
}

/// Gives the terminal back (raw mode off, main screen, mouse capture off,
/// cursor shown) on an *external* `SIGTERM`/`SIGHUP`/`SIGINT` — a plain
/// `kill <pid>`, a closing terminal — which the in-app `q` path (the
/// restore at the end of [`run`]) never sees. Without it the process just
/// died with the terminal still in the alternate screen, unusable until
/// `reset`. (Ctrl-C typed *inside* the TUI is never a signal: raw mode
/// hands it over as an ordinary key.)
///
/// Stopping what this session started is the worker's job, and who does it
/// depends on `embedded_worker`:
/// - `true`: this process *is* the worker, and its own shutdown handler
///   (`meshfox_server`'s `spawn_shutdown_signal_handler`, listening for the
///   same signals) stops every service/run/tty and then `exit`s ~200ms
///   later. This handler only has to restore the terminal *before* that
///   `exit` — it does so immediately, so it always wins the race — and
///   lets the embedded worker finish its configured shutdown grace period.
/// - `false`: the worker belongs to someone else and outlives this TUI
///   (its services are not ours to stop), so restoring and exiting is all
///   there is to do.
fn spawn_signal_terminal_restore(embedded_worker: bool) {
    use tokio::signal::unix::{signal, SignalKind};
    tokio::spawn(async move {
        let (Ok(mut term), Ok(mut hup), Ok(mut int)) = (
            signal(SignalKind::terminate()),
            signal(SignalKind::hangup()),
            signal(SignalKind::interrupt()),
        ) else {
            return;
        };
        // Shell convention: 128 + signal number.
        let code = tokio::select! {
            _ = term.recv() => 143,
            _ = hup.recv() => 129,
            _ = int.recv() => 130,
        };
        restore_terminal_best_effort();
        if embedded_worker {
            // The embedded worker owns shutdown and exits after its
            // services have completed their configured grace periods.
            std::future::pending::<()>().await;
        }
        std::process::exit(code);
    });
}

/// The terminal half of [`run`]'s own exit path, with every error ignored:
/// this runs from a signal handler, possibly with the terminal already gone
/// (`SIGHUP`), where there's nobody left to report a failure to.
fn restore_terminal_best_effort() {
    crate::terminal_status::clear();
    let _ = disable_raw_mode();
    let _ = execute!(
        io::stdout(),
        LeaveAlternateScreen,
        DisableMouseCapture,
        crossterm::cursor::Show
    );
}

/// What the worker's watcher hands the main loop on a `Changed`: the
/// canvas's raw text plus the worker's include-resolved document (`None`
/// when the worker couldn't produce it).
type Reload = (String, Option<meshfox_core::Canvas>);

/// Consumes `worker_client::watch`'s change notifications, re-fetching
/// `GET /api/canvas/raw` and the include-resolved `GET /api/canvas` on each
/// one and pushing them through `reload_tx` (`App::on_external_change`
/// drops it if nothing on screen would change, e.g. this process's own
/// write echoed back). Also reacts to `WatchEvent::RunStarted` —
/// see `spawn_run_subscriber`.
fn spawn_worker_watcher(
    port: u16,
    reload_tx: tokio::sync::mpsc::UnboundedSender<Reload>,
    external_run_tx: tokio::sync::mpsc::UnboundedSender<ExternalMsg>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        use crate::worker_client::WatchEvent;
        let mut changes = crate::worker_client::watch(port);
        // After `watch` is up, so a run starting in the gap is announced
        // rather than missed (at worst both paths see it — harmless).
        reconcile_runs(port, &external_run_tx).await;
        while let Some(event) = changes.recv().await {
            match event {
                WatchEvent::Changed => {
                    let Ok(contents) = crate::worker_client::get_canvas_raw(port).await else {
                        continue;
                    };
                    let display = crate::worker_client::get_canvas(port).await.ok();
                    if reload_tx.send((contents, display)).is_err() {
                        return;
                    }
                }
                WatchEvent::RunStarted { node_id, block } => {
                    spawn_run_subscriber(port, node_id, block, None, external_run_tx.clone());
                }
                WatchEvent::ImagesChanged => {
                    if external_run_tx.send(ExternalMsg::ImagesChanged).is_err() {
                        return;
                    }
                }
                WatchEvent::RunsChanged => {
                    if external_run_tx.send(ExternalMsg::RunsChanged).is_err() {
                        return;
                    }
                }
                WatchEvent::FormReset {
                    node_id,
                    block,
                    respect_keep,
                } => {
                    if external_run_tx
                        .send(ExternalMsg::FormReset {
                            node_id,
                            block,
                            respect_keep,
                        })
                        .is_err()
                    {
                        return;
                    }
                }
                WatchEvent::FormAwaited { node_id, block } => {
                    if external_run_tx
                        .send(ExternalMsg::FormAwaited { node_id, block })
                        .is_err()
                    {
                        return;
                    }
                }
                WatchEvent::FormResolved { node_id, block } => {
                    if external_run_tx
                        .send(ExternalMsg::FormResolved { node_id, block })
                        .is_err()
                    {
                        return;
                    }
                }
                WatchEvent::TtyStarted { node_id, block } => {
                    if external_run_tx
                        .send(ExternalMsg::TtyStarted { node_id, block })
                        .is_err()
                    {
                        return;
                    }
                }
            }
        }
    })
}

/// What the worker watcher tells the main loop.
enum ExternalMsg {
    ImagesChanged,
    /// An incremental update for a run this session never started.
    Run(ExternalRunUpdate),
    RunResult {
        node_id: String,
        block: String,
        result: crate::worker_client::RunResult,
    },
    /// Some run started or ended somewhere (another frontend, a terminal
    /// session): the worker's `GET /api/runs` has changed, refetch it.
    RunsChanged,
    /// A terminal session started in the worker (see
    /// `WatchEvent::TtyStarted`).
    TtyStarted {
        node_id: String,
        block: String,
    },
    /// A form's fields were reset in the worker (see
    /// `WatchEvent::FormReset`).
    FormReset {
        node_id: String,
        block: String,
        respect_keep: bool,
    },
    /// A run is parked on this form (see `WatchEvent::FormAwaited`).
    FormAwaited {
        node_id: String,
        block: String,
    },
    /// That form was sent or cancelled.
    FormResolved {
        node_id: String,
        block: String,
    },
}

/// One incremental update for a run this TUI session never itself started
/// — see `App::on_external_run_event`, which this feeds.
struct ExternalRunUpdate {
    subscription_id: u64,
    node_id: String,
    block: String,
    event: crate::worker_client::SubscribeEvent,
    /// `Some` for a finished run found at startup (`reconcile_runs`) — its
    /// real duration, which the replay itself can't measure. See
    /// `App::on_reconciled_run_event`.
    known_duration_ms: Option<u64>,
}

/// Reacts to one `WatchEvent::RunStarted` by opening a passive
/// `worker_client::subscribe_run` connection for that exact address and
/// forwarding every event it yields through `tx` — the TUI counterpart to
/// the web UI's own `watchAutorunBlock`. A short-lived task per run
/// (`subscribe_run`'s own channel closes once the run's terminal event
/// arrives, or immediately if the address turns out not to exist — a
/// harmless no-op either way, same as the web UI's own best-effort
/// `.catch()` on this call), not a long-lived one — nothing here needs
/// deduping against an already-in-flight subscription for the same address
/// (an unlikely double `RunStarted` just means two connections briefly
/// agreeing on the same data).
fn spawn_run_subscriber(
    port: u16,
    node_id: String,
    block: String,
    known_duration_ms: Option<u64>,
    tx: tokio::sync::mpsc::UnboundedSender<ExternalMsg>,
) {
    static NEXT_SUBSCRIPTION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let subscription_id = NEXT_SUBSCRIPTION.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    tokio::spawn(async move {
        let mut events = crate::worker_client::subscribe_run(port, node_id.clone(), block.clone());
        while let Some(event) = events.recv().await {
            let update = ExternalRunUpdate {
                subscription_id,
                node_id: node_id.clone(),
                block: block.clone(),
                event,
                known_duration_ms,
            };
            if tx.send(ExternalMsg::Run(update)).is_err() {
                return;
            }
        }
    });
}

/// Once, at startup: every plain block the worker has a run for — one still
/// in flight, or the latest *current* finished one (from the worker's
/// session database, so also after the worker was restarted; a run the
/// document has since outgrown isn't offered, see `GET /api/runs`) — gets
/// the same passive subscription a `WatchEvent::RunStarted` would open, which
/// replays its output into the Document pane. The counterpart of the web
/// UI's reconcile-on-load effect. Best-effort: a worker that can't list its
/// runs just means an empty start, as before.
async fn reconcile_runs(port: u16, tx: &tokio::sync::mpsc::UnboundedSender<ExternalMsg>) {
    let Ok(runs) = crate::worker_client::list_active_runs(port).await else {
        return;
    };
    for run in runs.into_iter().filter(|r| r.kind == "plain") {
        // For a finished run `uptime_ms` is its duration (see the server's
        // `get_active_runs`); for a running one it's the time so far, which
        // the live stream's own terminal event will measure itself.
        let known = (run.status != "running").then_some(run.uptime_ms);
        if known.is_some() {
            let tx = tx.clone();
            tokio::spawn(async move {
                if let Ok(result) = crate::worker_client::finished_run_result(
                    port,
                    &run.node_id,
                    &run.block,
                    run.history_id,
                )
                .await
                {
                    let _ = tx.send(ExternalMsg::RunResult {
                        node_id: run.node_id,
                        block: run.block,
                        result,
                    });
                }
            });
        } else {
            spawn_run_subscriber(port, run.node_id, run.block, None, tx.clone());
        }
    }
}

/// Input that only moves a scroll position, so a burst of it can be applied
/// together and drawn once: wheel events and a held Up/Down/PageUp/PageDown.
fn is_wheel(ev: &Event) -> bool {
    use crossterm::event::MouseEventKind::{ScrollDown, ScrollLeft, ScrollRight, ScrollUp};
    use crossterm::event::{KeyCode, KeyModifiers};
    match ev {
        Event::Mouse(m) => matches!(m.kind, ScrollUp | ScrollDown | ScrollLeft | ScrollRight),
        Event::Key(k) => {
            k.kind == KeyEventKind::Press
                && k.modifiers == KeyModifiers::NONE
                && matches!(
                    k.code,
                    KeyCode::Up | KeyCode::Down | KeyCode::PageUp | KeyCode::PageDown
                )
        }
        _ => false,
    }
}

async fn handle_input(app: &mut App, ev: Event) {
    match ev {
        Event::Key(key) if key.kind == KeyEventKind::Press => app.on_key(key).await,
        Event::Mouse(mouse) => app.on_mouse(mouse).await,
        _ => {}
    }
}

async fn main_loop(
    terminal: &mut Terminal<PositionedBackend<io::Stdout>>,
    app: &mut App,
    input_rx: &mut tokio::sync::mpsc::UnboundedReceiver<Event>,
    input_paused: &Arc<AtomicBool>,
    reload_rx: &mut tokio::sync::mpsc::UnboundedReceiver<Reload>,
    background_rx: &mut tokio::sync::mpsc::UnboundedReceiver<BackgroundMsg>,
    external_run_rx: &mut tokio::sync::mpsc::UnboundedReceiver<ExternalMsg>,
) -> io::Result<()> {
    let mut status = terminal_status::CanvasStatus::default();
    // Establish the historical baseline before observing live changes.
    app.refresh_services().await;
    app.refresh_block_runs().await;
    let mut worker_tick = tokio::time::interval(Duration::from_secs(3));
    worker_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    // A persistent interval, not a `sleep` built per loop pass: any other
    // wakeup (the 120ms spinner tick while a service is running) would reset
    // a fresh sleep before it ever fired, and the services view's log would
    // never refresh after its first fetch.
    let mut service_log_tick = tokio::time::interval(Duration::from_secs(1));
    service_log_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut image_redraw = image_render::ImageRedrawState::default();
    // The first non-scroll event met while coalescing wheel events: handled
    // on the next pass, after the frame that shows the scrolling.
    let mut stashed: Option<Event> = None;
    loop {
        status.update(app);
        image_redraw.draw(terminal, |f| ui::render(f, app))?;
        if app.should_quit {
            return Ok(());
        }

        if let Some(text) = app.pending_copy_text.take() {
            show_copy_text(terminal, input_paused, &text).await?;
            if let Some(selection) = &mut app.text_selection {
                selection.flash_copy(std::time::Instant::now());
            }
            continue;
        }

        // A run just ended (or the TUI just started): pick up the worker's
        // record of it now, then redraw, instead of waiting for the tick.
        if app.refresh_runs_soon {
            app.request_worker_refresh();
        }

        if let Some(pending) = app.pending_http_tty_attach.take() {
            run_http_tty_attach_handoff(
                terminal,
                input_paused,
                input_rx,
                pending.socket,
                &pending.block_name,
                pending.autoclose,
            )
            .await?;
            continue;
        }

        if let Some(pending) = app.pending_child_canvas.take() {
            let result = run_child_canvas_handoff(
                terminal,
                input_paused,
                input_rx,
                pending,
                app.picker.clone(),
            )
            .await;
            if let Err(e) = result {
                app.status_meta.error(
                    "open",
                    &mut app.status,
                    format!("failed to open canvas: {e}"),
                );
            }
            app.refresh_services().await;
            app.refresh_block_runs().await;
            continue;
        }

        if let Some(pending) = app.pending_open_tty.take() {
            let message =
                hand_terminal_over(terminal, input_paused, open_file::run_tty(pending.argv))
                    .await?;
            app.status_meta.notice("open", &mut app.status, message);
            continue;
        }

        if let Some(pending) = app.pending_external_editor.take() {
            let outcome =
                run_external_editor_handoff(terminal, input_paused, pending.request).await?;
            app.finish_external_edit(outcome, pending.close_on_cancel)
                .await;
            continue;
        }

        let has_http_run = app.run.as_ref().is_some_and(|r| r.http_rx.is_some());
        // Polls `GET /api/services` (`App::refresh_services`) on the same
        // ~3s cadence the web UI's own service panel already uses,
        // unconditionally whenever a worker is reachable — the whole point
        // is finding out about services this process never itself spawned.
        let worker_reachable = app.worker_port.is_some();
        // While the services view is actually open in worker mode, also
        // keep the selected entry's own log fresh — see `service_log`'s own
        // doc comment for why this can't just be read at render time.
        let services_view_open_on_worker = worker_reachable && app.services_view.is_some();
        // Only scheduled while the console is actually expanded — once
        // `console_tick` re-collapses it (or it was never expanded this
        // session), this branch simply isn't in the `select!` at all —
        // a true no-op, no wakeups at all, while there's nothing to redraw.
        let console_pending_collapse = app.console_pending_collapse();
        // Keeps `ui::render_tree`'s running-spinner badge animating at a
        // steady rate regardless of whatever else is (or isn't) causing a
        // redraw — see `App::spinner_tick`'s own doc comment for why this
        // exists at all (a redraw's own real-world timing is too irregular
        // to derive a smooth frame from directly). 120ms keeps the
        // 10-frame cycle a little over a second per rotation, and is cheap
        // enough to run for however long a run takes.
        let spinner_active = app.spinner_active();
        let copy_flash_until = app.text_selection.as_ref().and_then(|s| s.copy_flash_until);
        let status_deadline = app.status_deadline();
        if let Some(ev) = stashed.take() {
            handle_input(app, ev).await;
            continue;
        }
        let now = std::time::Instant::now();
        let settle_deadline = app.scroll_images.settle_deadline().filter(|t| *t > now);
        let warm_pending = app.scroll_images.warm_pending();
        tokio::select! {
            _ = tokio::time::sleep_until(tokio::time::Instant::from_std(settle_deadline.unwrap_or(now))), if settle_deadline.is_some() => {
                app.scroll_images.settle(std::time::Instant::now());
            }
            _ = tokio::time::sleep(Duration::from_millis(1)), if warm_pending => {
                app.warm_scroll_images();
            }
            _ = tokio::time::sleep_until(tokio::time::Instant::from_std(status_deadline.unwrap_or_else(std::time::Instant::now))), if status_deadline.is_some() => {
                app.expire_status();
            }
            _ = tokio::time::sleep_until(tokio::time::Instant::from_std(copy_flash_until.unwrap_or_else(std::time::Instant::now))), if copy_flash_until.is_some() => {
                if let Some(selection)=&mut app.text_selection {selection.copy_flash_until=None;}
            }
            maybe_ev = input_rx.recv() => {
                let Some(ev) = maybe_ev else { return Ok(()) };
                let scrolled = is_wheel(&ev);
                handle_input(app, ev).await;
                // A burst of wheel events is applied together and drawn once:
                // drawing between them only to throw the frame away is what
                // made scrolling over images lag behind the wheel.
                if scrolled {
                    loop {
                        match input_rx.try_recv() {
                            Ok(next) if is_wheel(&next) => handle_input(app, next).await,
                            Ok(next) => {
                                stashed = Some(next);
                                break;
                            }
                            Err(_) => break,
                        }
                    }
                }
            }
            event = async {
                app.run.as_mut().unwrap().http_rx.as_mut().unwrap().recv().await
            }, if has_http_run => {
                app.on_run_event(event).await;
            }
            Some((content, display)) = reload_rx.recv() => {
                app.on_external_change(content, display);
            }
            Some(msg) = background_rx.recv() => {
                app.on_slow_background_msg(msg).await;
            }
            Some(msg) = external_run_rx.recv() => match msg {
                ExternalMsg::RunResult { node_id, block, result } => {
                    app.on_finished_run_result(BlockAddr::new(node_id, block), result);
                }
                ExternalMsg::Run(update) => app.on_subscribed_run_event(
                    update.subscription_id,
                    BlockAddr::new(update.node_id, update.block),
                    update.event,
                    update.known_duration_ms,
                ),
                ExternalMsg::ImagesChanged => app.invalidate_images(),
                ExternalMsg::RunsChanged => app.refresh_runs_soon = true,
                ExternalMsg::TtyStarted { node_id, block } => {
                    app.on_tty_started(node_id, block).await
                }
                ExternalMsg::FormReset {
                    node_id,
                    block,
                    respect_keep,
                } => app.on_form_reset(&node_id, &block, respect_keep),
                ExternalMsg::FormAwaited { node_id, block } => {
                    app.on_form_awaited(&node_id, &block)
                }
                ExternalMsg::FormResolved { node_id, block } => {
                    app.on_form_resolved(&node_id, &block)
                }
            },
            // A table that is still importing (or hasn't answered yet) is
            // polled faster than the general tick below.
            _ = tokio::time::sleep(std::time::Duration::from_millis(700)), if app.tables_want_fast_poll() => {
                app.poll_tables();
            }
            _ = worker_tick.tick(), if worker_reachable => {
                app.poll_tables();
                app.request_worker_refresh();
            }
            _ = service_log_tick.tick(), if services_view_open_on_worker => {
                if let Some(view) = &app.services_view {
                    let keys = app.sorted_service_keys();
                    if let Some((node_id, block)) = keys.get(view.selected.min(keys.len().saturating_sub(1))).cloned() {
                        app.refresh_service_log(&node_id, &block).await;
                    }
                }
            }
            _ = tokio::time::sleep(std::time::Duration::from_millis(500)), if console_pending_collapse => {
                app.console_tick();
            }
            _ = tokio::time::sleep(std::time::Duration::from_millis(120)), if spinner_active => {
                app.advance_spinner();
            }
        }
    }
}

/// Enter a nested API client using the worker selected by the open API.
/// The parent App and its subscriptions remain alive for return with `q`.
async fn run_child_canvas_handoff(
    terminal: &mut Terminal<PositionedBackend<io::Stdout>>,
    input_paused: &Arc<AtomicBool>,
    input_rx: &mut tokio::sync::mpsc::UnboundedReceiver<Event>,
    pending: app::PendingChildCanvas,
    picker: ratatui_image::picker::Picker,
) -> io::Result<()> {
    let (background_tx, mut background_rx) = tokio::sync::mpsc::unbounded_channel();
    let mut child = App::new_with_picker(
        pending.path,
        background_tx,
        pending.node.as_deref(),
        Some(pending.port),
        picker,
    )
    .await?;
    let (reload_tx, mut reload_rx) = tokio::sync::mpsc::unbounded_channel();
    let (external_tx, mut external_rx) = tokio::sync::mpsc::unbounded_channel();
    let watcher = spawn_worker_watcher(pending.port, reload_tx, external_tx);
    // Box the recursive navigation so arbitrarily nested canvases have a
    // finite future size. All input stays on the existing reader thread.
    let result = Box::pin(main_loop(
        terminal,
        &mut child,
        input_rx,
        input_paused,
        &mut reload_rx,
        &mut background_rx,
        &mut external_rx,
    ))
    .await;
    watcher.abort();
    terminal.clear()?;
    result
}

/// Print to the terminal's ordinary screen/scrollback with mouse reporting
/// disabled, then suspend until Enter/Esc. No redraw can disturb selection.
async fn show_copy_text(
    terminal: &mut Terminal<PositionedBackend<io::Stdout>>,
    input_paused: &Arc<AtomicBool>,
    text: &str,
) -> io::Result<()> {
    hand_terminal_over(terminal, input_paused, async {
        use std::io::Write;
        enable_raw_mode()?;
        {
            let mut out = io::stdout().lock();
            write!(
                out,
                "\r\n── Copy text · select with your terminal ──\r\n\r\n"
            )?;
            // Text can contain literal control characters in a code fence.
            // Never let plain-copy output execute terminal escape sequences.
            for c in text.chars() {
                match c {
                    '\n' => write!(out, "\r\n")?,
                    '\t' => write!(out, "\t")?,
                    c if !c.is_control() => write!(out, "{c}")?,
                    _ => {}
                }
            }
            write!(out, "\r\n\r\n── Enter / Esc: return to TUI ──\r\n")?;
            out.flush()?;
        }
        tokio::task::spawn_blocking(|| -> io::Result<()> {
            loop {
                if let Event::Key(key) = crossterm::event::read()? {
                    if key.kind == KeyEventKind::Press
                        && matches!(
                            key.code,
                            crossterm::event::KeyCode::Enter | crossterm::event::KeyCode::Esc
                        )
                    {
                        return Ok(());
                    }
                }
            }
        })
        .await
        .map_err(io::Error::other)?
    })
    .await?
}

/// Hands the real terminal to the user's editor and takes it back. Raw mode
/// is left too — unlike the tty relays below, the editor sets up its own.
/// `input_paused` keeps the crossterm reader thread off stdin meanwhile.
async fn run_external_editor_handoff(
    terminal: &mut Terminal<PositionedBackend<io::Stdout>>,
    input_paused: &Arc<AtomicBool>,
    request: external_editor::Request,
) -> io::Result<external_editor::Outcome> {
    hand_terminal_over(terminal, input_paused, external_editor::run(request)).await
}

/// Leaves raw mode and the alternate screen for the duration of `program`,
/// which owns the terminal meanwhile, then takes everything back. The common
/// part of the editor and `[tui.open]` handoffs.
async fn hand_terminal_over<T>(
    terminal: &mut Terminal<PositionedBackend<io::Stdout>>,
    input_paused: &Arc<AtomicBool>,
    program: impl std::future::Future<Output = T>,
) -> io::Result<T> {
    input_paused.store(true, Ordering::Release);
    tokio::time::sleep(Duration::from_millis(80)).await;

    disable_raw_mode()?;
    execute!(
        terminal.backend_mut(),
        LeaveAlternateScreen,
        DisableMouseCapture
    )?;
    let outcome = program.await;

    enable_raw_mode()?;
    #[cfg(unix)]
    flush_pending_stdin();
    execute!(
        terminal.backend_mut(),
        EnterAlternateScreen,
        EnableMouseCapture
    )?;
    // Not `terminal.clear()`: that asks the terminal for the cursor position
    // and fails when the answer is slow or missing. A `resize` to the
    // current size also wipes the screen and forces a full redraw.
    let size = terminal.size()?;
    terminal.resize(ratatui::layout::Rect::from(size))?;

    input_paused.store(false, Ordering::Release);
    Ok(outcome)
}

/// Joins an existing tty session, then displays its actual final outcome.
/// The step’s own autoclose flag controls the pause before returning.
async fn run_http_tty_attach_handoff(
    terminal: &mut Terminal<PositionedBackend<io::Stdout>>,
    input_paused: &Arc<AtomicBool>,
    input_rx: &mut tokio::sync::mpsc::UnboundedReceiver<Event>,
    mut socket: crate::worker_client::TtySocket,
    block_name: &str,
    autoclose: bool,
) -> io::Result<()> {
    use std::io::Write;

    input_paused.store(true, Ordering::Release);
    tokio::time::sleep(Duration::from_millis(80)).await;

    execute!(
        terminal.backend_mut(),
        LeaveAlternateScreen,
        DisableMouseCapture
    )?;
    crate::run_output::banner(
        &format!("attached to {block_name} · Ctrl-] to return to canvas (keeps running)"),
        "\r\n",
    );
    io::stdout().flush()?;

    let outcome = bridge_http_tty_attach(&mut socket).await;
    let _ = futures_util::SinkExt::close(&mut socket).await;

    if outcome != TtyEnd::Detached && (!autoclose || !matches!(outcome, TtyEnd::Exited(_))) {
        print!(
            "\r\n({} — press any key to return to the canvas)\r\n",
            outcome.label()
        );
        io::stdout().flush()?;
        input_paused.store(false, Ordering::Release);
        let _ = input_rx.recv().await;
        input_paused.store(true, Ordering::Release);
    }

    execute!(
        terminal.backend_mut(),
        EnterAlternateScreen,
        EnableMouseCapture
    )?;
    // Restore the canvas without querying the cursor position: a detached
    // terminal may leave modes that make that query fail or time out.
    let size = terminal.size()?;
    terminal.resize(ratatui::layout::Rect::from(size))?;

    input_paused.store(false, Ordering::Release);
    Ok(())
}

/// Discards whatever's currently sitting unread in the real terminal's own
/// input buffer — `POSIX`'s standard `tcflush(fd, TCIFLUSH)`, the same
/// mechanism a shell or `ssh` already uses before handing a fd to a new
/// interactive program, for the same reason: without it, keystrokes typed
/// while nothing was reading stdin land on whatever starts reading it next
/// as an unexpected burst, not as if freshly typed. See `bridge_http_tty_with_chain_id`'s
/// own call site for exactly which window this closes.
#[cfg(unix)]
fn flush_pending_stdin() {
    use std::os::unix::io::AsRawFd;
    let fd = std::io::stdin().as_raw_fd();
    unsafe {
        libc::tcflush(fd, libc::TCIFLUSH);
    }
}

/// `Write::write_all` to real stdout, but treating `WouldBlock` as
/// "retry shortly" rather than a fatal error — belt-and-braces alongside
/// `stdin_has_input_within` actually fixing the root cause (see its own
/// doc comment): stdin's read-side is no longer put in non-blocking mode
/// at all, so stdout sharing that same open file description should never
/// see `EWOULDBLOCK` from *this* process's own doing any more, but nothing
/// stops some other program sharing this controlling terminal from having
/// left it that way, or a future change here from reintroducing the same
/// mistake — treating a transient full pty buffer as fatal cost real users
/// a crashed interactive session for no good reason.
fn write_all_retrying(stdout: &mut std::io::Stdout, mut bytes: &[u8]) -> io::Result<()> {
    use std::io::Write;
    while !bytes.is_empty() {
        match stdout.write(bytes) {
            Ok(0) => {
                return Err(io::Error::new(
                    io::ErrorKind::WriteZero,
                    "stdout wrote 0 bytes",
                ))
            }
            Ok(n) => bytes = &bytes[n..],
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(e) => return Err(e),
        }
    }
    stdout.flush()
}

/// Blocks for up to 20ms waiting for real stdin to have a byte ready,
/// via `poll(2)` — `spawn_raw_stdin_reader`'s way of checking `stop`
/// periodically without ever touching the fd's own blocking mode. An
/// earlier version instead flipped stdin non-blocking (`fcntl`,
/// `O_NONBLOCK`) so a plain `read()` would return promptly either way —
/// which turned out to be a real bug, not just an implementation detail:
/// `O_NONBLOCK` is a property of the underlying *open file description*,
/// not the file descriptor, and a terminal's stdin/stdout/stderr are
/// ordinarily all `dup()`ed from that same one description. Flipping
/// stdin non-blocking silently made stdout non-blocking too — so a large
/// screen redraw (a real interactive program's own, e.g. a table-viewer
/// repainting many rows at once) could hit a momentarily-full pty output
/// buffer and get back `EWOULDBLOCK` on an ordinary write, which
/// `bridge_http_tty_with_chain_id` had no reason to treat as anything but fatal. `poll`
/// only checks readiness; it never mutates any flag any other fd could be
/// sharing.
#[cfg(unix)]
fn stdin_has_input_within(timeout: Duration) -> bool {
    use std::os::unix::io::AsRawFd;
    let fd = std::io::stdin().as_raw_fd();
    let mut pfd = libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    let ready = unsafe { libc::poll(&mut pfd, 1, timeout.as_millis() as libc::c_int) };
    ready > 0 && pfd.revents & libc::POLLIN != 0
}

/// Reads raw bytes straight off real stdin onto its own OS thread, forwarded
/// on the returned channel, until `stop` is set — the worker-routed tty
/// bridge's counterpart to `Stdio::inherit()`'s zero-copy fd handoff (see
/// `bridge_http_tty_with_chain_id`). Deliberately *not* the ordinary crossterm event
/// reader (`run`'s own background thread): a real interactive session (a
/// shell, `vim`, ...) needs the exact bytes typed — arrow-key escape
/// sequences, a literal Ctrl-C byte, everything — relayed to the remote
/// pty verbatim, not parsed into `crossterm::event::Event`s and lost.
/// Checks readiness with `stdin_has_input_within` before each `read()`
/// call (which stdin's own normal blocking mode, left untouched, then
/// guarantees won't actually block) purely so this thread can notice
/// `stop` roughly every 20ms and exit instead of being leaked. Returns the
/// `JoinHandle` alongside the channel — `bridge_http_tty_with_chain_id` joins it before
/// returning (see its own call site's doc comment for why that matters,
/// not just tidiness).
fn spawn_raw_stdin_reader(
    stop: Arc<AtomicBool>,
) -> (
    tokio::sync::mpsc::UnboundedReceiver<Vec<u8>>,
    std::thread::JoinHandle<()>,
) {
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let handle = std::thread::spawn(move || {
        use std::io::Read;
        let mut stdin = std::io::stdin();
        let mut buf = [0u8; 4096];
        loop {
            if stop.load(Ordering::Acquire) {
                break;
            }
            #[cfg(unix)]
            if !stdin_has_input_within(Duration::from_millis(20)) {
                continue;
            }
            match stdin.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    if tx.send(buf[..n].to_vec()).is_err() {
                        break;
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(_) => break,
            }
        }
    });
    (rx, handle)
}

/// Terminal outcome shared by the CLI transcript and TUI step viewer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TtyEnd {
    Exited(i32),
    Killed,
    Detached,
    Disconnected,
    Error,
}

impl TtyEnd {
    pub(crate) fn exit_code(self) -> i32 {
        match self {
            Self::Exited(code) => code,
            _ => -1,
        }
    }

    fn label(self) -> String {
        match self {
            Self::Exited(0) => "Completed · exit 0".into(),
            Self::Exited(code) => format!("Failed · exit {code}"),
            Self::Killed => "Killed".into(),
            Self::Detached => "Detached · session keeps running".into(),
            Self::Disconnected => "Connection lost · result unknown".into(),
            Self::Error => "Run failed · see error above".into(),
        }
    }
}

enum TtyPreludeOutcome {
    Continue,
    EnterPty,
    Done(TtyEnd),
}

fn print_tty_transcript_event(event: crate::worker_client::RunEvent) -> TtyPreludeOutcome {
    use crate::worker_client::RunEvent;
    match event {
        RunEvent::TtyStart { block, .. } => {
            crate::terminal_status::running(&block);
            TtyPreludeOutcome::EnterPty
        }
        RunEvent::Started { .. }
        | RunEvent::ServiceStarted { .. }
        | RunEvent::FormAnswered { .. } => TtyPreludeOutcome::Continue,
        RunEvent::AwaitingForm { node_id, block, .. } => {
            print!("waiting for form {node_id}/{block} — send it from another client\r\n");
            TtyPreludeOutcome::Continue
        }
        RunEvent::StepStart { node_id, block } => {
            crate::terminal_status::running(&block);
            crate::run_output::banner(&format!("{node_id}/{block}"), "\r\n");
            TtyPreludeOutcome::Continue
        }
        RunEvent::StepSkipped { node_id, block, .. } => {
            crate::run_output::banner(
                &format!("{node_id}/{block} (skipped, already fresh this session)"),
                "\r\n",
            );
            TtyPreludeOutcome::Continue
        }
        RunEvent::Output { text, .. } => {
            print!("{text}\r\n");
            TtyPreludeOutcome::Continue
        }
        RunEvent::StepEnd {
            exit_code,
            duration_ms,
            ..
        } => {
            crate::run_output::step_end(exit_code, duration_ms, "\r\n");
            TtyPreludeOutcome::Continue
        }
        RunEvent::Killed { .. } => TtyPreludeOutcome::Done(TtyEnd::Killed),
        RunEvent::Error { message } => {
            print!("{message}\r\n");
            TtyPreludeOutcome::Done(TtyEnd::Error)
        }
        // `/api/run/tty` still reports a conflict as a pre-upgrade `409`
        // (`TtyConnectError::Conflict`), not a streamed event — this arm
        // exists only for exhaustiveness against the shared `RunEvent`
        // enum and should never actually be reached here.
        RunEvent::LockConflict {
            node_id,
            block,
            owner_pid,
            owner_desc,
        } => {
            print!("{node_id:?}/{block:?} is locked by pid {owner_pid} ({owner_desc})\r\n");
            TtyPreludeOutcome::Done(TtyEnd::Error)
        }
        RunEvent::Done { exit_code } => TtyPreludeOutcome::Done(TtyEnd::Exited(exit_code)),
    }
}

/// The actual byte relay for a connected `/api/run/tty` socket — binary
/// frames each direction are raw pty bytes (real stdin -> socket, socket ->
/// real stdout); text frames from the server are `RunEvent`s, printed as a
/// plain transcript (`print_tty_transcript_event`) until one reports either
/// the run's own end or that the interactive step itself is starting. Also
/// watches the real terminal's own size every 300ms (simpler and portable
/// than a `SIGWINCH` handler, and plenty responsive for a size that only
/// ever changes on an explicit user resize) and sends a
/// `{"cols":..,"rows":..}` text frame whenever it changes — the only thing
/// a text frame ever means client-to-server once `TtyStart` has arrived
/// (see `TtySocket`'s own doc comment).
///
/// `pub(crate)`, not private — `crate::main`'s own `run_via_worker` reuses
/// this verbatim for `meshfox run`'s worker-routed `tty` handling. Nothing
/// in here or in what it calls touches this TUI's own `Terminal`/alt-screen
/// state at all (that's all in this module's *caller*,
/// the TUI handoff, which a plain `run` invocation has no
/// equivalent of — it's never in an alt screen to begin with, just needs
/// its own raw-mode enable/disable around this call).
/// CLI runs retain the journal identity for their final elapsed-time summary.
pub(crate) async fn bridge_http_tty_with_chain_id(
    socket: &mut crate::worker_client::TtySocket,
    chain_id: &mut Option<i64>,
) -> TtyEnd {
    use tokio_tungstenite::tungstenite::Message;

    // Pre-tty phase: a `tty`-touching chain can (and typically does) run
    // ordinary deps first; the tty step need not be the last one —
    // this reads and prints only that transcript, deliberately *not yet*
    // touching real stdin at all. Starting the raw stdin reader here too
    // (as an earlier version of this function did) meant every keystroke
    // typed during this window — or, worse, whatever was already sitting
    // unconsumed in the terminal's own input queue the instant this
    // connection opened — got forwarded as a binary WS frame immediately,
    // with nothing server-side reading it yet (a plain step's own loop
    // never polls the socket for input). Those bytes don't vanish: they
    // sit in the OS's TCP receive buffer until the pty step's own
    // `socket.recv()` loop starts polling, then land on it all at once, as
    // if just typed — which is exactly the "opens fine most of the time,
    // but sometimes the interactive program gets flooded with garbage the
    // instant it starts and crashes" bug this restructuring fixes.
    loop {
        match crate::worker_client::ws_next(socket).await {
            crate::worker_client::WsNext::Frame(Message::Text(text)) => {
                let Ok(event) = serde_json::from_str::<crate::worker_client::RunEvent>(&text)
                else {
                    continue;
                };
                if let crate::worker_client::RunEvent::Started { chain_id: id, .. } = &event {
                    *chain_id = *id;
                }
                match print_tty_transcript_event(event) {
                    TtyPreludeOutcome::Continue => {}
                    TtyPreludeOutcome::EnterPty => break,
                    TtyPreludeOutcome::Done(exit_code) => return exit_code,
                }
            }
            // A binary frame has no meaning before `TtyStart` — nothing
            // should send one this early, but ignoring rather than
            // erroring costs nothing.
            crate::worker_client::WsNext::Frame(Message::Binary(_)) => {}
            crate::worker_client::WsNext::Frame(Message::Close(_))
            | crate::worker_client::WsNext::Closed => return TtyEnd::Disconnected,
            crate::worker_client::WsNext::Silent => {
                eprintln!("meshfox: the worker stopped responding");
                return TtyEnd::Disconnected;
            }
            crate::worker_client::WsNext::Frame(_) => {}
        }
    }

    bridge_tty_pty_phase(socket, false).await
}

/// The actual interactive byte relay, shared by `bridge_http_tty_with_chain_id` (once its
/// own pre-tty transcript phase reaches `TtyStart`) and
/// `bridge_http_tty_attach` (which has no pre-tty phase to begin with — an
/// attach connection is already mid-session the instant it opens, see that
/// function's own doc comment): binary frames each direction are raw pty
/// bytes (real stdin -> socket, socket -> real stdout); a text frame from
/// the server is a `RunEvent`, printed as a plain transcript
/// (`print_tty_transcript_event`) — meaningful for a `tty_connect`ed
/// socket and for an attach viewer's final `Done` or `Killed` event.
/// Also watches the real terminal's own size every 300ms (simpler and
/// portable than a `SIGWINCH` handler, and plenty responsive for a size
/// that only ever changes on an explicit user resize) and sends a
/// `{"cols":..,"rows":..}` text frame whenever it changes — the only thing
/// a text frame ever means client-to-server on either kind of connection.
async fn bridge_tty_pty_phase(
    socket: &mut crate::worker_client::TtySocket,
    allow_detach: bool,
) -> TtyEnd {
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::Message;

    // Pty phase: only from here does real stdin get read/forwarded at all.
    // The kernel's own tty input buffer, though, has been silently piling
    // up this whole time regardless — `input_paused` (set before this
    // function is ever reached, see `run_http_tty_attach_handoff`) stopped the
    // ordinary crossterm reader thread from draining it, and (for
    // `bridge_http_tty_with_chain_id`'s own caller) the pre-tty phase just above
    // deliberately never reads real stdin either (see its own doc comment
    // on why not). Left alone, whatever a user typed while still-running
    // deps ate anywhere from milliseconds to many seconds would all land
    // on the interactive program in one garbled burst the instant it
    // actually starts — flushing it away here, right before
    // `spawn_raw_stdin_reader` starts reading for real, is what keeps a
    // slow (or merely observably non-instant) dep from ever being able to
    // do that. Harmless on an attach connection too (nothing meaningful
    // could be sitting in the terminal's own input queue yet — the whole
    // point of attaching is that this process only just started viewing).
    #[cfg(unix)]
    flush_pending_stdin();
    let stop = Arc::new(AtomicBool::new(false));
    let (mut stdin_rx, stdin_thread) = spawn_raw_stdin_reader(Arc::clone(&stop));
    let mut stdout = std::io::stdout();
    // Send the current size on entry too: the terminal may have changed
    // while dependencies ran, after the connection's initial size was sent.
    let mut last_size = None;
    let mut resize_tick = tokio::time::interval(Duration::from_millis(300));
    resize_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    // Use a persistent timer: recreating a sleep after every output frame
    // would starve resize checks while an interactive program keeps drawing.
    // Track liveness separately because this timer wakes even without data.
    let mut last_heard = std::time::Instant::now();
    let mut worker_silent = false;
    let exit_code = loop {
        tokio::select! {
            input = stdin_rx.recv() => {
                let Some(bytes) = input else { break TtyEnd::Disconnected };
                // Ctrl-] is reserved by the TUI viewer. Forward preceding
                // input, but neither the escape nor trailing buffered keys.
                let detach_at = allow_detach.then(|| bytes.iter().position(|&b| b == 0x1d)).flatten();
                let input = &bytes[..detach_at.unwrap_or(bytes.len())];
                if !input.is_empty() && socket.send(Message::Binary(input.to_vec().into())).await.is_err() {
                    break TtyEnd::Disconnected;
                }
                if detach_at.is_some() {
                    break TtyEnd::Detached;
                }
            }
            msg = socket.next() => {
                last_heard = std::time::Instant::now();
                match msg {
                    Some(Ok(Message::Binary(bytes))) => {
                        if write_all_retrying(&mut stdout, &bytes).is_err() {
                            break TtyEnd::Disconnected;
                        }
                    }
                    Some(Ok(Message::Text(text))) => {
                        let Ok(event) = serde_json::from_str::<crate::worker_client::RunEvent>(&text) else {
                            continue;
                        };
                        match print_tty_transcript_event(event) {
                            TtyPreludeOutcome::Continue | TtyPreludeOutcome::EnterPty => {}
                            TtyPreludeOutcome::Done(exit_code) => break exit_code,
                        }
                    }
                    Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break TtyEnd::Disconnected,
                    Some(Ok(_)) => {}
                }
            }
            _ = resize_tick.tick() => {
                if last_heard.elapsed() > crate::worker_client::ws_silence_limit() {
                    worker_silent = true;
                    break TtyEnd::Disconnected;
                }
                if let Ok(size) = crossterm::terminal::size() {
                    if Some(size) != last_size {
                        last_size = Some(size);
                        let resize = serde_json::json!({"cols": size.0, "rows": size.1}).to_string();
                        if socket.send(Message::Text(resize.into())).await.is_err() {
                            break TtyEnd::Disconnected;
                        }
                    }
                }
            }
        }
    };
    stop.store(true, Ordering::Release);
    if worker_silent {
        // Raw mode is still on here: `\r\n`, not `\n`.
        eprint!("\r\nmeshfox: the worker stopped responding\r\n");
    }
    // Waits for the thread to actually notice `stop` and revert stdin's
    // fd mode (`set_stdin_nonblocking(false)`) before this function
    // returns — skipping this (as an earlier version did) left a real
    // race: the caller (`run_http_tty_attach_handoff`) goes on to resume the
    // ordinary crossterm reader thread almost immediately after this
    // returns, and if *this* thread hadn't actually finished exiting yet,
    // both threads could read real stdin for a brief window. Worse, on a
    // *second* `tty` block run in the same session, this thread's own
    // now-delayed `set_stdin_nonblocking(false)` cleanup could land after
    // the next invocation's own `set_stdin_nonblocking(true)`, silently
    // flipping stdin back to blocking mode out from under a thread that's
    // relying on it staying non-blocking to ever notice its own `stop`
    // flag — exactly the kind of "works most of the time, but a session
    // that runs more than one interactive block eventually wedges" bug
    // this specific ordering exists to rule out. `spawn_blocking` rather
    // than a bare `.join()` so this wait (at most ~20ms, this thread's own
    // poll interval) doesn't block the async runtime thread it's
    // otherwise running on.
    let _ = tokio::task::spawn_blocking(move || stdin_thread.join()).await;
    exit_code
}

/// The attach-mode counterpart to `bridge_http_tty_with_chain_id` — no pre-tty transcript
/// phase at all: a `worker_client::tty_attach` socket is already mid-
/// session the instant it opens (see that function's own doc comment), so
/// this goes straight to the same interactive byte relay `bridge_http_tty_with_chain_id`
/// itself hands off to once its own prelude reaches `TtyStart`.
async fn bridge_http_tty_attach(socket: &mut crate::worker_client::TtySocket) -> TtyEnd {
    bridge_tty_pty_phase(socket, true).await
}

#[cfg(test)]
mod tty_end_tests {
    use super::*;

    #[test]
    fn terminal_outcomes_distinguish_exit_kill_and_lost_connection() {
        assert_eq!(TtyEnd::Exited(0).label(), "Completed · exit 0");
        assert_eq!(TtyEnd::Exited(7).label(), "Failed · exit 7");
        assert_eq!(
            TtyEnd::Disconnected.label(),
            "Connection lost · result unknown"
        );
        assert!(matches!(
            print_tty_transcript_event(crate::worker_client::RunEvent::Done { exit_code: 7 }),
            TtyPreludeOutcome::Done(TtyEnd::Exited(7))
        ));
        assert!(matches!(
            print_tty_transcript_event(crate::worker_client::RunEvent::Killed {
                node_id: "root".into(),
                block: "shell".into()
            }),
            TtyPreludeOutcome::Done(TtyEnd::Killed)
        ));
    }
}
