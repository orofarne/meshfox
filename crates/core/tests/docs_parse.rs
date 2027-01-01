//! The repo's documentation is a set of valid meshfox canvases, with two
//! entry points: `README.md`, the page GitHub shows, and `SITE.canvas.md`, the
//! site's home, from which `file` nodes reach everything it publishes. This
//! keeps both honest as the docs evolve. Links and anchors in the exported pages are
//! checked by `meshfox-cli`'s `site_check`.

use std::path::{Path, PathBuf};

use meshfox_core::{Canvas, NodeType};

/// Every documentation canvas in the repo root, with its root node's title.
const DOCS: &[(&str, &str)] = &[
    ("README.md", "meshfox"),
    ("REFERENCE.canvas.md", "Reference"),
    ("CLI.canvas.md", "CLI"),
    ("INTERFACES.canvas.md", "Interfaces"),
    ("EXPORT.canvas.md", "Export"),
    ("HOWTO.canvas.md", "How-to"),
    ("ARCHITECTURE.canvas.md", "Architecture"),
    ("DEVELOPMENT.canvas.md", "Development"),
    ("LICENSE.canvas.md", ""),
];

/// Canvases of [`DOCS`] the site replaces with pages under `docs/` (or, for
/// the README, doesn't publish).
const NOT_ON_THE_SITE: &[&str] = &["README.md", "INTERFACES.canvas.md", "HOWTO.canvas.md"];

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn load(name: &str) -> Canvas {
    let path = repo_root().join(name);
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("{name} should exist at the repo root: {e}"));
    Canvas::from_markdown(&text).unwrap_or_else(|e| panic!("{name} should parse as a canvas: {e}"))
}

fn titles(canvas: &Canvas) -> Vec<&str> {
    canvas.nodes.iter().map(|n| n.title.as_str()).collect()
}

#[test]
fn every_doc_canvas_parses_with_one_root() {
    for (name, root_title) in DOCS {
        let canvas = load(name);
        let root = canvas
            .root()
            .unwrap_or_else(|e| panic!("{name}: exactly one root node expected: {e:?}"));
        if !root_title.is_empty() {
            assert_eq!(&root.title, root_title, "{name}: root title");
        }
    }
}

#[test]
fn readme_keeps_its_sections_and_its_links_resolve() {
    let readme = load("README.md");
    let titles = titles(&readme);
    for expected in ["Install", "Documentation", "License"] {
        assert!(
            titles.contains(&expected),
            "README.md: missing section {expected:?}, found {titles:?}"
        );
    }
    // Panics on a `file` node whose target is missing.
    assert!(!file_targets(Path::new("README.md")).is_empty());
    let license = readme.node("license-deps").expect("License node");
    assert_eq!(license.target.as_deref(), Some("./LICENSE.canvas.md"));
}

#[test]
fn reference_links_the_spec() {
    // "File format" links SPEC.md as a `file` node (the static site renders
    // it as a page of its own) — check that its target really exists.
    let reference = load("REFERENCE.canvas.md");
    for expected in ["File format", "Variables", "Configuration"] {
        assert!(
            titles(&reference).contains(&expected),
            "REFERENCE.canvas.md: missing section {expected:?}"
        );
    }
    let file_format = reference.node("file-format").expect("File format node");
    assert_eq!(file_format.node_type, NodeType::File);
    assert_eq!(file_format.target.as_deref(), Some("./SPEC.md"));
    assert!(repo_root().join("SPEC.md").exists());
}

#[test]
fn development_canvas_keeps_the_project_checks() {
    let development = load("DEVELOPMENT.canvas.md");
    for id in ["full-check", "install", "unit-tests"] {
        assert!(
            development.node(id).is_some(),
            "DEVELOPMENT.canvas.md: missing node {id:?}"
        );
    }
}

/// The topics the How-to covered, by node id. Links use these ids, so each
/// stays in exactly one guide.
const TOPICS: &[&str] = &[
    "structured-docs-instead-of-a-makefile",
    "a-canvas-s-own-python-environment",
    "rendering-rich-output-a-pandas-dataframe-preview",
    "running-a-block-under-a-different-language-tool",
    "importing-a-file-that-sits-beside-the-canvas",
    "files-as-a-pipeline-s-inputs-and-outputs",
    "checking-that-documentation-stays-consistent",
    "publishing-a-canvas-as-a-static-site",
    "a-second-brain-for-an-llm-agent",
    "summarizing-a-chat-as-a-canvas",
    "navigating-between-canvases",
    "calling-an-ai-agent-from-a-block",
    "making-a-dependency-optional",
    "sharing-code-between-blocks",
    "showing-a-diagram-formula-or-chart-svg",
    "writing-math-formulas-latex",
    "images-with-transparency-png-webp",
    "browsing-a-huge-table-csv-parquet",
    "typed-variables-forms-and-file-pickers",
    "dates-times-and-calendars",
    "lists-map-and-reduce",
    "calling-an-application-in-another-canvas",
    "computing-a-markdown-table-from-document-tags",
    "reading-a-single-node-canvas-as-a-document",
    "a-free-board-a-group-as-the-root-and-groups-inside-groups",
    "showing-a-map-geojson",
];

const GUIDES: &[&str] = &[
    "agents",
    "automation",
    "checks",
    "data",
    "documents",
    "environment",
    "inputs",
];

/// `path`, relative to the repository root, with `.` and `..` folded away.
fn normalized(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            std::path::Component::ParentDir => {
                assert!(out.pop(), "{path:?} leaves the repository");
            }
            std::path::Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}

