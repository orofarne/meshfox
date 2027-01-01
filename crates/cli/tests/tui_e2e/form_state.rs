//! What a form shows outside editing is what the worker holds: configured
//! values and defaults before anything is sent, root answers after a session
//! reset, and nothing of an `ephemeral` answer once its Send is over.

use std::time::Duration;

use crate::fixtures;
use crate::harness::TuiSession;

const TIMEOUT: Duration = Duration::from_secs(15);

fn click(session: &mut TuiSession, text: &str) {
    session.wait_for(text, TIMEOUT).unwrap();
    let (row, col) = session.find(text).expect("on screen");
    session.send_mouse_click(row, col);
}

#[test]
#[ignore = "pty-based e2e — run via `cargo test --test tui_e2e -- --ignored`"]
fn a_form_shows_the_configured_value_without_being_opened() {
    let (canvas_path, dir) = fixtures::write_fixture(concat!(
        "<!-- meshfox:canvas -->\n# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
        "<!-- meshfox:var name=\"FS_REGION\" default=\"region-default\" -->\n\n",
        "```form name=\"pick\"\nfield var=\"FS_REGION\" label=\"Region\"\n```\n",
    ));
    std::fs::create_dir_all(dir.join(".meshfox")).unwrap();
    let file = canvas_path.file_name().unwrap().to_string_lossy();
    std::fs::write(
        dir.join(".meshfox").join(format!("{file}.env")),
        "FS_REGION=region-configured\n",
    )
    .unwrap();
    let mut session = TuiSession::spawn(&canvas_path, dir, 40, 110);
    session
        .wait_for("Region: region-configured", TIMEOUT)
        .unwrap();
}

#[test]
#[ignore = "pty-based e2e — run via `cargo test --test tui_e2e -- --ignored`"]
fn a_session_reset_keeps_the_root_answer_on_screen_and_drops_the_node_one() {
    let (canvas_path, dir) = fixtures::write_fixture(concat!(
        "<!-- meshfox:canvas -->\n# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
        "<!-- meshfox:var name=\"FS_REGION\" default=\"reg-\" -->\n\n",
        "## Deploy\n<!-- meshfox:node id=\"deploy\" -->\n\n",
        "<!-- meshfox:var name=\"FS_TARGET\" default=\"tgt-\" -->\n\n",
        "```form name=\"pick\"\nfield var=\"FS_REGION\" label=\"Region\"\n",
        "field var=\"FS_TARGET\" label=\"Target\"\n```\n",
    ));
    let mut session = TuiSession::spawn(&canvas_path, dir, 40, 110);
    click(&mut session, "Deploy");
    click(&mut session, "Region: reg-");
    session.send_keys("one");
    session.send_keys("\x1b[B");
    session.send_keys("two");
    session.wait_for("Target: tgt-two", TIMEOUT).unwrap();
    session.send_keys("\x1b[B\r");
    session.wait_for("form submitted", TIMEOUT).unwrap();

    session.send_keys("\x10");
    session.send_keys("reset session");
    session.send_keys("\r");
    session.wait_for("reset session?", TIMEOUT).unwrap();
    session.send_keys("y");
    session.wait_for("session reset", TIMEOUT).unwrap();
    std::thread::sleep(Duration::from_secs(1));
    let screen = session.screen_text();
    assert!(screen.contains("Region: reg-one"), "{screen}");
    assert!(!screen.contains("tgt-two"), "{screen}");
    assert!(screen.contains("Target: tgt-"), "{screen}");
}

#[test]
#[ignore = "pty-based e2e — run via `cargo test --test tui_e2e -- --ignored`"]
fn an_ephemeral_answer_serves_one_send_and_leaves_the_form() {
    let (canvas_path, dir) = fixtures::write_fixture(concat!(
        "<!-- meshfox:canvas -->\n# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
        "<!-- meshfox:var name=\"FS_CODE\" default=\"code-\" ephemeral -->\n\n",
        "```form name=\"pick\"\nfield var=\"FS_CODE\" label=\"Code\" keep\n```\n\n",
        "```bash name=\"use\" env=\"FS_CODE\" autorun\necho \"$FS_CODE\" >> used.txt\n```\n",
    ));
    let used = dir.join("used.txt");
    let lines = || std::fs::read_to_string(&used).unwrap_or_default();
    let mut session = TuiSession::spawn(&canvas_path, dir, 40, 110);
    click(&mut session, "Code: code-");
    session.send_keys("once");
    session.wait_for("Code: code-once", TIMEOUT).unwrap();
    session.send_keys("\x1b[B\r");
    let deadline = std::time::Instant::now() + TIMEOUT;
    while lines().is_empty() {
        assert!(std::time::Instant::now() < deadline, "autorun never ran");
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(lines(), "code-once\n");
    std::thread::sleep(Duration::from_secs(1));
    let screen = session.screen_text();
    assert!(!screen.contains("Code: code-once"), "{screen}");

    // Sending the same open form again must not carry the old answer.
    click(&mut session, "[Send]");
    let deadline = std::time::Instant::now() + TIMEOUT;
    while lines().lines().count() < 2 {
        assert!(std::time::Instant::now() < deadline, "no second run");
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(lines(), "code-once\ncode-\n");
}
