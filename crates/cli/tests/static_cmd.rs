//! End-to-end test for `meshfox static`: invokes the built binary against a
//! small, self-contained canvas fixture and a minimal fixture template, and
//! checks the output directory it produces — the parts unit tests inside
//! `meshfox_export` can't reach (CLI arg parsing, walking the
//! template directory, Tera rendering, asset copying, the `--out`/`--force`
//! clobber guard).

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static COUNTER: AtomicU64 = AtomicU64::new(0);

/// A fresh, not-yet-existing directory under the system temp dir — created
/// on demand by `write_file`'s `create_dir_all`, not here.
fn unique_dir(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!("meshfox-static-test-{tag}-{nanos}-{n}"))
}

fn write_file(path: &Path, contents: &str) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::write(path, contents).unwrap();
}

fn meshfox() -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_meshfox"));
    // Isolates this process from the real machine's own
    // `~/.meshfox/config.toml` — a developer with `server_socket` set for
    // daily use would otherwise have this command routed through *their*
    // external coordinator instead of a worker of its own (see
    // `validate_cmd.rs`'s `meshfox()` for the full rationale). The
    // directory doesn't need to exist: a missing global config is read as
    // "none".
    cmd.env("HOME", unique_dir("home"));
    cmd
}

const FIXTURE_CANVAS: &str = concat!(
    "<!-- meshfox:canvas -->\n",
    "# Root\n",
    "<!-- meshfox:node id=\"root\" -->\n",
    "\n",
    "## Child\n",
    "<!-- meshfox:node id=\"child\" tags=\"demo\" -->\n",
    "\n",
    "```bash name=\"build\" cache\n",
    "echo hi\n",
    "```\n",
);

#[test]
fn renders_tera_files_and_copies_other_assets() {
    let template_dir = unique_dir("template");
    write_file(
        &template_dir.join("index.html.tera"),
        "<h1>{{ site.title }}</h1>\n<p>{{ site.root.id }}: {{ site.root.html_body | safe }}</p>\n{% for n in site.root.children %}<p>{{ n.id }}: {{ n.html_body | safe }}</p>\n{% endfor %}",
    );
    write_file(&template_dir.join("style.css"), "body { color: red; }\n");

    let canvas_path = unique_dir("canvas").join("doc.canvas.md");
    write_file(&canvas_path, FIXTURE_CANVAS);

    let out_dir = unique_dir("out");

    let status = meshfox()
        .arg("static")
        .arg(&canvas_path)
        .arg("--template")
        .arg(&template_dir)
        .arg("--out")
        .arg(&out_dir)
        .status()
        .expect("failed to run meshfox");
    assert!(status.success());

    let index = std::fs::read_to_string(out_dir.join("index.html")).unwrap();
    assert!(index.contains("<h1>Root</h1>"), "{index}");
    assert!(index.contains("root:"), "{index}");
    assert!(index.contains("child:"), "{index}");
    assert!(index.contains("language-bash"), "{index}");
    assert!(
        !index.contains("name=\"build\""),
        "fence attrs should be stripped: {index}"
    );

    let css = std::fs::read_to_string(out_dir.join("style.css")).unwrap();
    assert_eq!(css, "body { color: red; }\n");

    let _ = std::fs::remove_dir_all(&template_dir);
    let _ = std::fs::remove_dir_all(canvas_path.parent().unwrap());
    let _ = std::fs::remove_dir_all(&out_dir);
}

#[test]
fn recursive_macro_partial_is_imported_but_never_rendered_as_its_own_page() {
    let template_dir = unique_dir("template-macro");
    // A `_`-prefixed file is a partial: importable via `{% import %}`, but
    // `static_cmd` must never render it as a standalone output page.
    write_file(
        &template_dir.join("_macros.html.tera"),
        "{% macro node(n) -%}\n<div id=\"node-{{ n.id }}\">{{ n.title }}{% for c in n.children %}{{ self::node(n=c) }}{% endfor %}</div>\n{%- endmacro node %}",
    );
    write_file(
        &template_dir.join("index.html.tera"),
        "{% import \"_macros.html.tera\" as macros %}{{ macros::node(n=site.root) }}",
    );

    let canvas_path = unique_dir("canvas-macro").join("doc.canvas.md");
    write_file(&canvas_path, FIXTURE_CANVAS);

    let out_dir = unique_dir("out-macro");

    let status = meshfox()
        .arg("static")
        .arg(&canvas_path)
        .arg("--template")
        .arg(&template_dir)
        .arg("--out")
        .arg(&out_dir)
        .status()
        .expect("failed to run meshfox");
    assert!(status.success());

    let index = std::fs::read_to_string(out_dir.join("index.html")).unwrap();
    // Both the root and the (recursively rendered) child must appear.
    assert!(index.contains("id=\"node-root\""), "{index}");
    assert!(index.contains("id=\"node-child\""), "{index}");
    assert!(
        !out_dir.join("_macros.html").exists(),
        "a partial must not become its own output page"
    );

    let _ = std::fs::remove_dir_all(&template_dir);
    let _ = std::fs::remove_dir_all(canvas_path.parent().unwrap());
    let _ = std::fs::remove_dir_all(&out_dir);
}

