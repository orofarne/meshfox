//! Structural checks against the *real* `site-template/` this repo ships
//! (not a fixture-in-string template — the whole point here is to catch a
//! regression in the actual shipped `_macros.html.tera`/`style.css`, not
//! just in some other test's simplified stand-in).
//!
//! These exist because of a real bug: an earlier version of
//! `_macros.html.tera` nested a child's whole `.node-row` *inside* its
//! parent's own `.node` card element, instead of as a sibling. Nothing
//! about that was a Tera syntax error or a Rust panic — the page rendered
//! fine — but every level of nesting ate into the next one's available
//! width and drew its border right on top of the level above, so the page
//! visually came out with the wrong widths and overlapping borders. A pure
//! data-level test (`meshfox_export`'s own unit tests) can't catch
//! this at all, since the bug was entirely in how the template arranges
//! elements — so this parses the actual rendered HTML and asserts on its
//! DOM structure instead.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use scraper::{Html, Selector};

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn meshfox() -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_meshfox"));
    // Isolates this process from the real machine's own
    // `~/.meshfox/config.toml` — a developer with `server_socket` set for
    // daily use would otherwise have this command routed through *their*
    // external coordinator (see `validate_cmd.rs`'s `meshfox()` for the
    // full rationale). The directory doesn't need to exist.
    cmd.env("HOME", unique_dir("home"));
    cmd
}

fn unique_dir(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!("meshfox-site-template-test-{tag}-{nanos}-{n}"))
}

fn write_file(path: &Path, contents: &str) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::write(path, contents).unwrap();
}

fn site_template_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../site-template")
}

fn render(canvas_md: &str, tag: &str) -> Html {
    render_with_template(canvas_md, tag, &site_template_dir())
}

fn render_with_template(canvas_md: &str, tag: &str, template: &Path) -> Html {
    let canvas_path = unique_dir(&format!("canvas-{tag}")).join("doc.canvas.md");
    write_file(&canvas_path, canvas_md);
    let out_dir = unique_dir(&format!("out-{tag}"));

    let status = meshfox()
        .arg("static")
        .arg(&canvas_path)
        .arg("--template")
        .arg(template)
        .arg("--out")
        .arg(&out_dir)
        .status()
        .expect("failed to run meshfox");
    assert!(status.success());

    let html = std::fs::read_to_string(out_dir.join("index.html")).unwrap();
    let doc = Html::parse_document(&html);

    let _ = std::fs::remove_dir_all(&out_dir);
    let _ = std::fs::remove_dir_all(canvas_path.parent().unwrap());
    doc
}

/// Three levels deep (root -> section -> leaf), plus a `group` node and a
/// sibling — enough nesting that a card-inside-card bug is unmistakable in
/// the resulting DOM (a two-level-only fixture could pass by accident).
const FIXTURE_CANVAS: &str = concat!(
    "<!-- meshfox:canvas -->\n",
    "# Root\n",
    "<!-- meshfox:node id=\"root\" -->\n",
    "\n",
    "## Frame\n",
    "<!-- meshfox:node id=\"frame\" type=\"group\" -->\n",
    "\n",
    "### Section\n",
    "<!-- meshfox:node id=\"section\" -->\n",
    "\n",
    "some body text\n",
    "\n",
    "#### Leaf\n",
    "<!-- meshfox:node id=\"leaf\" -->\n",
    "\n",
    "leaf body\n",
    "\n",
    "## Sibling\n",
    "<!-- meshfox:node id=\"sibling\" -->\n",
    "\n",
    "sibling body\n",
);

