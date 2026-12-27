//! Real-pty coverage for `service` blocks in the TUI (`crates/app/src/tui/`)
//! — **experimental**, see SPEC.md's "Service blocks (experimental)". Same
//! harness every other suite here uses (`harness::TuiSession`); see
//! `main.rs`'s own module doc comment for why every test here is
//! `#[ignore]`d.

use std::time::Duration;

use crate::fixtures;
use crate::harness::TuiSession;

fn is_alive(pid: u32) -> bool {
    // SAFETY: signal 0 sends nothing, just probes existence/permission.
    unsafe { libc::kill(pid as libc::pid_t, 0) == 0 }
}

/// Pulls the pid out of "==> srv (service started, pid 1234)", however it's
/// currently wrapped/positioned on screen — `TuiSession::screen_text` joins
/// rendered rows with `\n`, so a run's own transcript line can appear
/// anywhere in that blob depending on pane heights.
fn find_service_pid(screen: &str) -> Option<u32> {
    let marker = "service started, pid ";
    let start = screen.find(marker)? + marker.len();
    let digits: String = screen[start..]
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    digits.parse().ok()
}

#[test]
#[ignore = "pty-based e2e — run via `cargo test --test tui_e2e -- --ignored`"]
fn running_a_service_block_streams_a_started_line_and_shows_live_glyphs_then_quit_stops_it() {
    let (canvas_path, dir) = fixtures::write_fixture(fixtures::SERVICE_RUNNABLE);
    let mut session = TuiSession::spawn(&canvas_path, dir, 30, 100);
    session
        .wait_for("Root", Duration::from_secs(5))
        .expect("initial render");

    // A single-block run (this fixture's own chain is just the service
    // itself) never auto-expands the Output console (`App::begin_http_run`'s
    // own >= 2-step gate) — click the collapsed strip open first, same as
    // a real user would have to, so the "service started" line actually
    // lands somewhere visible.
    let (out_row, out_col) = session
        .find("Output")
        .unwrap_or_else(|| panic!("collapsed Output strip; screen:\n{}", session.screen_text()));
    session.send_mouse_click(out_row, out_col);

    // Root's own sole block is the service — already selected, no need to
    // move down first.
    session.send_keys("r");

    session
        .wait_for("service started, pid", Duration::from_secs(10))
        .expect("the service-started line should show up in the Output pane");
    // Parsed now, before anything else touches the screen — the services
    // view (below) covers/scrolls other panes, so this line isn't
    // guaranteed to still be readable verbatim afterward.
    let pid = find_service_pid(&session.screen_text()).expect("parse the service's own pid");
    assert!(
        is_alive(pid),
        "service should actually be running at this point"
    );

    // `s` — the services view is how you actually see a daemon's own log
    // in the TUI (`ui::render_services_view`'s log pane, below the list).
    // Checking the marker text shows up *there* (not just anywhere on
    // screen) also proves the chain didn't wait for the process to exit
    // (`sleep 30`) before this — the service was already streaming real
    // captured output by the time this opens, not just "spawned, nothing
    // heard from yet".
    session.send_keys("s");
    session
        .wait_for("srv log", Duration::from_secs(5))
        .expect("the services view's log pane should be titled after the selected service");
    session
        .wait_for("tui-e2e-service-marker", Duration::from_secs(20))
        .expect("the service's own real stdout should show up in its log pane");
    session.send_keys("q");

    // Row glyph: a live, running service is `●service` (green) — not the
    // declared-but-idle `○service` a node with the attribute but nothing
    // tracked would show.
    session
        .wait_for("●service", Duration::from_secs(5))
        .expect("the tree row should show the running-service glyph");
    // Footer aggregate.
    session
        .wait_for("service(s) running", Duration::from_secs(5))
        .expect("the footer should show the service aggregate line");

    // `q` with a live service that doesn't `autostop` asks what to do with
    // it; `s` stops it and quits.
    session.send_keys("q");
    session
        .wait_for("services still running", Duration::from_secs(5))
        .expect("q should ask what to do with the running service");
    session.send_keys("s");
    assert!(
        session.wait_for_exit(Duration::from_secs(10)),
        "meshfox tui should exit after choosing to stop the running service"
    );

    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    let mut still_alive = is_alive(pid);
    while still_alive && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
        still_alive = is_alive(pid);
    }
    assert!(
        !still_alive,
        "service pid {pid} survived quitting the TUI — it was orphaned, not stopped"
    );
}