#[test]
fn template_toml_supplies_links_base_url_and_icons_but_is_never_copied_to_out() {
    let template_dir = unique_dir("template-config");
    write_file(
        &template_dir.join("index.html.tera"),
        "{% for icon in icons %}<link rel=\"{{ icon.rel }}\" href=\"{{ icon.href }}\">\n{% endfor %}{{ site.root.html_body | safe }}",
    );
    write_file(
        &template_dir.join("template.toml"),
        "api_version = 1\nlinks_base_url = \"https://example.com/repo\"\n\n[[icons]]\nrel = \"icon\"\nhref = \"favicon.ico\"\n",
    );
    // A real (if tiny) asset `icons` points at — proves `template.toml`
    // itself doesn't need to be the only new file in the template dir for
    // this to work.
    write_file(
        &template_dir.join("favicon.ico"),
        "not a real ico, just bytes",
    );

    let canvas_path = unique_dir("canvas-config").join("doc.canvas.md");
    // A plain Markdown link in the root's own body — the kind
    // `links_base_url` actually prefixes (see meshfox_export's own
    // doc comment); a literal `<a>` written directly in a template's own
    // HTML never goes through that resolution at all, so it wouldn't
    // exercise this.
    write_file(&canvas_path, "<!-- meshfox:canvas -->\n# Root\n<!-- meshfox:node id=\"root\" -->\n\n[LICENSE](./LICENSE)\n");

    let out_dir = unique_dir("out-config");

    let status = meshfox()
        .arg("static")
        .arg(&canvas_path)
        .arg("--template")
        .arg(&template_dir)
        .arg("--out")
        .arg(&out_dir)
        .status()
        .expect("failed to run meshfox");
    assert!(status.success());

    let index = std::fs::read_to_string(out_dir.join("index.html")).unwrap();
    assert!(
        index.contains(r#"<link rel="icon" href="favicon.ico">"#),
        "{index}"
    );
    // links_base_url from template.toml, not a CLI flag (static has no such flag).
    assert!(
        index.contains(r#"href="https://example.com/repo/LICENSE""#),
        "{index}"
    );

    assert!(
        out_dir.join("favicon.ico").exists(),
        "an ordinary asset icons points at is still copied verbatim"
    );
    assert!(
        !out_dir.join("template.toml").exists(),
        "template.toml is the template's own config, not one of its pages/assets"
    );

    let _ = std::fs::remove_dir_all(&template_dir);
    let _ = std::fs::remove_dir_all(canvas_path.parent().unwrap());
    let _ = std::fs::remove_dir_all(&out_dir);
}

#[test]
fn a_template_with_no_template_toml_gets_an_empty_config() {
    // Same as this file's other fixtures (no template.toml at all) — must
    // keep working exactly as before this file existed: empty `icons`,
    // no `links_base_url` prefixing.
    let template_dir = unique_dir("template-no-config");
    write_file(
        &template_dir.join("index.html.tera"),
        "icons:{% for icon in icons %}{{ icon.href }}{% endfor %}:end",
    );

    let canvas_path = unique_dir("canvas-no-config").join("doc.canvas.md");
    write_file(&canvas_path, FIXTURE_CANVAS);

    let out_dir = unique_dir("out-no-config");

    let status = meshfox()
        .arg("static")
        .arg(&canvas_path)
        .arg("--template")
        .arg(&template_dir)
        .arg("--out")
        .arg(&out_dir)
        .status()
        .expect("failed to run meshfox");
    assert!(status.success());

    let index = std::fs::read_to_string(out_dir.join("index.html")).unwrap();
    assert!(
        index.contains("icons::end"),
        "no template.toml means no icons at all: {index}"
    );

    let _ = std::fs::remove_dir_all(&template_dir);
    let _ = std::fs::remove_dir_all(canvas_path.parent().unwrap());
    let _ = std::fs::remove_dir_all(&out_dir);
}

#[test]
fn refuses_to_clobber_a_non_empty_out_dir_without_force() {
    let template_dir = unique_dir("template2");
    write_file(&template_dir.join("index.html.tera"), "{{ site.title }}");

    let canvas_path = unique_dir("canvas2").join("doc.canvas.md");
    write_file(&canvas_path, FIXTURE_CANVAS);

    let out_dir = unique_dir("out2");
    write_file(&out_dir.join("stale.txt"), "leftover");

    let without_force = meshfox()
        .arg("static")
        .arg(&canvas_path)
        .arg("--template")
        .arg(&template_dir)
        .arg("--out")
        .arg(&out_dir)
        .status()
        .expect("failed to run meshfox");
    assert!(!without_force.success());
    // The stale file must survive the refused run.
    assert!(out_dir.join("stale.txt").exists());

    let with_force = meshfox()
        .arg("static")
        .arg(&canvas_path)
        .arg("--template")
        .arg(&template_dir)
        .arg("--out")
        .arg(&out_dir)
        .arg("--force")
        .status()
        .expect("failed to run meshfox");
    assert!(with_force.success());
    assert!(out_dir.join("index.html").exists());

    let _ = std::fs::remove_dir_all(&template_dir);
    let _ = std::fs::remove_dir_all(canvas_path.parent().unwrap());
    let _ = std::fs::remove_dir_all(&out_dir);
}

// TODO.canvas.md: "Опция sitemap.xml (+ даты обновления из git)" —
// `--sitemap`'s own end-to-end behavior (unit coverage lives in
// `meshfox_export` for everything upstream of the CLI; `sitemap.xml`
// itself is generated entirely in `crates/app/src/main.rs`, so it only has
// a CLI-level test to exercise it at all).
#[test]
fn sitemap_lists_the_rendered_page_with_an_absolute_url() {
    // A directory's index.html is listed as the directory URL: hosts redirect
    // the explicit form, and a redirecting <loc> is deferred by search engines.
    let template_dir = unique_dir("template-sitemap");
    write_file(&template_dir.join("index.html.tera"), "{{ site.title }}");
    write_file(
        &template_dir.join("template.toml"),
        "api_version = 1\nbase_url = \"https://example.com/repo\"\n",
    );

    let canvas_path = unique_dir("canvas-sitemap").join("doc.canvas.md");
    write_file(&canvas_path, FIXTURE_CANVAS);

    let out_dir = unique_dir("out-sitemap");

    let status = meshfox()
        .arg("static")
        .arg(&canvas_path)
        .arg("--template")
        .arg(&template_dir)
        .arg("--out")
        .arg(&out_dir)
        .arg("--sitemap")
        .status()
        .expect("failed to run meshfox");
    assert!(status.success());

    let sitemap = std::fs::read_to_string(out_dir.join("sitemap.xml")).unwrap();
    assert!(
        sitemap.contains("<loc>https://example.com/repo/</loc>"),
        "{sitemap}"
    );
    assert!(
        !sitemap.contains("<lastmod>"),
        "no --sitemap-git-dates means no <lastmod> at all: {sitemap}"
    );

    let _ = std::fs::remove_dir_all(&template_dir);
    let _ = std::fs::remove_dir_all(canvas_path.parent().unwrap());
    let _ = std::fs::remove_dir_all(&out_dir);
}

#[test]
fn sitemap_refuses_to_run_without_a_base_url() {
    let template_dir = unique_dir("template-sitemap-no-base-url");
    write_file(&template_dir.join("index.html.tera"), "{{ site.title }}");

    let canvas_path = unique_dir("canvas-sitemap-no-base-url").join("doc.canvas.md");
    write_file(&canvas_path, FIXTURE_CANVAS);

    let out_dir = unique_dir("out-sitemap-no-base-url");

    let status = meshfox()
        .arg("static")
        .arg(&canvas_path)
        .arg("--template")
        .arg(&template_dir)
        .arg("--out")
        .arg(&out_dir)
        .arg("--sitemap")
        .status()
        .expect("failed to run meshfox");
    assert!(!status.success());
    assert!(
        !out_dir.exists() || std::fs::read_dir(&out_dir).unwrap().next().is_none(),
        "a refused run shouldn't have written anything"
    );

    let _ = std::fs::remove_dir_all(&template_dir);
    let _ = std::fs::remove_dir_all(canvas_path.parent().unwrap());
    let _ = std::fs::remove_dir_all(&out_dir);
}

#[test]
fn sitemap_git_dates_refuses_to_run_without_sitemap() {
    let template_dir = unique_dir("template-sitemap-git-dates-alone");
    write_file(&template_dir.join("index.html.tera"), "{{ site.title }}");
    write_file(
        &template_dir.join("template.toml"),
        "api_version = 1\nbase_url = \"https://example.com/repo\"\n",
    );

    let canvas_path = unique_dir("canvas-sitemap-git-dates-alone").join("doc.canvas.md");
    write_file(&canvas_path, FIXTURE_CANVAS);

    let out_dir = unique_dir("out-sitemap-git-dates-alone");

    let status = meshfox()
        .arg("static")
        .arg(&canvas_path)
        .arg("--template")
        .arg(&template_dir)
        .arg("--out")
        .arg(&out_dir)
        .arg("--sitemap-git-dates")
        .status()
        .expect("failed to run meshfox");
    assert!(!status.success());

    let _ = std::fs::remove_dir_all(&template_dir);
    let _ = std::fs::remove_dir_all(canvas_path.parent().unwrap());
    let _ = std::fs::remove_dir_all(&out_dir);
}

#[test]
fn sitemap_git_dates_sets_lastmod_from_the_canvass_own_commit_date() {
    let template_dir = unique_dir("template-sitemap-git-dates");
    write_file(&template_dir.join("index.html.tera"), "{{ site.title }}");
    write_file(
        &template_dir.join("template.toml"),
        "api_version = 1\nbase_url = \"https://example.com/repo\"\n",
    );

    // A throwaway git repo, committed once, so `git log` has exactly one,
    // known commit date to check `<lastmod>` against — proves the fix for
    // a real bug caught by hand (pairing `-C <dir>` with a pathspec that's
    // relative to the *original* cwd, not to `<dir>`, silently finds no
    // history at all rather than erroring — see `canvas_git_lastmod`'s own
    // doc comment).
    let repo_dir = unique_dir("canvas-sitemap-git-dates-repo");
    let canvas_path = repo_dir.join("doc.canvas.md");
    write_file(&canvas_path, FIXTURE_CANVAS);
    let git = |args: &[&str]| {
        let status = Command::new("git")
            .current_dir(&repo_dir)
            .args(args)
            .status()
            .expect("failed to run git");
        assert!(status.success(), "git {args:?} failed");
    };
    git(&["init", "-q"]);
    git(&["config", "user.email", "test@example.com"]);
    git(&["config", "user.name", "Test"]);
    git(&["add", "doc.canvas.md"]);
    // `--date=` alone only sets the *author* date — `canvas_git_lastmod`
    // reads `%cI`, the *committer* date, which `git commit` otherwise
    // always stamps as "now" regardless of `--date`; `GIT_COMMITTER_DATE`
    // is the only way to pin that one too.
    let status = Command::new("git")
        .current_dir(&repo_dir)
        .args([
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-q",
            "-m",
            "add doc.canvas.md",
            "--date=2020-01-02T03:04:05+00:00",
        ])
        .env("GIT_COMMITTER_DATE", "2020-01-02T03:04:05+00:00")
        .status()
        .expect("failed to run git commit");
    assert!(status.success(), "git commit failed");

    let out_dir = unique_dir("out-sitemap-git-dates");

    let status = meshfox()
        .arg("static")
        .arg(&canvas_path)
        .arg("--template")
        .arg(&template_dir)
        .arg("--out")
        .arg(&out_dir)
        .arg("--sitemap")
        .arg("--sitemap-git-dates")
        .status()
        .expect("failed to run meshfox");
    assert!(status.success());

    let sitemap = std::fs::read_to_string(out_dir.join("sitemap.xml")).unwrap();
    assert!(
        sitemap.contains("<lastmod>2020-01-02T03:04:05"),
        "{sitemap}"
    );

    let _ = std::fs::remove_dir_all(&template_dir);
    let _ = std::fs::remove_dir_all(&repo_dir);
    let _ = std::fs::remove_dir_all(&out_dir);
}

/// Tera only escapes a template whose name ends in `.html`/`.htm`/`.xml`,
/// and ours end in `.tera` — `meshfox static` turns escaping on for them
/// itself, so a title or tag with markup in it reaches the page as text.
#[test]
fn node_titles_and_tags_are_html_escaped_in_the_output() {
    let template_dir = unique_dir("template-escape");
    write_file(
        &template_dir.join("index.html.tera"),
        "<title>{{ site.root.title }}</title>{% for c in site.root.children %}<h2>{{ c.title }}</h2>{% for t in c.tags %}<i>{{ t }}</i>{% endfor %}{% endfor %}",
    );
    let canvas_path = unique_dir("canvas-escape").join("doc.canvas.md");
    write_file(
        &canvas_path,
        concat!(
            "<!-- meshfox:canvas -->\n",
            "# Root <img src=x onerror=alert(1)>\n",
            "<!-- meshfox:node id=\"root\" -->\n\n",
            "## Child <script>alert(2)</script>\n",
            "<!-- meshfox:node id=\"child\" tags=\"a<b\" -->\n",
        ),
    );
    let out_dir = unique_dir("out-escape");

    let output = meshfox()
        .args(["static"])
        .arg(&canvas_path)
        .arg("--template")
        .arg(&template_dir)
        .arg("-o")
        .arg(&out_dir)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let index = std::fs::read_to_string(out_dir.join("index"))
        .unwrap_or_else(|_| std::fs::read_to_string(out_dir.join("index.html")).unwrap());
    assert!(
        !index.contains("<img"),
        "title markup reached the page: {index}"
    );
    assert!(
        !index.contains("<script"),
        "title markup reached the page: {index}"
    );
    assert!(
        index.contains("&lt;img src=x onerror=alert(1)&gt;"),
        "{index}"
    );
    assert!(index.contains("<i>a&lt;b</i>"), "tag not escaped: {index}");

    let _ = std::fs::remove_dir_all(&template_dir);
    let _ = std::fs::remove_dir_all(canvas_path.parent().unwrap());
    let _ = std::fs::remove_dir_all(&out_dir);
}

/// Runs `meshfox static` on a one-page template whose `template.toml` is
/// `toml`, expecting it to refuse, and returns what it said on stderr.
fn static_refuses_template_toml(tag: &str, toml: &str) -> String {
    let template_dir = unique_dir(&format!("template-{tag}"));
    write_file(&template_dir.join("index.html.tera"), "{{ site.title }}");
    write_file(&template_dir.join("template.toml"), toml);
    let canvas_path = unique_dir(&format!("canvas-{tag}")).join("doc.canvas.md");
    write_file(&canvas_path, FIXTURE_CANVAS);
    let out_dir = unique_dir(&format!("out-{tag}"));

    let output = meshfox()
        .args(["static"])
        .arg(&canvas_path)
        .arg("--template")
        .arg(&template_dir)
        .arg("-o")
        .arg(&out_dir)
        .output()
        .unwrap();
    assert!(!output.status.success(), "should have been refused");
    assert!(
        !out_dir.exists(),
        "nothing should be written for a refused template"
    );

    let _ = std::fs::remove_dir_all(&template_dir);
    let _ = std::fs::remove_dir_all(canvas_path.parent().unwrap());
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn template_toml_with_an_unknown_key_is_refused() {
    let stderr =
        static_refuses_template_toml("unknown-key", "api_version = 1\nlinks_base_ulr = \"x\"\n");
    assert!(stderr.contains("links_base_ulr"), "{stderr}");
}

#[test]
fn template_toml_with_an_unknown_icon_key_is_refused() {
    let stderr = static_refuses_template_toml(
        "unknown-icon-key",
        "api_version = 1\n[[icons]]\nrel = \"icon\"\nhref = \"a.ico\"\nsize = \"16x16\"\n",
    );
    assert!(stderr.contains("size"), "{stderr}");
}

#[test]
fn template_toml_without_an_api_version_is_refused() {
    let stderr =
        static_refuses_template_toml("no-api-version", "base_url = \"https://example.com\"\n");
    assert!(stderr.contains("api_version"), "{stderr}");
}

#[test]
fn template_toml_for_another_api_version_is_refused() {
    let stderr = static_refuses_template_toml("other-api-version", "api_version = 2\n");
    assert!(stderr.contains("version 2"), "{stderr}");
}

/// `json_encode` leaves `</script>` as it is, so an edge label containing it
/// would end the `<script type="application/json">` element a template puts
/// the edges in; `script_json` writes `<`, `>` and `&` as `\uXXXX`.
#[test]
fn script_json_cannot_end_the_script_element_it_sits_in() {
    let template_dir = unique_dir("template-script-json");
    write_file(
        &template_dir.join("index.html.tera"),
        "<script id=\"d\" type=\"application/json\">{{ site.edges | script_json | safe }}</script>",
    );
    let canvas_path = unique_dir("canvas-script-json").join("doc.canvas.md");
    write_file(
        &canvas_path,
        concat!(
            "<!-- meshfox:canvas -->\n# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "## A\n<!-- meshfox:node id=\"a\" -->\n\n",
            "## B\n<!-- meshfox:node id=\"b\" -->\n",
            "<!-- meshfox:edge from=\"a\" label=\"</script><img src=x onerror=alert(9)> & more\" -->\n",
        ),
    );
    let out_dir = unique_dir("out-script-json");

    let output = meshfox()
        .args(["static"])
        .arg(&canvas_path)
        .arg("--template")
        .arg(&template_dir)
        .arg("-o")
        .arg(&out_dir)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let index = std::fs::read_to_string(out_dir.join("index.html")).unwrap();
    assert_eq!(
        index.matches("</script>").count(),
        1,
        "the element ended early: {index}"
    );
    assert!(!index.contains("<img"), "{index}");
    assert!(index.contains("\\u003c/script\\u003e\\u003cimg"), "{index}");
    // Still the same JSON once a parser has read it.
    let json = index
        .split_once("type=\"application/json\">")
        .and_then(|(_, rest)| rest.split_once("</script>"))
        .map(|(json, _)| json)
        .unwrap();
    let edges: serde_json::Value = serde_json::from_str(json).unwrap();
    let label = edges
        .as_array()
        .unwrap()
        .iter()
        .find_map(|e| e["label"].as_str())
        .unwrap();
    assert_eq!(label, "</script><img src=x onerror=alert(9)> & more");

    let _ = std::fs::remove_dir_all(&template_dir);
    let _ = std::fs::remove_dir_all(canvas_path.parent().unwrap());
    let _ = std::fs::remove_dir_all(&out_dir);
}

fn duckdb_available() -> bool {
    if let Ok(p) = std::env::var("MESHFOX_DUCKDB") {
        return Path::new(&p).exists();
    }
    let on_path = std::env::var_os("PATH")
        .map(|path| std::env::split_paths(&path).any(|d| d.join("duckdb").exists()))
        .unwrap_or(false);
    on_path
        || [
            "/opt/homebrew/bin/duckdb",
            "/usr/local/bin/duckdb",
            "/usr/bin/duckdb",
        ]
        .iter()
        .any(|p| Path::new(p).exists())
}

const TABLE_CANVAS: &str = concat!(
    "<!-- meshfox:canvas -->\n",
    "# Root\n",
    "<!-- meshfox:node id=\"root\" -->\n",
    "\n",
    "## Sales\n",
    "<!-- meshfox:node id=\"sales\" type=\"file\" display=\"table\" -->\n",
    "\n",
    "[sales.csv](sales.csv)\n",
);

/// A one-page template that prints each child's `html_body` verbatim.
fn body_template() -> PathBuf {
    let template_dir = unique_dir("template");
    write_file(
        &template_dir.join("index.html.tera"),
        "{% for n in site.root.children %}<section id=\"{{ n.id }}\">{{ n.html_body | safe }}</section>\n{% endfor %}",
    );
    template_dir
}

#[test]
fn a_table_node_is_exported_as_a_grid_of_its_first_rows() {
    if !duckdb_available() {
        eprintln!("skipping: no duckdb CLI");
        return;
    }
    let dir = unique_dir("table-canvas");
    let canvas_path = dir.join("doc.canvas.md");
    write_file(&canvas_path, TABLE_CANVAS);
    let mut csv = String::from("id,name,amount\n");
    for i in 1..=150 {
        csv.push_str(&format!("{i},name{i:03},{}\n", i * 2));
    }
    write_file(&dir.join("sales.csv"), &csv);
    let out_dir = unique_dir("out");

    let output = meshfox()
        .arg("static")
        .arg(&canvas_path)
        .arg("--template")
        .arg(body_template())
        .arg("--out")
        .arg(&out_dir)
        .output()
        .expect("failed to run meshfox");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let index = std::fs::read_to_string(out_dir.join("index.html")).unwrap();
    assert!(
        index.contains("150 rows \u{d7} 3 cols \u{b7} first 100 shown"),
        "{index}"
    );
    assert!(index.contains("<th class=\"num\">amount"), "{index}");
    assert!(index.contains("name100"), "{index}");
    assert!(
        !index.contains("name101"),
        "only the first 100 rows: {index}"
    );
    assert!(index.contains("<td class=\"num\">200</td>"), "{index}");
}

#[test]
fn a_table_without_duckdb_fails_the_export_instead_of_leaving_a_hole() {
    let dir = unique_dir("table-no-duckdb");
    let canvas_path = dir.join("doc.canvas.md");
    write_file(&canvas_path, TABLE_CANVAS);
    write_file(&dir.join("sales.csv"), "id\n1\n");
    let out_dir = unique_dir("out");

    let output = meshfox()
        // An explicit path that isn't there is reported by name, whatever
        // the machine running this test has installed.
        .env("MESHFOX_DUCKDB", "/nonexistent/duckdb")
        .arg("static")
        .arg(&canvas_path)
        .arg("--template")
        .arg(body_template())
        .arg("--out")
        .arg(&out_dir)
        .output()
        .expect("failed to run meshfox");
    assert!(
        !output.status.success(),
        "a table that can't be read must fail the export"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("table node \"sales\""), "{stderr}");
    assert!(stderr.contains("sales.csv"), "{stderr}");
    assert!(stderr.contains("/nonexistent/duckdb"), "{stderr}");
    assert!(
        !out_dir.join("index.html").exists(),
        "no half-finished page is left behind"
    );
}

#[test]
fn a_canvas_without_table_nodes_never_needs_duckdb() {
    let canvas_path = unique_dir("no-table").join("doc.canvas.md");
    write_file(&canvas_path, FIXTURE_CANVAS);
    let out_dir = unique_dir("out");

    let status = meshfox()
        .env("MESHFOX_DUCKDB", "/nonexistent/duckdb")
        .arg("static")
        .arg(&canvas_path)
        .arg("--template")
        .arg(body_template())
        .arg("--out")
        .arg(&out_dir)
        .status()
        .expect("failed to run meshfox");
    assert!(status.success());
}

#[test]
fn copies_shared_images_and_attachments_allowed_by_parent_config() {
    let dir = unique_dir("shared-files");
    write_file(
        &dir.join(".meshfox/config.toml"),
        "[files]\nallow = [\"docs\"]\n",
    );
    write_file(&dir.join("docs/sensor.svg"), "shared image bytes");
    write_file(&dir.join("docs/datasheet.txt"), "shared datasheet bytes");
    let canvas = dir.join("child/doc.canvas.md");
    write_file(&canvas, "<!-- meshfox:canvas -->\n# Root\n<!-- meshfox:node id=\"root\" -->\n\n![sensor](../docs/sensor.svg)\n\n## Datasheet\n<!-- meshfox:node id=\"file\" type=\"file\" -->\n\n[spec](../docs/datasheet.txt)\n");
    let template = dir.join("template");
    write_file(&template.join("index.html.tera"), "{{ site.root.html_body | safe }}{% for n in site.root.children %}{{ n.html_body | safe }}{% endfor %}");
    let out = dir.join("out");
    let output = meshfox()
        .arg("static")
        .arg(&canvas)
        .arg("--template")
        .arg(&template)
        .arg("--out")
        .arg(&out)
        .arg("--copy-files")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let html = std::fs::read_to_string(out.join("index.html")).unwrap();
    let copied: Vec<_> = html
        .split('"')
        .filter(|s| s.starts_with("_shared-assets/"))
        .map(|relative| {
            assert!(!relative.split('/').any(|c| c == ".."));
            std::fs::read_to_string(out.join(relative)).unwrap()
        })
        .collect();
    assert_eq!(copied.len(), 2, "{html}");
    assert!(copied.iter().any(|s| s == "shared image bytes"));
    assert!(copied.iter().any(|s| s == "shared datasheet bytes"));
    std::fs::remove_dir_all(dir).unwrap();
}

// A plain Markdown file linked from a `file` node is rendered, with
// `--copy-files --recursive`, as a document page through the same template:
// `page_kind` is "document", its body is the file's Markdown, and it gets a
// sitemap entry of its own.
#[test]
fn recursive_renders_a_plain_markdown_target_as_a_document_page() {
    let template_dir = unique_dir("template-document");
    write_file(
        &template_dir.join("index.html.tera"),
        "{{ page_kind }}|{{ root_href | safe }}|{{ site.title }}|{{ site.root.html_body | safe }}",
    );
    write_file(
        &template_dir.join("template.toml"),
        "api_version = 1\nbase_url = \"https://example.com\"\n",
    );

    let dir = unique_dir("canvas-document");
    let canvas_path = dir.join("doc.canvas.md");
    write_file(
        &canvas_path,
        "# Root\n<!-- meshfox:node id=\"root\" -->\n\n## Spec\n<!-- meshfox:node id=\"spec\" type=\"file\" -->\n\n[spec](SPEC.md)\n",
    );
    write_file(&dir.join("SPEC.md"), "# The spec\n\nHello **world**.\n");

    let out_dir = unique_dir("out-document");
    let status = meshfox()
        .arg("static")
        .arg(&canvas_path)
        .arg("--template")
        .arg(&template_dir)
        .arg("--out")
        .arg(&out_dir)
        .args(["--copy-files", "--recursive", "--sitemap"])
        .status()
        .expect("failed to run meshfox");
    assert!(status.success());

    let root = std::fs::read_to_string(out_dir.join("index.html")).unwrap();
    assert!(root.starts_with("canvas|./|Root|"), "{root}");

    let page = std::fs::read_to_string(out_dir.join("SPEC/index.html")).unwrap();
    assert!(page.starts_with("document|../|The spec|"), "{page}");
    assert!(page.contains("<strong>world</strong>"), "{page}");

    let sitemap = std::fs::read_to_string(out_dir.join("sitemap.xml")).unwrap();
    assert!(
        sitemap.contains("<loc>https://example.com/SPEC/</loc>"),
        "{sitemap}"
    );

    let _ = std::fs::remove_dir_all(&template_dir);
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&out_dir);
}

// A render failure names the real cause (Tera's own message is only
// "Failed to render '<template>'") and the page it happened on.
#[test]
fn a_template_render_error_reports_the_underlying_cause() {
    let template_dir = unique_dir("template-bad-var");
    write_file(
        &template_dir.join("index.html.tera"),
        "{{ no_such_variable }}",
    );

    let canvas_path = unique_dir("canvas-bad-var").join("doc.canvas.md");
    write_file(&canvas_path, FIXTURE_CANVAS);
    let out_dir = unique_dir("out-bad-var");

    let output = meshfox()
        .arg("static")
        .arg(&canvas_path)
        .arg("--template")
        .arg(&template_dir)
        .arg("--out")
        .arg(&out_dir)
        .output()
        .expect("failed to run meshfox");
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("no_such_variable"), "{stderr}");
    assert!(stderr.contains("doc.canvas.md"), "{stderr}");
    assert!(stderr.contains("does not provide"), "{stderr}");

    let _ = std::fs::remove_dir_all(&template_dir);
    let _ = std::fs::remove_dir_all(canvas_path.parent().unwrap());
    let _ = std::fs::remove_dir_all(&out_dir);
}

#[test]
fn page_url_matches_sitemap_for_each_recursive_template_output() {
    let dir = unique_dir("page-urls");
    let template = dir.join("template");
    write_file(
        &template.join("template.toml"),
        "api_version = 1\nbase_url = \"https://example.com/repo/\"\n",
    );
    let markup = "<link rel=\"canonical\" href=\"{{ page_url }}\">";
    write_file(&template.join("index.html.tera"), markup);
    write_file(&template.join("extra & б.html.tera"), markup);
    let canvas = dir.join("root.canvas.md");
    write_file(
        &canvas,
        "# Root\n<!-- meshfox:node id=\"root\" -->\n\n## Canvas\n<!-- meshfox:node id=\"canvas\" type=\"file\" -->\n\n[child](nested/child.canvas.md)\n\n## Document\n<!-- meshfox:node id=\"document\" type=\"file\" -->\n\n[doc](nested/spec.md)\n",
    );
    write_file(&dir.join("nested/child.canvas.md"), FIXTURE_CANVAS);
    write_file(&dir.join("nested/spec.md"), "# Spec\n\nDocument body.\n");
    let output = dir.join("out");
    let status = meshfox()
        .arg("static")
        .arg(&canvas)
        .arg("--template")
        .arg(&template)
        .arg("--out")
        .arg(&output)
        .args(["--copy-files", "--recursive", "--sitemap"])
        .status()
        .unwrap();
    assert!(status.success());
    let sitemap = std::fs::read_to_string(output.join("sitemap.xml")).unwrap();
    for slot in ["", "nested/child/", "nested/spec/"] {
        for (file, path) in [
            ("index.html", ""),
            ("extra & б.html", "extra%20%26%20%D0%B1.html"),
        ] {
            let url = format!("https://example.com/repo/{slot}{path}");
            let html = std::fs::read_to_string(output.join(format!("{slot}{file}"))).unwrap();
            let document = scraper::Html::parse_document(&html);
            let selector = scraper::Selector::parse("link[rel=canonical]").unwrap();
            assert_eq!(
                document
                    .select(&selector)
                    .next()
                    .unwrap()
                    .value()
                    .attr("href"),
                Some(url.as_str())
            );
            assert!(sitemap.contains(&format!("<loc>{url}</loc>")), "{sitemap}");
        }
    }

    // A template without base_url can explicitly omit absolute metadata.
    std::fs::remove_file(template.join("template.toml")).unwrap();
    write_file(
        &template.join("index.html.tera"),
        "{% if page_url %}unexpected{% else %}no absolute URL{% endif %}",
    );
    std::fs::remove_file(template.join("extra & б.html.tera")).unwrap();
    let status = meshfox()
        .arg("static")
        .arg(&canvas)
        .arg("--template")
        .arg(&template)
        .arg("--out")
        .arg(&output)
        .arg("--force")
        .status()
        .unwrap();
    assert!(status.success());
    assert_eq!(
        std::fs::read_to_string(output.join("index.html")).unwrap(),
        "no absolute URL"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn static_autoescape_preserves_slashes_but_escapes_html_delimiters() {
    let dir = unique_dir("slash-escaping");
    let template = dir.join("template");
    write_file(
        &template.join("index.html.tera"),
        "<link href=\"{{ page_url }}\" type=\"{{ icons[0].type }}\"><p>{{ site.title }}</p>",
    );
    write_file(
        &template.join("template.toml"),
        "api_version = 1\nbase_url = \"https://example.com\"\n[[icons]]\nrel = \"icon\"\nhref = \"icon.png\"\ntype = \"image/png\"\n",
    );
    let canvas = dir.join("doc.canvas.md");
    write_file(
        &canvas,
        "# A & <b>\"quoted\" 'single' / текст\n<!-- meshfox:node id=\"root\" -->\n",
    );
    let out = dir.join("out");
    let result = meshfox()
        .arg("static")
        .arg(&canvas)
        .arg("--template")
        .arg(&template)
        .arg("--out")
        .arg(&out)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let html = std::fs::read_to_string(out.join("index.html")).unwrap();
    assert_eq!(
        html,
        "<link href=\"https://example.com/\" type=\"image/png\"><p>A &amp; &lt;b&gt;&quot;quoted&quot; &#x27;single&#x27; / текст</p>"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn pretty_urls_changes_links_between_pages_but_not_the_files_written() {
    let template_dir = unique_dir("template-pretty-urls");
    write_file(
        &template_dir.join("index.html.tera"),
        "{{ site.root.html_body | safe }}{% for n in site.root.children %}{% if n.target %}target={{ n.target | safe }}{% endif %}{% endfor %}|{{ page_url }}",
    );
    write_file(
        &template_dir.join("template.toml"),
        "api_version = 1\nbase_url = \"https://example.com\"\n",
    );

    let dir = unique_dir("canvas-pretty-urls");
    let canvas_path = dir.join("doc.canvas.md");
    write_file(
        &canvas_path,
        concat!(
            "<!-- meshfox:canvas -->\n",
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "[sec](guide.canvas.md?v=1#sec)\n\n",
            "## Spec\n<!-- meshfox:node id=\"spec\" type=\"file\" -->\n\n[spec](SPEC.md)\n",
        ),
    );
    write_file(
        &dir.join("guide.canvas.md"),
        concat!(
            "<!-- meshfox:canvas -->\n",
            "# Guide\n<!-- meshfox:node id=\"root\" -->\n\n",
            "[back](doc.canvas.md) [here](guide.canvas.md#sec)\n",
        ),
    );
    write_file(&dir.join("SPEC.md"), "# Spec\n\n[up](doc.canvas.md)\n");

    for pretty in [false, true] {
        let out_dir = unique_dir("out-pretty-urls");
        let mut cmd = meshfox();
        cmd.arg("static")
            .arg(&canvas_path)
            .arg("--template")
            .arg(&template_dir)
            .arg("--out")
            .arg(&out_dir)
            .args(["--copy-files", "--recursive", "--sitemap"]);
        if pretty {
            cmd.arg("--pretty-urls");
        }
        assert!(cmd.status().expect("failed to run meshfox").success());

        let index = if pretty { "" } else { "index.html" };
        let read = |rel: &str| std::fs::read_to_string(out_dir.join(rel)).unwrap();
        let root = read("index.html");
        let guide = read("guide/index.html");
        let spec = read("SPEC/index.html");
        for (page, want) in [
            (&root, format!("href=\"guide/{index}?v=1#node-sec\"")),
            (&root, format!("target=SPEC/{index}")),
            (&guide, format!("href=\"../{index}\"")),
            (&guide, format!("href=\"./{index}#node-sec\"")),
            (&spec, format!("href=\"../{index}\"")),
        ] {
            assert!(page.contains(&want), "{want} missing from {page}");
        }
        assert!(guide.contains("|https://example.com/guide/"), "{guide}");
        assert!(read("sitemap.xml").contains("<loc>https://example.com/guide/</loc>"));
        let _ = std::fs::remove_dir_all(&out_dir);
    }

    let _ = std::fs::remove_dir_all(&template_dir);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The canvas's own problem, not only that its worker didn't start.
#[test]
fn a_linked_canvas_that_does_not_parse_says_why() {
    let template_dir = unique_dir("template");
    write_file(&template_dir.join("index.html.tera"), "{{ site.title }}");
    let dir = unique_dir("canvas");
    write_file(
        &dir.join("doc.canvas.md"),
        "<!-- meshfox:canvas -->\n# Root\n<!-- meshfox:node id=\"root\" -->\n\n\
         ## Other\n<!-- meshfox:node id=\"other\" type=\"file\" -->\n\n[other](./other.canvas.md)\n",
    );
    write_file(
        &dir.join("other.canvas.md"),
        "<!-- meshfox:canvas -->\n# Other\n<!-- meshfox:node id=\"root\" -->\n\n\
         ## Bad\n<!-- meshfox:node id=\"bad\" type=\"link\" -->\n\nno link here\n",
    );

    let output = meshfox()
        .args(["static"])
        .arg(dir.join("doc.canvas.md"))
        .arg("--template")
        .arg(&template_dir)
        .arg("--out")
        .arg(unique_dir("out"))
        .args(["--copy-files", "--recursive"])
        .env("MESHFOX_SERVER_SOCKET", "")
        .output()
        .unwrap();

    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("other.canvas.md"), "{stderr}");
    assert!(stderr.contains("link node \"bad\""), "{stderr}");
}

#[test]
fn paper_turns_a_node_that_is_one_link_into_a_link_row() {
    let dir = unique_dir("canvas-link-row");
    let canvas_path = dir.join("README.canvas.md");
    write_file(
        &canvas_path,
        concat!(
            "<!-- meshfox:canvas -->\n",
            "# Root\n",
            "<!-- meshfox:node id=\"root\" -->\n\n",
            "## Get started\n",
            "<!-- meshfox:node id=\"single\" type=\"file\" -->\n\n",
            "[Run your first canvas](./other.canvas.md#first)\n\n",
            "## Homepage\n",
            "<!-- meshfox:node id=\"external\" type=\"link\" -->\n\n",
            "[Homepage](https://example.com/)\n\n",
            "## Captioned\n",
            "<!-- meshfox:node id=\"captioned\" type=\"file\" -->\n\n",
            "[Other](./other.canvas.md)\n\nAnd something about it.\n\n",
            "## Missing\n",
            "<!-- meshfox:node id=\"missing\" type=\"file\" -->\n\n",
            "[Gone](./gone.md)\n\n",
            "## Parent\n",
            "<!-- meshfox:node id=\"parent\" type=\"file\" -->\n\n",
            "[Other](./other.canvas.md)\n\n",
            "### Text with a link\n",
            "<!-- meshfox:node id=\"text\" -->\n\n",
            "[Other](./other.canvas.md)\n",
        ),
    );
    write_file(
        &dir.join("other.canvas.md"),
        "<!-- meshfox:canvas -->\n# Other\n<!-- meshfox:node id=\"root\" -->\n\n## First\n<!-- meshfox:node id=\"first\" -->\n\nHi.\n",
    );
    let template = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../site-template-paper");

    for (pretty, address) in [
        (false, "other/index.html#node-first"),
        (true, "other/#node-first"),
    ] {
        let out_dir = unique_dir("out-link-row");
        let mut command = meshfox();
        command
            .arg("static")
            .arg(&canvas_path)
            .arg("--template")
            .arg(&template)
            .arg("-o")
            .arg(&out_dir)
            .args(["--copy-files", "--recursive"]);
        if pretty {
            command.arg("--pretty-urls");
        }
        let output = command.output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let page = std::fs::read_to_string(out_dir.join("index.html")).unwrap();
        let section = |id: &str| {
            let start = page.find(&format!("id=\"node-{id}\"")).expect(id);
            let rest = &page[start..];
            // Up to the node's own closing tag, or its first child.
            &rest[..rest
                .find("</section>")
                .unwrap_or(rest.len())
                .min(rest.find("<section").unwrap_or(rest.len()))
                .min(rest.find("<details").unwrap_or(rest.len()))]
        };

        let single = section("single");
        assert!(
            single.contains(&format!(
                "<a class=\"section-label\" href=\"{address}\">Get started</a>"
            )),
            "{single}"
        );
        assert!(single.contains("Run your first canvas</p>"), "{single}");
        assert!(!single.contains("node-body"), "{single}");

        let external = section("external");
        assert!(
            external.contains("target=\"_blank\"") && external.contains("↗"),
            "{external}"
        );
        // The link's text only repeats the title.
        assert!(!external.contains("link-row-label"), "{external}");

        for id in ["captioned", "missing", "parent", "text"] {
            let other = section(id);
            assert!(other.contains("node-body"), "{id}: {other}");
            assert!(!other.contains("link-mark"), "{id}: {other}");
        }
        let _ = std::fs::remove_dir_all(&out_dir);
    }
    let _ = std::fs::remove_dir_all(&dir);
}
