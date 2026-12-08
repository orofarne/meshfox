//! Groups on the terminal's spatial map: folded groups keep their arrows
//! (merged, marked `×N`), `d` opens every group into a nested frame or folds
//! them all, the web UI's `unfold` option opens them from the start, and a
//! click on a merged arrow opens the groups it leads into.

use std::time::Duration;

use crate::fixtures;
use crate::harness::TuiSession;

const WAIT: Duration = Duration::from_secs(5);

/// A board of two groups, each holding a card and a group of its own, with
/// two arrows across the groups (API → UI, Schema → Form).
fn board(extra_root_line: &str) -> String {
    format!(
        concat!(
            "<!-- meshfox:canvas -->\n# Board\n<!-- meshfox:node id=\"root\" type=\"group\" -->\n{}",
            "## Backend\n<!-- meshfox:node id=\"backend\" type=\"group\" x=0 y=0 -->\n",
            "### API\n<!-- meshfox:node id=\"api\" x=0 y=0 w=240 h=90 -->\n",
            "### Database\n<!-- meshfox:node id=\"db\" type=\"group\" x=0 y=210 -->\n",
            "#### Schema\n<!-- meshfox:node id=\"schema\" x=0 y=0 w=240 h=90 -->\n",
            "## Frontend\n<!-- meshfox:node id=\"frontend\" type=\"group\" x=840 y=0 -->\n",
            "### UI\n<!-- meshfox:node id=\"ui\" x=0 y=0 w=240 h=90 -->\n",
            "<!-- meshfox:edge from=\"api\" -->\n",
            "### Widgets\n<!-- meshfox:node id=\"widgets\" type=\"group\" x=0 y=210 -->\n",
            "#### Form\n<!-- meshfox:node id=\"form\" x=0 y=0 w=240 h=90 -->\n",
            "<!-- meshfox:edge from=\"schema\" -->\n",
        ),
        extra_root_line
    )
}

fn spawn(extra_root_line: &str) -> TuiSession {
    let (path, dir) = fixtures::write_fixture(&board(extra_root_line));
    let session = TuiSession::spawn(&path, dir, 40, 150);
    session
        .wait_for("Backend", WAIT)
        .expect("the map should list the groups");
    session
}

#[test]
#[ignore = "pty-based e2e — run via `cargo test --test tui_e2e -- --ignored`"]
fn folded_groups_keep_their_arrows_merged_into_one_marked_with_a_count() {
    let session = spawn("");
    session
        .wait_for("×2", WAIT)
        .expect("two arrows merge into ×2");
    let screen = session.screen_text();
    assert!(screen.contains('→'), "no arrowhead:\n{screen}");
    for hidden in ["API", "Schema", "Form"] {
        assert!(
            !screen.contains(hidden),
            "{hidden} is inside a folded group:\n{screen}"
        );
    }
}

#[test]
#[ignore = "pty-based e2e — run via `cargo test --test tui_e2e -- --ignored`"]
fn d_opens_every_group_into_a_frame_and_folds_them_all_again() {
    let mut session = spawn("");
    session.send_keys("d");
    session
        .wait_for("┌─ Backend", WAIT)
        .expect("Backend opens as a frame");
    for card in ["API", "Schema", "UI", "Form", "┌─ Database", "┌─ Widgets"] {
        session
            .wait_for(card, WAIT)
            .unwrap_or_else(|e| panic!("{card} missing after d: {e}"));
    }
    session
        .wait_absent("×2", WAIT)
        .expect("real arrows replace the merged one");
    session.send_keys("d");
    session
        .wait_absent("┌─ Backend", WAIT)
        .expect("d folds them all");
    session
        .wait_for("×2", WAIT)
        .expect("the merged arrow is back");
}

#[test]
#[ignore = "pty-based e2e — run via `cargo test --test tui_e2e -- --ignored`"]
fn the_unfold_option_opens_the_groups_from_the_start() {
    let session = spawn("<!-- meshfox:option name=\"unfold\" -->\n");
    session
        .wait_for("┌─ Backend", WAIT)
        .expect("`unfold` opens the groups like the web UI does");
    session
        .wait_for("Schema", WAIT)
        .expect("down to the deepest cards");
    session
        .wait_absent("×2", WAIT)
        .expect("nothing is lifted when everything is open");
}

#[test]
#[ignore = "pty-based e2e — run via `cargo test --test tui_e2e -- --ignored`"]
fn clicking_a_merged_arrow_opens_the_groups_it_leads_into() {
    let mut session = spawn("");
    session.wait_for("×2", WAIT).expect("a merged arrow");
    let (row, col) = session.find("×2").unwrap();
    // The arrow runs left of its mark: `────×2─────→`.
    session.send_mouse_click(row, col - 1);
    session.wait_for("┌─ Backend", WAIT).expect("Backend opens");
    session
        .wait_for("┌─ Frontend", WAIT)
        .expect("Frontend opens");
    session.wait_for("API", WAIT).expect("the real cards show");
}