/// Pulls the pid out of "running · pid 1234" (`render_services_view` never
/// shows one for a stopped row — nothing live left to report — so
/// `status_word` is only ever meaningfully "running" here).
fn find_list_pid(screen: &str, status_word: &str) -> Option<u32> {
    let marker = format!("{status_word} · pid ");
    let start = screen.find(&marker)? + marker.len();
    let digits: String = screen[start..]
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    digits.parse().ok()
}

#[test]
#[ignore = "pty-based e2e — run via `cargo test --test tui_e2e -- --ignored`"]
fn s_opens_the_services_view_and_k_stops_r_restarts() {
    let (canvas_path, dir) = fixtures::write_fixture(fixtures::SERVICE_RUNNABLE);
    let mut session = TuiSession::spawn(&canvas_path, dir, 30, 100);
    session
        .wait_for("Root", Duration::from_secs(5))
        .expect("initial render");
    session
        .wait_for("[service]", Duration::from_secs(5))
        .expect("service fence badge");

    // A single-block run never auto-expands the Output console
    // (`App::begin_http_run`'s own >= 2-step gate) — click the collapsed
    // strip open first, same as a real user would have to, so the
    // "service started" line actually lands somewhere visible.
    let (out_row, out_col) = session
        .find("Output")
        .unwrap_or_else(|| panic!("collapsed Output strip; screen:\n{}", session.screen_text()));
    session.send_mouse_click(out_row, out_col);

    session.send_keys("r");
    session
        .wait_for("service started, pid", Duration::from_secs(10))
        .expect("service should start");
    let pid = find_service_pid(&session.screen_text()).expect("parse the service's own pid");

    session.send_keys("s");
    session
        .wait_for("services", Duration::from_secs(5))
        .expect("the services view should open");
    session
        .wait_for("running · pid", Duration::from_secs(5))
        .expect("the list should show the running service");
    assert_eq!(
        find_list_pid(&session.screen_text(), "running"),
        Some(pid),
        "list should show the same pid the run just reported"
    );

    session.wait_for("K stop", Duration::from_secs(5)).unwrap();
    // Opening the list key no longer doubles as a destructive stop action.
    session.send_keys("s");
    std::thread::sleep(Duration::from_millis(100));
    assert!(is_alive(pid), "s must not stop a service");
    // K asks first; Enter backs out and leaves the service alone.
    session.send_keys("K");
    session
        .wait_for("stop service?", Duration::from_secs(5))
        .expect("K should ask before stopping");
    session.send_keys("\r");
    std::thread::sleep(Duration::from_millis(200));
    assert!(
        is_alive(pid),
        "a cancelled stop must leave the service running"
    );
    session.send_keys("K");
    session
        .wait_for("stop service?", Duration::from_secs(5))
        .expect("K should ask again");
    session.send_keys("y");
    session
        .wait_for("stopped", Duration::from_secs(5))
        .expect("the list should flip to stopped after K");

    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    let mut still_alive = is_alive(pid);
    while still_alive && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
        still_alive = is_alive(pid);
    }
    assert!(
        !still_alive,
        "pid {pid} should be dead after stopping via K"
    );

    session.send_keys("r");
    session
        .wait_for("running · pid", Duration::from_secs(5))
        .expect("the list should flip back to running after r");
    let restarted_pid =
        find_list_pid(&session.screen_text(), "running").expect("parse the restarted pid");
    assert_ne!(restarted_pid, pid, "restart should give it a fresh pid");
    assert!(
        is_alive(restarted_pid),
        "restarted service should actually be running"
    );

    // Restarting a live service asks too (starting the stopped one above
    // didn't).
    session.send_keys("r");
    session
        .wait_for("restart service?", Duration::from_secs(5))
        .expect("r on a running service should ask first");
    session.send_keys("n");
    std::thread::sleep(Duration::from_millis(200));
    assert!(
        is_alive(restarted_pid),
        "a cancelled restart must leave the same process running"
    );

    // Closing the view uncovers the tree again, glyph and all.
    session.send_keys("q");
    session
        .wait_for("●service", Duration::from_secs(5))
        .expect("closing the view should reveal the running-service glyph on the row again");
}