/// The targets of a canvas's `file` nodes that are local files, relative to
/// the repository root.
fn file_targets(name: &Path) -> Vec<PathBuf> {
    let canvas = load(name.to_str().expect("a UTF-8 path"));
    let dir = name.parent().unwrap_or(Path::new(""));
    canvas
        .nodes
        .iter()
        .filter(|n| n.node_type == NodeType::File)
        // A `$VAR` target is a file a run produces.
        .filter(|n| !n.target.as_deref().is_some_and(|t| t.starts_with('$')))
        .map(|n| {
            let target = n.target.as_deref().expect("a file node has a target");
            let target = target.split('#').next().unwrap_or(target);
            let path = normalized(&dir.join(target));
            assert!(
                repo_root().join(&path).exists(),
                "{}: {:?} links {target}, which does not exist",
                name.display(),
                n.id
            );
            path
        })
        .collect()
}

/// Every canvas reached from `entry` through `file` nodes, `entry` included.
/// Each gets a page in a recursive export, and each must parse.
fn published_from(entry: &str) -> std::collections::BTreeSet<PathBuf> {
    let mut seen = std::collections::BTreeSet::new();
    let mut queue = vec![PathBuf::from(entry)];
    while let Some(path) = queue.pop() {
        if !seen.insert(path.clone())
            || !meshfox_core::mdcanvas::is_canvas(&repo_root().join(&path))
        {
            continue;
        }
        queue.extend(
            file_targets(&path)
                .into_iter()
                .filter(|t| t.extension().is_some_and(|e| e == "md")),
        );
    }
    seen
}

#[test]
fn the_site_reaches_every_guide_and_example() {
    let published = published_from("SITE.canvas.md");
    for (name, _) in DOCS.iter().filter(|(n, _)| !NOT_ON_THE_SITE.contains(n)) {
        assert!(
            published.contains(&PathBuf::from(name)),
            "SITE.canvas.md doesn't reach {name}"
        );
    }
    for guide in GUIDES {
        let path = PathBuf::from(format!("docs/guides/{guide}.canvas.md"));
        assert!(
            published.contains(&path),
            "SITE.canvas.md doesn't reach {path:?}"
        );
    }
    let examples = std::fs::read_dir(repo_root().join("examples")).expect("examples/");
    for entry in examples {
        let name = entry.expect("a directory entry").file_name();
        let name = name.to_string_lossy();
        if name.ends_with(".canvas.md") {
            let path = PathBuf::from(format!("examples/{name}"));
            assert!(
                published.contains(&path),
                "SITE.canvas.md doesn't reach {path:?}"
            );
        }
    }
}

#[test]
fn the_guides_index_lists_the_guides_and_they_keep_every_topic() {
    let index = file_targets(Path::new("docs/guides.canvas.md"));
    let expected: Vec<PathBuf> = GUIDES
        .iter()
        .map(|g| PathBuf::from(format!("docs/guides/{g}.canvas.md")))
        .collect();
    for guide in &expected {
        assert!(index.contains(guide), "the guides index misses {guide:?}");
    }
    assert_eq!(index.len(), expected.len(), "{index:?}");

    let guides: Vec<Canvas> = expected
        .iter()
        .map(|g| load(g.to_str().expect("a UTF-8 path")))
        .collect();
    for topic in TOPICS {
        let holders = guides.iter().filter(|g| g.node(topic).is_some()).count();
        assert_eq!(holders, 1, "topic {topic:?} is in {holders} guides");
    }
}

/// What the online editor offers as examples: each opens alone, with nothing
/// beside it and nothing fetched from anywhere.
#[test]
fn the_editors_examples_stand_alone() {
    let list = repo_root().join("web/wasm-editor/examples.json");
    let list = std::fs::read_to_string(list).expect("examples.json");
    // A list of plain file names, so no JSON parser is needed here.
    let ids: Vec<&str> = list.split('"').skip(1).step_by(2).collect();
    assert!(!ids.is_empty(), "{list}");
    let mut seen = std::collections::HashSet::new();
    for id in ids {
        assert!(seen.insert(id), "{id} is listed twice");
        let name = format!("examples/{id}");
        for node in load(&name).nodes {
            assert!(
                !matches!(node.node_type, NodeType::File | NodeType::Include),
                "{name}: {:?} needs a neighbouring file",
                node.id
            );
            for external in ["](http", "src=\"http"] {
                let images = node.text.split("![").skip(1);
                assert!(
                    !images
                        .filter_map(|rest| rest.split_once(')'))
                        .any(|(image, _)| image.contains(external)),
                    "{name}: {:?} shows a picture from another site",
                    node.id
                );
            }
        }
    }
}

/// A saved output is published with its document, so it mustn't name the
/// machine it was run on.
#[test]
fn saved_outputs_name_no_machines_paths() {
    let mut documents = published_from("SITE.canvas.md");
    documents.insert(PathBuf::from("README.md"));
    for entry in std::fs::read_dir(repo_root().join("examples")).expect("examples/") {
        let name = entry.expect("a directory entry").file_name();
        if name.to_string_lossy().ends_with(".md") {
            documents.insert(Path::new("examples").join(name));
        }
    }
    let mut found = Vec::new();
    for document in &documents {
        let text = std::fs::read_to_string(repo_root().join(document)).expect("a document");
        for region in meshfox_core::output::output_byte_ranges(&text) {
            for line in text[region].lines() {
                if ["/Users/", "/home/", "/var/folders/"]
                    .iter()
                    .any(|prefix| line.contains(prefix))
                {
                    found.push(format!("{}: {line}", document.display()));
                }
            }
        }
    }
    assert!(found.is_empty(), "{}", found.join("\n"));
}