#[test]
fn no_node_card_is_nested_inside_another_nodes_card() {
    let doc = render(FIXTURE_CANVAS, "no-nest");

    // The exact bug class this test exists for: a `.node` card must never
    // contain another `.node` card as a descendant — every node's card
    // sizes and draws its border independently of how deep it's nested.
    let node_in_node = Selector::parse(".node .node").unwrap();
    assert_eq!(
        doc.select(&node_in_node).count(),
        0,
        "a .node card must never be nested inside another .node card"
    );

    // Same bug, other direction: the children container must not be
    // nested inside a card either (it needs to be a *sibling* of `.node`,
    // not a descendant — see `_macros.html.tera`'s doc comment).
    let children_in_node = Selector::parse(".node .node-children").unwrap();
    assert_eq!(
        doc.select(&children_in_node).count(),
        0,
        ".node-children must never be nested inside a .node card"
    );

    // Sanity: every node from the fixture actually made it into the page,
    // one `.node` card each (root, frame, section, leaf, sibling).
    let node_sel = Selector::parse(".node").unwrap();
    assert_eq!(doc.select(&node_sel).count(), 5);

    // And every one of those got its own `.node-row` wrapper (including
    // the root, directly under `.tree`).
    let row_sel = Selector::parse(".node-row").unwrap();
    assert_eq!(doc.select(&row_sel).count(), 5);
}

#[test]
fn each_node_children_block_is_a_sibling_of_its_own_node_card() {
    let doc = render(FIXTURE_CANVAS, "siblings");

    // Every `.node-row` that has a `.node-children` child must also have a
    // `.node` child at the same level (siblings), for every row in the
    // page — not just the root.
    let row_sel = Selector::parse(".node-row").unwrap();
    let direct_node_sel = Selector::parse(":scope > .node").unwrap();
    let direct_children_sel = Selector::parse(":scope > .node-children").unwrap();

    let mut rows_with_children = 0;
    for row in doc.select(&row_sel) {
        let has_children = row.select(&direct_children_sel).next().is_some();
        if has_children {
            rows_with_children += 1;
            assert!(
                row.select(&direct_node_sel).next().is_some(),
                "a .node-row with children must have its own .node card as a direct sibling child"
            );
        }
    }
    // frame, section, root each have children in the fixture (leaf and
    // sibling are leaves) — three rows should have a children block.
    assert_eq!(rows_with_children, 3);
}

#[test]
fn data_depth_matches_the_trees_real_depth_not_the_heading_level() {
    let doc = render(FIXTURE_CANVAS, "depth");

    let depth_of = |doc: &Html, id: &str| -> String {
        let sel = Selector::parse(&format!("#node-{id}")).unwrap();
        doc.select(&sel)
            .next()
            .unwrap()
            .value()
            .attr("data-depth")
            .unwrap()
            .to_string()
    };
    assert_eq!(depth_of(&doc, "root"), "0");
    assert_eq!(depth_of(&doc, "frame"), "1");
    assert_eq!(depth_of(&doc, "sibling"), "1");
    assert_eq!(depth_of(&doc, "section"), "2");
    assert_eq!(depth_of(&doc, "leaf"), "3");
}

#[test]
fn only_roots_own_children_block_gets_the_root_children_class() {
    let doc = render(FIXTURE_CANVAS, "root-children-class");

    // `.root-children` (the small `ROOT_CHILD_INDENT`-style nudge, see
    // style.css) belongs only to root's own `.node-children` — Frame's own
    // (wrapping Section) is one level deeper and must get the plain,
    // larger-indent `.node-children` instead.
    let root_children_sel = Selector::parse(".node-children.root-children").unwrap();
    let matches: Vec<_> = doc.select(&root_children_sel).collect();
    assert_eq!(
        matches.len(),
        1,
        "exactly one .node-children.root-children (root's own)"
    );

    let direct_node_sel = Selector::parse(":scope > .node-row > .node").unwrap();
    let ids: Vec<String> = matches[0]
        .select(&direct_node_sel)
        .map(|n| n.value().attr("id").unwrap().to_string())
        .collect();
    assert_eq!(ids, vec!["node-frame", "node-sibling"]);
}

