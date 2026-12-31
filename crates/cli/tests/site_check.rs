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

#[derive(Clone, Copy, PartialEq)]
enum Entry {
    /// A fixture's `README.md`; it isn't a repository, so no git dates.
    Fixture,
    /// What `scripts/build-site.sh` publishes today.
    Readme,
    /// The new home page.
    Site,
}

const SITE_ROUTES: &str = "[routes]\n\
    \"PROJECT.canvas.md\" = \"project\"\n\
    \"docs/interfaces/vscode.canvas.md\" = \"docs/interfaces/vscode\"\n\
    \"editors/vscode/README.md\" = \"docs/interfaces/vscode/extension\"\n\
    \"editors/vscode/README.canvas.md\" = \"project/vscode\"\n";

/// The export `scripts/build-site.sh` runs, from the given entry point.
fn export(binary: &str, source: &Path, home: &Path, out: &Path, entry: Entry) {
    let mut command = meshfox(binary, source, home);
    command
        .args([
            "static",
            if entry == Entry::Site {
                "SITE.canvas.md"
            } else {
                "README.md"
            },
            "--template",
        ])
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
    if entry != Entry::Fixture {
        command.arg("--sitemap-git-dates");
    }
    if entry == Entry::Site {
        // The two README files of the VS Code extension clash without it.
        let routes = home.join("routes.toml");
        write(&routes, SITE_ROUTES);
        command.arg("--routes").arg(routes);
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
        Entry::Fixture,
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
fn a_repeated_sitemap_url_is_reported() {
    let out = fixture(&[("README.md", &page("Home", ""))]);
    let path = out.join("sitemap.xml");
    let sitemap = std::fs::read_to_string(&path).unwrap();
    let entry = sitemap
        .split_inclusive("</url>\n")
        .next()
        .and_then(|head| head.find("  <url>").map(|at| head[at..].to_string()))
        .unwrap();
    write(&path, &sitemap.replace(&entry, &entry.repeat(2)));
    let problems = checker::check(&out, BASE_URL);
    assert_eq!(
        problems,
        [format!("sitemap.xml: {BASE_URL}/ is listed more than once")]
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

/// Exports `files` with `routes`, returning the run's result and the output
/// directory.
fn routed(
    files: &[(&str, &str)],
    routes: &str,
    template: &str,
    pretty: bool,
) -> (std::process::Output, PathBuf) {
    let dir = scratch("routes");
    for (name, contents) in files {
        write(&dir.join("src").join(name), contents);
    }
    write(&dir.join("src/routes.toml"), routes);
    let out = dir.join("out");
    let mut command = meshfox(
        env!("CARGO_BIN_EXE_meshfox"),
        &dir.join("src"),
        &dir.join("home"),
    );
    command
        .args(["static", "README.md", "--template"])
        .arg(repository().join(template))
        .arg("--out")
        .arg(&out)
        .args(["--copy-files", "--recursive", "--routes", "routes.toml"]);
    if template == "site-template-paper" {
        command.arg("--sitemap");
    }
    if pretty {
        command.arg("--pretty-urls");
    }
    (command.output().unwrap(), out)
}

fn stderr(output: &std::process::Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// The three VS Code documents of this repository, two of which would share
/// one address.
fn three_readmes() -> Vec<(&'static str, String)> {
    let home = page(
        "Home",
        &[
            file_node("overview", "docs/vscode.canvas.md"),
            file_node("extension", "editors/vscode/README.md"),
            file_node("development", "editors/vscode/README.canvas.md"),
        ]
        .concat(),
    );
    let overview = page(
        "Overview",
        "## Config\n<!-- meshfox:node id=\"config\" -->\n\n\
         [extension](../editors/vscode/README.md#setup) \
         [development](../editors/vscode/README.canvas.md#build) \
         [source](https://github.com/orofarne/meshfox/blob/main/README.md) \
         [code](../editors/vscode/main.ts)\n",
    );
    let extension = "# Extension\n\n## Setup\n\n\
                     [overview](../../docs/vscode.canvas.md#config)\n";
    let development = page(
        "Development",
        "## Build\n<!-- meshfox:node id=\"build\" -->\n\n[home](../../README.md)\n",
    );
    vec![
        ("README.md", home),
        ("docs/vscode.canvas.md", overview),
        ("editors/vscode/README.md", extension.to_string()),
        ("editors/vscode/README.canvas.md", development),
        ("editors/vscode/main.ts", "export {}\n".to_string()),
    ]
}

fn borrowed<'a>(files: &'a [(&'static str, String)]) -> Vec<(&'a str, &'a str)> {
    files.iter().map(|(n, c)| (*n, c.as_str())).collect()
}

const VSCODE_ROUTES: &str = "[routes]\n\
    \"docs/vscode.canvas.md\" = \"docs/interfaces/vscode/\"\n\
    \"editors/vscode/README.md\" = \"docs/interfaces/vscode/extension\"\n\
    \"editors/vscode/README.canvas.md\" = \"project/vscode\"\n";

#[test]
fn documents_that_clash_are_refused_before_anything_is_written() {
    let files = three_readmes();
    let (output, out) = routed(&borrowed(&files), "", "site-template-paper", true);
    assert!(!output.status.success());
    let message = stderr(&output);
    assert!(
        message.contains("editors/vscode/README.md")
            && message.contains("editors/vscode/README.canvas.md")
            && message.contains("editors/vscode/README/index.html"),
        "{message}"
    );
    assert!(!out.exists(), "something was written");
}

#[test]
fn routes_move_pages_and_every_address_follows() {
    let files = three_readmes();
    for pretty in [true, false] {
        let (output, out) = routed(
            &borrowed(&files),
            VSCODE_ROUTES,
            "site-template-paper",
            pretty,
        );
        assert!(output.status.success(), "{}", stderr(&output));
        assert_eq!(checker::check(&out, BASE_URL), Vec::<String>::new());
        let index = if pretty { "" } else { "index.html" };
        let read = |path: &str| std::fs::read_to_string(out.join(path)).unwrap();
        let overview = read("docs/interfaces/vscode/index.html");
        for link in [
            format!("href=\"extension/{index}#setup\""),
            format!("href=\"../../../project/vscode/{index}#node-build\""),
            "href=\"https://github.com/orofarne/meshfox/blob/main/README.md\"".to_string(),
        ] {
            let link = link.replace('/', "&#x2F;");
            let plain = link.replace("&#x2F;", "/");
            assert!(
                overview.contains(&link) || overview.contains(&plain),
                "{plain} not in:\n{overview}"
            );
        }
        let extension = read("docs/interfaces/vscode/extension/index.html");
        assert!(extension.contains("#node-config"), "{extension}");
        let sitemap = read("sitemap.xml");
        for url in [
            "/docs/interfaces/vscode/",
            "/docs/interfaces/vscode/extension/",
            "/project/vscode/",
        ] {
            assert!(
                sitemap.contains(&format!("<loc>{BASE_URL}{url}</loc>")),
                "{sitemap}"
            );
        }
    }
}

#[test]
fn routes_work_with_another_template() {
    let files = three_readmes();
    let (output, out) = routed(&borrowed(&files), VSCODE_ROUTES, "site-template", true);
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(out.join("project/vscode/index.html").is_file());
    assert!(!out.join("editors").exists());
}

#[test]
fn a_route_cannot_leave_the_site_move_the_root_or_take_anothers_place() {
    let files = three_readmes();
    for (route, expected) in [
        (
            "\"docs/vscode.canvas.md\" = \"../up\"",
            "not a directory below",
        ),
        (
            "\"docs/vscode.canvas.md\" = \"/abs\"",
            "not a directory below",
        ),
        ("\"docs/vscode.canvas.md\" = \".\"", "not a directory below"),
        ("\"README.md\" = \"home\"", "stays at the root"),
        ("\"missing.md\" = \"x\"", "missing.md"),
        // One directory or two, depending on the file system.
        (
            "\"docs/vscode.canvas.md\" = \"Project/other\"",
            "differ only in case",
        ),
        // A page where the template's own stylesheet goes.
        (
            "\"docs/vscode.canvas.md\" = \"style.css\"",
            "needs as a directory",
        ),
    ] {
        let routes = format!(
            "[routes]\n{route}\n\
            \"editors/vscode/README.canvas.md\" = \"project/vscode\"\n"
        );
        let (output, out) = routed(&borrowed(&files), &routes, "site-template-paper", true);
        assert!(!output.status.success(), "{route} was accepted");
        assert!(
            stderr(&output).contains(expected),
            "{route}: {}",
            stderr(&output)
        );
        assert!(!out.exists(), "{route}: something was written");
    }
}

#[test]
fn a_route_adds_no_page() {
    let home = page("Home", "");
    let other = page("Other", "");
    let (output, out) = routed(
        &[("README.md", &home), ("other.canvas.md", &other)],
        "[routes]\n\"other.canvas.md\" = \"other\"\n",
        "site-template-paper",
        true,
    );
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(stderr(&output).contains("no page of this site links to it"));
    assert!(!out.join("other").exists());
}

#[test]
fn a_document_page_has_githubs_heading_ids() {
    let home = page(
        "Home",
        &[
            file_node("guide", "GUIDE.md"),
            "\n## Links\n<!-- meshfox:node id=\"links\" -->\n\n\
             [view](./GUIDE.md#nodeview) [again](./GUIDE.md#setup-1) \
             [title](./GUIDE.md#guide)\n"
                .to_string(),
        ]
        .concat(),
    );
    let guide = "# Guide\n\n## NodeView\n\n## Setup\n\n## Setup\n\n\
                 ## Guide\n\n## The `run` command\n\n[up](#nodeview)\n";
    let out = fixture(&[("README.md", &home), ("GUIDE.md", guide)]);
    assert_eq!(checker::check(&out, BASE_URL), Vec::<String>::new());
    let html = std::fs::read_to_string(out.join("GUIDE/index.html")).unwrap();
    for id in [
        "guide",
        "nodeview",
        "setup",
        "setup-1",
        "guide-1",
        "the-run-command",
    ] {
        assert_eq!(
            html.matches(&format!(" id=\"{id}\"")).count(),
            1,
            "{id}:\n{html}"
        );
    }
    assert!(html.contains(" id=\"node-document\""), "{html}");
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

/// Exports a clean copy of this repository from `entry` and checks it.
fn check_repository(entry: Entry) -> (PathBuf, Vec<String>) {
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
    export(&binary, &source, &home, &out, entry);
    let problems = checker::check(&out, BASE_URL);
    (out, problems)
}

fn assert_no_problems(out: &Path, problems: &[String]) {
    assert!(
        problems.is_empty(),
        "{} problem(s) in {}:\n{}",
        problems.len(),
        out.display(),
        problems.join("\n")
    );
}

#[test]
#[ignore = "needs duckdb, and fails while the README clash and broken links are open"]
fn this_repositorys_site() {
    let (out, problems) = check_repository(Entry::Readme);
    assert_no_problems(&out, &problems);
}

#[test]
#[ignore = "needs duckdb, and fails while links in some examples are broken"]
fn the_new_entry_site() {
    let (out, problems) = check_repository(Entry::Site);
    for entry in std::fs::read_dir(repository().join("examples")).unwrap() {
        let name = entry.unwrap().file_name().to_string_lossy().into_owned();
        if let Some(stem) = name.strip_suffix(".canvas.md") {
            let page = out.join("examples").join(stem).join("index.html");
            assert!(page.is_file(), "no page for examples/{name}");
        }
    }
    assert_no_problems(&out, &problems);
}
