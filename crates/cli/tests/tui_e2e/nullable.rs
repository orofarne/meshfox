//! `nullable` and `secret` fields in the TUI's inline form (SPEC.md, "Nullable
//! variables", "Form fences"): how "no value" is chosen from the field, the
//! calendar and the path picker, and what the block then gets.

use std::time::Duration;

use crate::fixtures;
use crate::harness::TuiSession;

const CTRL_N: &str = "\x0e";
const CTRL_O: &str = "\x0f";
const DOWN: &str = "\x1b[B";

const FLOW: &str = concat!(
    "<!-- meshfox:canvas -->\n# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
    "<!-- meshfox:var name=\"E2E_DAY\" type=\"date\" nullable default=null session -->\n",
    "<!-- meshfox:var name=\"E2E_FILE\" type=\"file\" nullable default=null session -->\n",
    "<!-- meshfox:var name=\"E2E_TOKEN\" secret default=\"s3cret\" session -->\n",
    "<!-- meshfox:var name=\"E2E_OPT\" secret nullable default=null session -->\n\n",
    "```button name=\"go\" deps=\"finish\"\nStartNull\n```\n\n",
    "```form name=\"ask\" send=\"Continue\"\n",
    "field var=\"E2E_DAY\" label=\"Day\"\n",
    "field var=\"E2E_FILE\" label=\"File\"\n",
    "field var=\"E2E_TOKEN\" label=\"Token\"\n",
    "field var=\"E2E_OPT\" label=\"Opt\"\n```\n\n",
    "```bash name=\"finish\" deps=\"ask\" env=\"E2E_DAY,E2E_FILE,E2E_TOKEN,E2E_OPT\"\n",
    "echo \"day=${E2E_DAY-unset} file=${E2E_FILE-unset}\"\n",
    "echo \"token=${E2E_TOKEN-unset} opt=${E2E_OPT-unset}\"\n```\n",
);

/// Starts the run and waits until it parks on the form, open for editing with
/// the worker's answers in it.
fn parked_form() -> TuiSession {
    let (canvas_path, dir) = fixtures::write_fixture(FLOW);
    let mut session = TuiSession::spawn(&canvas_path, dir, 44, 120);
    let timeout = Duration::from_secs(10);
    session.wait_for("StartNull", timeout).unwrap();
    let (row, col) = session.find("StartNull").expect("the button");
    session.send_mouse_click(row, col);
    session.wait_for("waiting for form", timeout).unwrap();
    session.wait_for("Token: (set)", timeout).unwrap();
    session
}

#[test]
#[ignore = "pty-based e2e — run via `cargo test --test tui_e2e -- --ignored`"]
fn no_value_is_chosen_back_from_the_field_the_calendar_and_the_path_picker() {
    let mut session = parked_form();
    let timeout = Duration::from_secs(10);
    session.wait_for("Day: @null", timeout).unwrap();
    session.wait_for("File: @null", timeout).unwrap();
    session.wait_for("Opt: @null", timeout).unwrap();
    session.wait_for("^n no value", timeout).unwrap();

    // The field: Ctrl-N clears "no value" and sets it again.
    session.send_keys(CTRL_N);
    session.wait_absent("Day: @null", timeout).unwrap();
    session.send_keys(CTRL_N);
    session.wait_for("Day: @null", timeout).unwrap();

    // The calendar: choose a day, then go back to none.
    session.send_keys(CTRL_O);
    session.wait_for("Ctrl-N no value", timeout).unwrap();
    session.send_keys("\r");
    session.wait_absent("Day: @null", timeout).unwrap();
    session.send_keys(CTRL_O);
    session.wait_for("Ctrl-N no value", timeout).unwrap();
    session.send_keys(CTRL_N);
    session.wait_for("Day: @null", timeout).unwrap();

    // The path picker.
    session.send_keys(DOWN);
    session.send_keys("x");
    session.wait_for("File: x", timeout).unwrap();
    session.send_keys(CTRL_O);
    session.wait_for("Ctrl-N no value", timeout).unwrap();
    session.send_keys(CTRL_N);
    session.wait_for("File: @null", timeout).unwrap();

    // Send, with the secrets untouched: Token keeps its value.
    session.send_keys(DOWN);
    session.send_keys(DOWN);
    session.send_keys(DOWN);
    session.send_keys("\r");
    session.wait_for("day=unset file=unset", timeout).unwrap();
    session.wait_for("token=s3cret opt=unset", timeout).unwrap();
}

#[test]
#[ignore = "pty-based e2e — run via `cargo test --test tui_e2e -- --ignored`"]
fn a_typed_secret_is_masked_and_reaches_the_block() {
    let mut session = parked_form();
    let timeout = Duration::from_secs(10);
    session.send_keys(DOWN);
    session.send_keys(DOWN);
    session.send_keys("hunter2");
    session.wait_for("Token: *******", timeout).unwrap();
    assert!(
        !session.screen_text().contains("hunter2"),
        "{}",
        session.screen_text()
    );
    session.send_keys(DOWN);
    session.send_keys(DOWN);
    session.send_keys("\r");
    session
        .wait_for("token=hunter2 opt=unset", timeout)
        .unwrap();
}