#[test]
fn shallow_and_deep_width_tier_classes_match_depth() {
    let doc = render(FIXTURE_CANVAS, "tiers");

    let class_of = |doc: &Html, id: &str| -> String {
        let sel = Selector::parse(&format!("#node-{id}")).unwrap();
        doc.select(&sel)
            .next()
            .unwrap()
            .value()
            .attr("class")
            .unwrap()
            .to_string()
    };
    // depth <=1 (root, its direct children) -> .shallow; depth >=2 -> .deep.
    assert!(class_of(&doc, "root").contains("shallow"));
    assert!(class_of(&doc, "frame").contains("shallow"));
    assert!(class_of(&doc, "sibling").contains("shallow"));
    assert!(class_of(&doc, "section").contains("deep"));
    assert!(class_of(&doc, "leaf").contains("deep"));
}

/// A group whose members all have an authored box. They are laid out on the
/// group's own board, at coordinates relative to the group — not as
/// absolutely-positioned cards inside the flowing tree, where the offset was
/// measured from whatever positioned `.node-row` happened to be nearest, and
/// the page's own height never grew to hold them (the cards ended up clipped
/// by the footer).
const POSITIONED_GROUP_CANVAS: &str = concat!(
    "<!-- meshfox:canvas -->\n",
    "# Root\n",
    "<!-- meshfox:node id=\"root\" -->\n",
    "<!-- meshfox:option name=\"unfold\" -->\n",
    "\n",
    "## Frame\n",
    "<!-- meshfox:node id=\"frame\" type=\"group\" x=500 y=500 -->\n",
    "\n",
    "### One\n",
    "<!-- meshfox:node id=\"one\" x=40 y=30 w=300 h=120 -->\n",
    "\n",
    "first\n",
    "\n",
    "### Two\n",
    "<!-- meshfox:node id=\"two\" x=420 y=100 w=300 h=120 -->\n",
    "\n",
    "second\n",
);

#[test]
fn a_positioned_groups_members_live_on_its_own_board_at_group_relative_coordinates() {
    let doc = render(POSITIONED_GROUP_CANVAS, "group-board");

    let board_sel = Selector::parse(".node-row > .group-canvas").unwrap();
    let boards: Vec<_> = doc.select(&board_sel).collect();
    assert_eq!(boards.len(), 1, "one board, for the one spatial group");
    let board = boards[0];
    // Sized to hold every member: 420 + 300 wide, 100 + 120 tall.
    let style = board.value().attr("style").unwrap();
    assert!(style.contains("width: 720px"), "{style}");
    assert!(style.contains("height: 220px"), "{style}");

    let rows_sel = Selector::parse(":scope > .node-row.spatial-item").unwrap();
    let rows: Vec<_> = board.select(&rows_sel).collect();
    assert_eq!(rows.len(), 2);
    // The authored x/y of the group's members, not the group's own 500/500
    // added in: the board is the origin they are relative to.
    assert_eq!(
        rows[0].value().attr("style"),
        Some("left: 40px; top: 30px;")
    );
    assert_eq!(
        rows[1].value().attr("style"),
        Some("left: 420px; top: 100px;")
    );

    // No member is absolutely positioned against the page's own origin.
    let card_sel = Selector::parse(".node-row > .group-canvas .node").unwrap();
    for card in doc.select(&card_sel) {
        let style = card.value().attr("style").unwrap_or("");
        assert!(!style.contains("position: absolute"), "{style}");
        assert!(style.contains("width: 300px"), "{style}");
    }
}

/// A `group` root is a free board: no card of its own around the document
/// (its title is already the page header), just its members.
const BOARD_ROOT_CANVAS: &str = concat!(
    "<!-- meshfox:canvas -->\n",
    "# Board\n",
    "<!-- meshfox:node id=\"root\" type=\"group\" -->\n",
    "\n",
    "## One\n",
    "<!-- meshfox:node id=\"one\" x=40 y=40 w=300 h=120 -->\n",
    "\n",
    "first\n",
    "\n",
    "## Two\n",
    "<!-- meshfox:node id=\"two\" x=420 y=100 w=300 h=120 -->\n",
    "\n",
    "second\n",
);

