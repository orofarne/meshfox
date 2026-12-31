//! A check of the exported site, separate from the deploy (`scripts/
//! build-site.sh` is not touched and nothing is published).
//!
//! The fixture tests run always. The check of this repository's own site is
//! ignored by default: it needs `duckdb`, and it fails while known defects
//! are open. Run it with
//!
//! ```sh
//! cargo test -p meshfox-cli --test site_check -- --ignored --nocapture
//! ```
//!
//! `MESHFOX_SITE_BIN` picks another binary to check, such as a release build.

#[path = "site_check/checker.rs"]
mod checker;

use std::path::{Path, PathBuf};
use std::process::Command;

const BASE_URL: &str = "https://meshfox.orofarne.net";

fn scratch(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("mf-site-{tag}-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(dir.join("home")).unwrap();
    dir.canonicalize().unwrap()
}

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

fn write(path: &Path, contents: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, contents).unwrap();
}

fn run(command: &mut Command) {
    let output = command.output().expect("the command starts");
    assert!(
        output.status.success(),
        "{command:?} failed:\n{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn meshfox(binary: &str, dir: &Path, home: &Path) -> Command {
    let mut command = Command::new(binary);
    command
        .current_dir(dir)
        .env("HOME", home)
        .env("MESHFOX_SERVER_SOCKET", "");
    command
}

/// The export `scripts/build-site.sh` runs, without `--sitemap-git-dates`
/// for fixtures, which are not repositories.
fn export(binary: &str, source: &Path, home: &Path, out: &Path, git_dates: bool) {
    let mut command = meshfox(binary, source, home);
    command
        .args(["static", "README.md", "--template"])
        .arg(repository().join("site-template-paper"))
        .arg("--out")
        .arg(out)
        .args([
            "--force",
            "--copy-files",
            "--recursive",
            "--sitemap",
            "--pretty-urls",
        ]);
    if git_dates {
        command.arg("--sitemap-git-dates");
    }
    println!("{command:?}");
    run(&mut command);
}

/// Exports a fixture made of `files` and returns the output directory.
fn fixture(files: &[(&str, &str)]) -> PathBuf {
    let dir = scratch("fixture");
    for (name, contents) in files {
        write(&dir.join("src").join(name), contents);
    }
    let out = dir.join("out");
    export(
        env!("CARGO_BIN_EXE_meshfox"),
        &dir.join("src"),
        &dir.join("home"),
        &out,
        false,
    );
    out
}

fn page(title: &str, extra: &str) -> String {
    format!("<!-- meshfox:canvas -->\n\n# {title}\n<!-- meshfox:node id=\"root\" -->\n\n{extra}")
}

fn file_node(id: &str, target: &str) -> String {
    format!("\n## {id}\n<!-- meshfox:node id=\"{id}\" type=\"file\" -->\n\n[{id}]({target})\n")
}

#[test]
fn a_site_with_a_nested_page_has_no_problems() {
    let home = page("Home", &file_node("nested", "docs/nested.canvas.md"));
    let nested = page(
        "Nested",
        "## Part\n<!-- meshfox:node id=\"part\" -->\n\n### A heading\n\n\
         [up](../README.md) [part](#node-part) [external](https://example.com/x)\n",
    );
    let out = fixture(&[("README.md", &home), ("docs/nested.canvas.md", &nested)]);
    assert_eq!(checker::check(&out, BASE_URL), Vec::<String>::new());
}

#[test]
fn two_documents_at_one_address_are_reported() {
    let home = page(
        "Home",
        &[
            file_node("a", "editors/README.md"),
            file_node("b", "editors/README.canvas.md"),
        ]
        .concat(),
    );
    let (a, b) = (page("A", ""), page("B", ""));
    let out = fixture(&[
        ("README.md", &home),
        ("editors/README.md", &a),
        ("editors/README.canvas.md", &b),
    ]);
    let problems = checker::check(&out, BASE_URL);
    assert!(
        problems
            .iter()
            .any(|p| p.contains("/editors/README/ is listed more than once")),
        "{problems:?}"
    );
}

#[test]
fn a_broken_link_and_anchor_are_reported_with_their_page() {
    let home = page(
        "Home",
        "[gone](https://meshfox.orofarne.net/nowhere/) [anchor](#node-nowhere) [heading](#heading-nowhere)\n",
    );
    let out = fixture(&[("README.md", &home)]);
    let problems = checker::check(&out, BASE_URL);
    for expected in [
        "index.html: missing https://meshfox.orofarne.net/nowhere/",
        "index.html: no anchor for #node-nowhere",
        "index.html: no anchor for #heading-nowhere",
    ] {
        assert!(problems.contains(&expected.to_string()), "{problems:?}");
    }
}

#[test]
fn a_file_missing_from_the_output_is_reported() {
    let home = page("Home", "");
    let out = fixture(&[("README.md", &home)]);
    assert_eq!(checker::check(&out, BASE_URL), Vec::<String>::new());
    std::fs::remove_file(out.join("style.css")).unwrap();
    let problems = checker::check(&out, BASE_URL);
    assert!(
        problems
            .iter()
            .any(|p| p.contains("missing") && p.contains("style.css")),
        "{problems:?}"
    );
}

/// A clean copy of the working tree: what is committed, with local changes on
/// top, and nothing ignored.
fn clean_copy(into: &Path) {
    let repo = repository();
    run(Command::new("git")
        .args(["clone", "--quiet", "--local"])
        .arg(&repo)
        .arg(into));
    let changed = Command::new("git")
        .current_dir(&repo)
        .args([
            "ls-files",
            "--modified",
            "--others",
            "--deleted",
            "--exclude-standard",
            "-z",
        ])
        .output()
        .unwrap();
    for name in String::from_utf8_lossy(&changed.stdout).split_terminator('\0') {
        let (from, to) = (repo.join(name), into.join(name));
        if from.is_file() {
            std::fs::create_dir_all(to.parent().unwrap()).unwrap();
            std::fs::copy(from, to).unwrap();
        } else {
            let _ = std::fs::remove_file(to);
        }
    }
}

#[test]
#[ignore = "needs duckdb, and fails while ENG-03 and broken links are open"]
fn this_repositorys_site() {
    let binary = std::env::var("MESHFOX_SITE_BIN")
        .unwrap_or_else(|_| env!("CARGO_BIN_EXE_meshfox").to_string());
    let dir = scratch("repo");
    let (source, home, out) = (dir.join("src"), dir.join("home"), dir.join("out"));
    clean_copy(&source);
    let version = Command::new(&binary).arg("--version").output().unwrap();
    println!("{}", String::from_utf8_lossy(&version.stdout).trim());
    // The tables the site shows are generated, not committed.
    run(meshfox(&binary, &source, &home).args([
        "run",
        "--canvas",
        "examples/tables.canvas.md",
        "events-parquet-source",
        "to-parquet",
    ]));
    export(&binary, &source, &home, &out, true);
    let problems = checker::check(&out, BASE_URL);
    assert!(
        problems.is_empty(),
        "{} problem(s) in {}:\n{}",
        problems.len(),
        out.display(),
        problems.join("\n")
    );
    let _ = std::fs::remove_dir_all(&dir);
}