/// An *external* `kill <pid>` (SIGTERM — what a closing terminal's SIGHUP or
/// a plain `kill` delivers; Ctrl-C inside the TUI never becomes a signal, raw
/// mode hands it over as a key) must behave like a quiet `q`: stop what this
/// process's embedded worker started AND give the terminal back — the
/// worker's own shutdown handler ends in `process::exit`, which used to skip
/// the TUI's own restore (`disable_raw_mode`/`LeaveAlternateScreen`).
fn external_signal_stops_services_and_restores_the_terminal(signal: i32, name: &str) {
    let (canvas_path, dir) = fixtures::write_fixture(fixtures::SERVICE_RUNNABLE);
    let mut session = TuiSession::spawn(&canvas_path, dir, 30, 100);
    session
        .wait_for("Root", Duration::from_secs(5))
        .expect("initial render");
    let (out_row, out_col) = session
        .find("Output")
        .unwrap_or_else(|| panic!("collapsed Output strip; screen:\n{}", session.screen_text()));
    session.send_mouse_click(out_row, out_col);
    session.send_keys("r");
    session
        .wait_for("service started, pid", Duration::from_secs(10))
        .expect("the service-started line should show up in the Output pane");
    let pid = find_service_pid(&session.screen_text()).expect("parse the service's own pid");
    assert!(
        is_alive(pid),
        "service should actually be running at this point"
    );
    assert!(
        session.in_alternate_screen(),
        "the TUI should own the alternate screen while running"
    );

    session.send_signal(signal);
    assert!(
        session.wait_for_exit(Duration::from_secs(5)),
        "meshfox tui should exit on an external {name}"
    );

    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    let mut still_alive = is_alive(pid);
    while still_alive && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
        still_alive = is_alive(pid);
    }
    assert!(
        !still_alive,
        "service pid {pid} survived an external {name} — it was orphaned"
    );
    // Give the pty reader thread a beat to drain the last bytes.
    std::thread::sleep(Duration::from_millis(200));
    assert!(
        !session.in_alternate_screen(),
        "an external {name} left the terminal stuck in the alternate screen"
    );
}

#[test]
#[ignore = "pty-based e2e — run via `cargo test --test tui_e2e -- --ignored`"]
fn external_sigterm_stops_services_and_restores_the_terminal() {
    external_signal_stops_services_and_restores_the_terminal(libc::SIGTERM, "SIGTERM");
}

#[test]
#[ignore = "pty-based e2e — run via `cargo test --test tui_e2e -- --ignored`"]
fn external_sighup_stops_services_and_restores_the_terminal() {
    external_signal_stops_services_and_restores_the_terminal(libc::SIGHUP, "SIGHUP");
}

/// The other half: a TUI that merely *joined* someone else's worker
/// (`Resolved::Other`) has no worker of its own to stop anything with — and
/// its services aren't its to stop. An external SIGTERM must still hand the
/// terminal back and exit, but leave the first TUI's service running.
#[test]
#[ignore = "pty-based e2e — run via `cargo test --test tui_e2e -- --ignored`"]
fn external_sigterm_on_a_joined_tui_restores_the_terminal_and_leaves_the_others_service_running() {
    let (canvas_path, dir) = fixtures::write_fixture(fixtures::SERVICE_RUNNABLE);
    let mut owner = TuiSession::spawn(&canvas_path, dir.clone(), 30, 100);
    owner
        .wait_for("Root", Duration::from_secs(5))
        .expect("owner initial render");
    let (out_row, out_col) = owner
        .find("Output")
        .unwrap_or_else(|| panic!("collapsed Output strip; screen:\n{}", owner.screen_text()));
    owner.send_mouse_click(out_row, out_col);
    owner.send_keys("r");
    owner
        .wait_for("service started, pid", Duration::from_secs(10))
        .expect("the owner's service should start");
    let pid = find_service_pid(&owner.screen_text()).expect("parse the service's own pid");

    let mut joined = TuiSession::spawn(&canvas_path, dir, 30, 100);
    joined
        .wait_for("Root", Duration::from_secs(5))
        .expect("joined initial render");
    assert!(joined.in_alternate_screen());

    joined.send_signal(libc::SIGTERM);
    assert!(
        joined.wait_for_exit(Duration::from_secs(5)),
        "the joined TUI should exit on an external SIGTERM"
    );
    std::thread::sleep(Duration::from_millis(200));
    assert!(
        !joined.in_alternate_screen(),
        "the joined TUI left the terminal stuck in the alternate screen"
    );
    assert!(
        is_alive(pid),
        "another TUI's service must survive this TUI being killed"
    );
    assert!(
        owner.in_alternate_screen(),
        "the owning TUI must be untouched"
    );
    // `owner`'s Drop kills it; the service dies with it via the worker's own
    // shutdown — not asserted here, `quit_stops_it` above already covers that.
    let _ = owner.wait_for_exit(Duration::from_millis(1));
}