#[test]
fn a_group_root_has_no_card_and_its_members_sit_straight_on_the_board() {
    let doc = render(BOARD_ROOT_CANVAS, "board-root");

    let root_card = Selector::parse("#node-root").unwrap();
    assert!(doc.select(&root_card).next().is_none(), "no root card");
    let rows = Selector::parse(".board-root > .group-canvas > .node-row.spatial-item").unwrap();
    assert_eq!(doc.select(&rows).count(), 2);
    let connectors = Selector::parse(".root-children").unwrap();
    assert!(doc.select(&connectors).next().is_none());
}

#[test]
fn a_group_root_without_positions_stacks_its_members_without_a_card_or_connectors() {
    let doc = render(
        concat!(
            "<!-- meshfox:canvas -->\n",
            "# Board\n",
            "<!-- meshfox:node id=\"root\" type=\"group\" -->\n",
            "\n",
            "## One\n",
            "<!-- meshfox:node id=\"one\" -->\n",
            "\n",
            "first\n",
            "\n",
            "## Two\n",
            "<!-- meshfox:node id=\"two\" -->\n",
            "\n",
            "second\n",
        ),
        "board-root-flow",
    );
    let root_card = Selector::parse("#node-root").unwrap();
    assert!(doc.select(&root_card).next().is_none());
    let cards = Selector::parse(".board-root > .node-children > .node-row > .node").unwrap();
    let ids: Vec<_> = doc
        .select(&cards)
        .map(|n| n.value().attr("id").unwrap().to_string())
        .collect();
    assert_eq!(ids, vec!["node-one", "node-two"]);
}

#[test]
fn the_archive_template_also_drops_the_card_of_a_group_root() {
    let template = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../site-template-archive");
    let doc = render_with_template(BOARD_ROOT_CANVAS, "board-root-archive", &template);
    let root_card = Selector::parse("#node-root").unwrap();
    assert!(doc.select(&root_card).next().is_none(), "no root card");
    let rows = Selector::parse(".board-root > .group-canvas > .node-row.spatial-item").unwrap();
    assert_eq!(doc.select(&rows).count(), 2);
}

/// The shipped nested-groups example, through both bundled templates: no
/// card around the board, and the two inner groups (Database, Widgets) keep
/// their members on boards of their own at their authored positions. (The
/// outer groups have no stored size, so a static page lays their members out
/// as a flow, not on a board.)
#[test]
fn the_nested_groups_example_keeps_its_inner_groups_on_boards_in_both_templates() {
    let example = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/nested-groups.canvas.md"),
    )
    .unwrap();
    let archive = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../site-template-archive");
    for (tag, template) in [
        ("nested-default", site_template_dir()),
        ("nested-archive", archive),
    ] {
        let doc = render_with_template(&example, tag, &template);
        let root_card = Selector::parse("#node-root").unwrap();
        assert!(
            doc.select(&root_card).next().is_none(),
            "{tag}: no root card"
        );
        let boards = Selector::parse(".group-canvas").unwrap();
        assert_eq!(
            doc.select(&boards).count(),
            2,
            "{tag}: Database's and Widgets' boards"
        );
        let members = Selector::parse(".group-canvas > .node-row.spatial-item").unwrap();
        assert_eq!(
            doc.select(&members).count(),
            4,
            "{tag}: two members on each board"
        );
        for id in [
            "node-api",
            "node-schema",
            "node-migrations",
            "node-form",
            "node-ui",
        ] {
            let card = Selector::parse(&format!("#{id}")).unwrap();
            assert_eq!(doc.select(&card).count(), 1, "{tag}: {id} rendered once");
        }
    }
}
