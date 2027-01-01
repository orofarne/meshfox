//! Pure `Canvas` -> static-site data transform: turns a parsed (and, if the
//! caller wants includes spliced in, already `include::resolve`d) canvas
//! into a plain, serializable `SiteData` a template can render — a
//! recursive tree mirroring the canvas's own node nesting (`SiteData.root`,
//! `NodeView.children`), every node's Markdown body already turned into
//! HTML.
//!
//! No I/O and no templating happens here (that's `meshfox_cli`'s job, via
//! Tera) — this module only computes data, so it can be unit-tested.
//!
//! Deliberately **not** a port of `layout.rs`/`web/src/autolayout.ts`: an
//! earlier version of this module pre-computed an x/y/width/height for
//! every node (estimating a Markdown body's rendered height from its raw
//! source text) the same way those two do, for the same "canvas" look —
//! but no heuristic can get a text-height guess right in general, and a
//! wrong one means a node's box just comes out the wrong size, either
//! cutting content off or leaving dead space below it. A browser already
//! does real layout for free, so a node with no *real*, authored
//! `x`/`y`/`width`/`height` in the source file now gets none of those
//! fields at all here (`NodeView.position` is `None`) — the template
//! renders it as an ordinary nested HTML element and lets CSS flow lay it
//! out and size it from its actual content. A node that *does* have all
//! four real values keeps them exactly (`NodeView.position` is `Some`) —
//! that's the author's own explicit canvas layout, untouched.
//!
//! `site-template/`'s own rendering strategy layers on top of this plain
//! tree (not computed here — it's pure CSS, no measurement needed): root's
//! own row stacks its direct children (depth 0/1) in one column with only a
//! small nudge per level, same document-outline convention
//! `web/src/autolayout.ts` calls `ROOT_CHILD_INDENT`; every deeper node
//! renders its own children beside itself in a flex row instead, branching
//! right the way `autolayout.ts`'s `placeRightward` does — but as plain CSS
//! flow, not a JS-measured position. `NodeView.depth` (real tree depth, not
//! to be confused with `level`, the Markdown heading level) is what lets the
//! template's CSS tell root/depth-1 (stacked below, small nudge) apart from
//! depth ≥2 (branches right of its own real parent).
//!
//! `SiteData.edges` carries both structural and extra edges, including
//! authored route metadata. A template may draw ordinary structural
//! connectors with CSS (`site-template/`) or draw them all in SVG
//! (`site-template-archive/`). Browser measurement supplies endpoints after
//! the layout is known.
//!
//! Local-file references (`build`'s `canvas_dir`/`links_base_url` parameters) get
//! three different treatments, matching how the web UI already resolves
//! them (`crates/server/src/lib.rs`'s `serve_canvas_relative_file`/
//! `get_node_file_content`) or, where a live server has no static
//! equivalent, the closest static substitute:
//!   - a Markdown `![image](relative/path)` is read from disk (confined to
//!     `canvas_dir`, same boundary check the server uses) and queued as an
//!     `Asset` for the caller to copy alongside the rendered HTML; its `src`
//!     is rewritten to that copy's path. This is what a browser hitting the
//!     live server got for free by just resolving the URL against the
//!     page — a static export has to bring the bytes with it instead.
//!   - a `file`-type node's `display="code"` preview — client-side
//!     `FileCodePreview.tsx`, fetching `GET /api/nodes/:id/file-content` —
//!     has no live route to fetch from once static, so its target's content
//!     is read once at build time and inlined directly into the HTML
//!     (same confinement boundary, same binary-sniff/size-cap as the
//!     server route — see `render_file_code`).
//!   - a `file`-type node's `display="table"` preview — an interactive grid
//!     in the live UI, backed by the worker's `duckdb` — becomes a plain
//!     HTML `<table>` of the table's first `TABLE_PREVIEW_ROWS` rows with a
//!     "N rows × M cols" caption (see `render_file_table`). Unlike a code
//!     preview this can't be read here: the caller fetches it through the
//!     worker ahead of time (`NodePreviews::tables`) and refuses to export at
//!     all when it can't (no `duckdb`, an unreadable file) — a table is never
//!     silently replaced by a placeholder.
//!   - anything else relative (a plain Markdown link, or a `file`/`link`
//!     node's own target when *not* `display="code"`/`"table"`) is left untouched
//!     unless `links_base_url` is set, in which case it's prefixed with it —
//!     these were never resolved through the canvas's own directory to
//!     begin with (an ordinary link can point anywhere, including outside
//!     `canvas_dir`), so there's nothing here to copy; `links_base_url` is the
//!     escape hatch for "this needs to resolve against wherever the source
//!     lives" instead — distinct from the site's own `base_url`
//!     (`TemplateConfig::base_url`/`--sitemap`'s own `<loc>` prefix in
//!     `crates/app/src/main.rs`, which never reaches this module at all):
//!     the two can differ, e.g. this repo's own canvases publish as plain
//!     Markdown on GitHub, not alongside the static site built from them.

mod ansi;
mod heading_ids;

use meshfox_core::canvas::{ArrowEnd, Canvas, FileDisplay, Node, NodeType};
use serde::Serialize;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize)]
pub struct SiteData {
    pub title: String,
    /// The canvas's own node tree — always exactly one root (a parsed
    /// `Canvas` guarantees this; see `mdcanvas::parse`'s "single root"
    /// check).
    pub root: NodeView,
    /// Structural and extra edges with authored labels/routes, available to
    /// templates that draw their own connectors.
    pub edges: Vec<EdgeView>,
    /// The id of a plain Markdown page's title heading; `None` for a canvas.
    pub title_anchor: Option<String>,
}

impl SiteData {
    /// Depth-first search for `id` in the tree — mainly for tests, but a
    /// generically reasonable thing for a caller to want too (this module
    /// doesn't keep a flat id->node index anywhere else).
    pub fn find(&self, id: &str) -> Option<&NodeView> {
        self.root.find(id)
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct LinkRow {
    /// The link's opening `<a …>` tag, with the address (and new-tab
    /// attributes) that `html_body` has for it. Already escaped.
    pub open_tag: String,
    /// The link's text, unless it only repeats the node's title.
    pub label: Option<String>,
    /// Leaves the site: another scheme or host.
    pub external: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct NodeView {
    pub id: String,
    pub title: String,
    pub level: u8,
    /// Real tree depth (root is `0`), computed from the canvas's actual
    /// `parent` links — not the same as `level` above, which is only the
    /// Markdown heading level and can diverge from tree depth (an explicit
    /// `parent=` attribute can reparent a node past the heading ceiling; see
    /// `mdcanvas`'s `insert_child_node_past_heading_ceiling*` tests). Lets a
    /// template treat the root and its direct children (depth ≤1) differently
    /// from deeper nodes — `site-template/` stacks the former in one column
    /// and branches the latter to the right (see the module doc comment);
    /// `site-template-archive/` only exposes it as a `data-depth` attribute.
    pub depth: u32,
    /// `"text"` | `"file"` | `"link"` | `"group"` | `"include"` — see
    /// `NodeType::as_str`. In practice `"include"` never appears in a
    /// `SiteData` built from an already `include::resolve`d canvas (an
    /// include node becomes a `group` or `text` node once resolved — see
    /// `meshfox_core::include`'s module docs) — this module doesn't resolve
    /// includes itself, so it's left as a possible value for a caller that
    /// passes a raw, unresolved canvas.
    pub node_type: &'static str,
    /// `Some` only when the source had all four of `x`/`y`/`width`/
    /// `height` — the author's own explicit canvas layout, rendered at
    /// exactly those pixels. `None` (the common case) means: no inline
    /// position/size at all, render as an ordinary flowed element and let
    /// the browser size it from its real content. See the module doc
    /// comment.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub position: Option<Position>,
    /// Coordinates exactly as authored on this node, before group-relative
    /// positions are resolved. A spatial group can use these even when the
    /// group itself has no absolute anchor on the outer canvas.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub authored_position: Option<Position>,
    /// Direct children all have authored boxes, so a template may display
    /// them inside this node's own coordinate system.
    pub spatial_children: bool,
    /// The node's own explicit `color`, or a fallback derived from its
    /// tags against the document's `meshfox:tag-color` defaults — whatever
    /// `node.effective_color` already resolved to (`meshfox_core::tag_colors`).
    /// `None` when neither applies, or the caller never annotated it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    pub tags: Vec<String>,
    /// `node.text` rendered to HTML (GFM-flavored Markdown, meshfox's own
    /// fence attributes stripped down to a bare language token first — see
    /// `meshfox_core::fence::strip_fence_attrs`). Always empty for a `group` node,
    /// which never has a body.
    pub html_body: String,
    /// `file`/`link` node target (path or URL); `None` for every other type.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    /// `Some` when all this node shows is one link, so a template may make
    /// the whole row that link instead of a heading and a body.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link_row: Option<LinkRow>,
    /// Whether folding could hide anything about this node at all — a
    /// title-only node (see `is_title_only_node`) with no children has no
    /// body to hide and no subtree to collapse, so the template renders it
    /// as a plain element with no disclosure control. Every other node
    /// (real body content, or at least one child) is always `true` here
    /// regardless of its own `folded` state. A childless node whose body is
    /// one or two plain lines (see `is_short_body_node`) isn't foldable
    /// either. Mirrors `web/src/App.tsx`'s `canFold`.
    pub foldable: bool,
    /// This node's default fold state on first render — `true` starts its
    /// `<details>` closed (see `site-template/_macros.html.tera`), hiding
    /// its own body and its whole `children` subtree until a reader clicks
    /// it open; purely a client-side starting point; a reader's own
    /// clicks aren't written back here (there's no build step to write
    /// them back into). Always `false` when `foldable` is `false` — see
    /// that field's own doc comment. Mirrors `web/src/App.tsx`'s
    /// `resolveDefaultFold`, computed once for the whole tree by
    /// `resolve_default_fold`.
    pub folded: bool,
    /// This node's direct structural children, in document order — the
    /// whole tree hangs off `SiteData.root` through this field; a template
    /// walks it with a recursive macro (see `site-template/`).
    pub children: Vec<NodeView>,
}

impl NodeView {
    /// Depth-first search for `id` in this node or any descendant — see
    /// `SiteData::find`, which this backs.
    pub fn find(&self, id: &str) -> Option<&NodeView> {
        if self.id == id {
            return Some(self);
        }
        self.children.iter().find_map(|c| c.find(id))
    }
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct Position {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// A structural or extra edge with the route attributes a site template needs.
#[derive(Debug, Clone, Serialize)]
pub struct EdgeView {
    pub from: String,
    pub to: String,
    pub kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    pub label_at: Option<u16>,
    pub source_side: Option<&'static str>,
    pub target_side: Option<&'static str>,
    pub via: Vec<meshfox_core::canvas::RoutePoint>,
    pub style: &'static str,
    pub arrow_start: bool,
    pub arrow_end: bool,
}

/// A local file `build` read off disk that the caller (`meshfox_cli`) needs
/// to copy alongside the rendered HTML for a relative image reference to
/// actually resolve — see the module doc comment. Not part of `SiteData`:
/// a `PathBuf` doesn't serialize usefully for Tera, and no template needs
/// to enumerate these itself, only the CLI's own file-copy step does.
#[derive(Debug, Clone)]
pub struct Asset {
    /// Absolute source path authorized by the current canvas's FileAccess.
    pub source: PathBuf,
    /// Destination path relative to the site's output root, using forward
    /// slashes regardless of host OS — also what the rendered HTML's `src`
    /// now points to.
    pub dest_rel: String,
    /// Worker source `(base, path)` for assets outside the canvas directory.
    /// Included assets use their actual asset_base and a relative path;
    /// configured shared assets use the main canvas base and an absolute
    /// source path. The worker validates both the base and FileAccess.
    pub include_asset: Option<(String, String)>,
}

/// Builds a `SiteData` from `canvas` (its node tree, each node's body
/// rendered to HTML), plus every `Asset` (local image) it needs copied
/// alongside the rendered HTML.
///
/// `canvas_dir` is the directory the canvas file itself lives in — the same
/// root a relative image/file reference resolves against, confined the same
/// way the server confines it (see module docs). `links_base_url`, if set, is
/// prefixed onto whatever relative reference is left over (see module
/// docs) — pass `None` for a self-contained site meant to be opened as-is.
pub fn build(
    canvas: &Canvas,
    canvas_dir: &Path,
    links_base_url: Option<&str>,
) -> (SiteData, Vec<Asset>) {
    build_with_previews(canvas, canvas_dir, links_base_url, None)
}

/// Same as `build`, but every `display="code"` file-node's content and every
/// `display="table"` file-node's rows are taken from `previews` (keyed by node
/// id) instead of read off local disk — see `NodePreviews`/
/// `RenderCtx::previews`. Pass `None` for exactly `build`'s own behavior
/// (local disk, `meshfox_core::file_read::preview`, and a plain link for a table,
/// which has no local reader); pass `Some(..)` once every such node has
/// already been fetched through a worker (`meshfox static`/`meshfox pdf`) —
/// a node with no entry renders the same fallback link
/// `file_read::preview` returning `Err` produces locally, never a silent disk
/// read.
pub fn build_with_previews(
    canvas: &Canvas,
    canvas_dir: &Path,
    links_base_url: Option<&str>,
    previews: Option<&NodePreviews>,
) -> (SiteData, Vec<Asset>) {
    // `copy_files`/`recursive` both `false` means `root_canvas_path`/`""`
    // (the root's own slot) are never actually consulted (no `file`-node
    // target is ever treated as a possible canvas link at all — see
    // `build_node_view`'s own branch on `ctx.copy_files`), so any value
    // here is equally inert — `canvas_dir` itself is as good as any.
    let root_canvas_path = canvas_dir.to_path_buf();
    let (site, assets, _canvas_links) = build_for_static_export(
        canvas,
        canvas_dir,
        &root_canvas_path,
        "",
        links_base_url,
        previews,
        false,
        false,
    )
    .unwrap_or_else(|errors| {
        unreachable!("copy_files=false never produces a CopyFilesTargetError, got {errors:?}")
    });
    (site, assets)
}

/// Same as `build_with_previews`, but also handles `--copy-files`
/// (`copy_files: true`) and, on top of that, `--recursive` (`recursive:
/// true`, meaningless unless `copy_files` is also `true` — enforced by the
/// caller, not here):
///
/// - `copy_files: true` alone: a `file`-node's own `target` (never touched
///   by `build`/`build_with_code_previews` — see the module doc comment's
///   "Local-file references" section) is copied alongside the site the same
///   way a Markdown image already is. A target that resolves to a
///   `.canvas.md` file fails the whole build instead — every offending node
///   collected into the returned `Err` (see `CopyFilesTargetError`) — since
///   copying an inert canvas source file into `--out` wouldn't give a reader
///   a rendered page.
/// - `recursive: true` on top of that: a `.canvas.md` target is no longer an
///   error — its link is rewritten to point at that canvas's own rendered
///   page instead (a relative path computed from `current_slot`, this
///   canvas's own position in the overall `--out` tree, to that target's own
///   position — see `resolve_file_target_for_copy`/`canvas_link_subdir`),
///   and the target itself is queued into the returned `Vec<CanvasLinkTarget>`
///   for the caller to actually go build+render — this function only ever
///   handles one canvas at a time, it doesn't recurse itself (no I/O here at
///   all — see the module doc comment).
///
/// `root_canvas_path` is the *original* canvas the whole export started
/// from (its file, not just its directory) — fixed for every call across a
/// whole recursive export, distinct from `canvas_dir` (*this* call's own
/// canvas's directory, which differs from the root's for every nested
/// canvas). `current_slot` is this canvas's own position in the `--out`
/// tree relative to its root (`""` for the root canvas itself, otherwise
/// whatever `CanvasLinkTarget::subdir` the *caller* discovered this canvas
/// under) — both only matter when `recursive` is `true`.
///
/// `copy_files: false` is exactly `build_with_previews` (an empty
/// `Vec<CanvasLinkTarget>`, and can never itself produce an `Err`).
#[allow(clippy::too_many_arguments)]
pub fn build_for_static_export(
    canvas: &Canvas,
    canvas_dir: &Path,
    root_canvas_path: &Path,
    current_slot: &str,
    links_base_url: Option<&str>,
    previews: Option<&NodePreviews>,
    copy_files: bool,
    recursive: bool,
) -> Result<(SiteData, Vec<Asset>, Vec<CanvasLinkTarget>), Vec<CopyFilesTargetError>> {
    let access = if root_canvas_path.parent() == Some(canvas_dir) {
        meshfox_core::FileAccess::for_canvas_path(canvas, root_canvas_path)
    } else {
        // This legacy API has no current document filename. Configuration
        // grants still apply; never borrow another document's answer cache.
        meshfox_core::FileAccess::from_values(
            &canvas_dir.join(".static-export"),
            Default::default(),
        )
    };
    build_for_static_export_with_access(
        canvas,
        canvas_dir,
        root_canvas_path,
        current_slot,
        links_base_url,
        previews,
        copy_files,
        recursive,
        false,
        &access,
    )
}

/// What a whole export knows about its pages: where the project put them
/// (`--routes`), and which sources are published at all.
#[derive(Debug, Clone, Default)]
pub struct PageMap {
    /// Canonical source path to its page's directory, for sources whose place
    /// the project chose itself.
    pub routes: std::collections::HashMap<PathBuf, String>,
    /// Canonical paths of every source that has a page. `None` while that
    /// isn't known yet.
    pub published: Option<std::collections::HashSet<PathBuf>>,
}

impl PageMap {
    /// The directory, relative to the `--out` root (`""` is the root), of the
    /// page rendered from `resolved`. The one place a page's address is
    /// decided.
    fn slot(&self, resolved: &Path, root_canvas_path: &Path) -> String {
        if resolved == root_canvas_path {
            return String::new();
        }
        if let Some(slot) = self.routes.get(resolved) {
            return slot.clone();
        }
        let root_dir = root_canvas_path.parent().unwrap_or(root_canvas_path);
        canvas_link_subdir(resolved, root_dir)
    }

    fn is_published(&self, resolved: &Path) -> bool {
        self.published
            .as_ref()
            .is_some_and(|p| p.contains(resolved))
    }
}

/// Export with the current document's resolved filesystem permissions.
#[allow(clippy::too_many_arguments)]
pub fn build_for_static_export_with_access(
    canvas: &Canvas,
    canvas_dir: &Path,
    root_canvas_path: &Path,
    current_slot: &str,
    links_base_url: Option<&str>,
    previews: Option<&NodePreviews>,
    copy_files: bool,
    recursive: bool,
    pretty_urls: bool,
    access: &meshfox_core::FileAccess,
) -> Result<(SiteData, Vec<Asset>, Vec<CanvasLinkTarget>), Vec<CopyFilesTargetError>> {
    build_page_for_static_export(
        canvas,
        canvas_dir,
        root_canvas_path,
        current_slot,
        links_base_url,
        previews,
        copy_files,
        recursive,
        pretty_urls,
        access,
        &PageMap::default(),
        PageKind::Canvas,
    )
}

/// [`build_for_static_export_with_access`] for one page of an export whose
/// pages are described by `pages`.
#[allow(clippy::too_many_arguments)]
pub fn build_page_for_static_export(
    canvas: &Canvas,
    canvas_dir: &Path,
    root_canvas_path: &Path,
    current_slot: &str,
    links_base_url: Option<&str>,
    previews: Option<&NodePreviews>,
    copy_files: bool,
    recursive: bool,
    pretty_urls: bool,
    access: &meshfox_core::FileAccess,
    pages: &PageMap,
    kind: PageKind,
) -> Result<(SiteData, Vec<Asset>, Vec<CanvasLinkTarget>), Vec<CopyFilesTargetError>> {
    let canvas_dir = canvas_dir
        .canonicalize()
        .unwrap_or_else(|_| canvas_dir.to_path_buf());
    let root_canvas_path = root_canvas_path
        .canonicalize()
        .unwrap_or_else(|_| root_canvas_path.to_path_buf());

    let root_node = canvas
        .nodes
        .iter()
        .find(|n| n.parent.is_none())
        .expect("a parsed canvas always has a root");
    let (folded_ids, foldable_ids) = resolve_default_fold(canvas, &root_node.id);
    let tag_colors = meshfox_core::tag_colors::declared_tag_colors(canvas).unwrap_or_default();
    let ctx = RenderCtx {
        access,
        canvas_dir: &canvas_dir,
        root_canvas_path: &root_canvas_path,
        current_slot,
        links_base_url,
        folded_ids: &folded_ids,
        foldable_ids: &foldable_ids,
        tag_colors: &tag_colors,
        previews,
        copy_files,
        recursive,
        pretty_urls,
        pages,
        kind,
        title: Some(&root_node.title),
        anchors: &node_anchors(canvas, kind),
    };

    let mut assets: Vec<Asset> = Vec::new();
    let mut errors: Vec<CopyFilesTargetError> = Vec::new();
    let mut canvas_links: Vec<CanvasLinkTarget> = Vec::new();
    let root = build_node_view(
        canvas,
        root_node,
        0,
        &ctx,
        &mut assets,
        &mut errors,
        &mut canvas_links,
    );
    if !errors.is_empty() {
        return Err(errors);
    }
    let edges = build_edges(canvas);
    let title = root.title.clone();

    // Same image referenced by more than one node (or more than once in the
    // same body) would otherwise queue a redundant copy — keep the first.
    let mut seen = std::collections::HashSet::new();
    assets.retain(|a| seen.insert(a.dest_rel.clone()));

    let title_anchor = title_anchor(kind, &title);
    let site = SiteData {
        title,
        root,
        edges,
        title_anchor,
    };
    Ok((site, assets, canvas_links))
}

/// Builds the page data for a plain Markdown file reached through a `file`
/// node with `--recursive` (`PageKind::Document`): the file becomes a
/// canvas of one text node — its first `# ` heading is the title, the rest
/// is the body — and goes through the same `build_for_static_export_with_access`
/// as any canvas, so images, links and escaping behave identically. Headings
/// inside the file stay headings of that one body; they never become nodes.
#[allow(clippy::too_many_arguments)]
pub fn build_document_for_static_export(
    markdown_path: &Path,
    root_canvas_path: &Path,
    current_slot: &str,
    links_base_url: Option<&str>,
    pretty_urls: bool,
    access: &meshfox_core::FileAccess,
) -> Result<(SiteData, Vec<Asset>), Vec<CopyFilesTargetError>> {
    let (site, assets, _links) = build_document_page(
        markdown_path,
        root_canvas_path,
        current_slot,
        links_base_url,
        pretty_urls,
        access,
        &PageMap::default(),
    )?;
    Ok((site, assets))
}

/// [`build_document_for_static_export`] for one page of an export whose pages
/// are described by `pages`.
#[allow(clippy::too_many_arguments)]
pub fn build_document_page(
    markdown_path: &Path,
    root_canvas_path: &Path,
    current_slot: &str,
    links_base_url: Option<&str>,
    pretty_urls: bool,
    access: &meshfox_core::FileAccess,
    pages: &PageMap,
) -> Result<(SiteData, Vec<Asset>, Vec<CanvasLinkTarget>), Vec<CopyFilesTargetError>> {
    let source = std::fs::read_to_string(markdown_path).map_err(|e| {
        vec![CopyFilesTargetError {
            node_id: "document".to_string(),
            target: format!("{}: {e}", markdown_path.display()),
        }]
    })?;
    let (title, body) = split_document_title(&source, markdown_path);
    let node = Node {
        id: "document".to_string(),
        title,
        level: 1,
        node_type: NodeType::Text,
        parent: None,
        extra_parents: Vec::new(),
        x: None,
        y: None,
        width: None,
        height: None,
        color: None,
        fold: None,
        tags: Vec::new(),
        target: None,
        caption: None,
        display: None,
        csv_strict: None,
        lang: None,
        interpreter: None,
        preview: false,
        edge_label: None,
        edge_label_at: None,
        edge_source_side: None,
        edge_target_side: None,
        edge_via: Vec::new(),
        text: body,
        created_at: None,
        updated_at: None,
        constraint_results: Vec::new(),
        render_results: Vec::new(),
        effective_color: None,
        body_rev: None,
        asset_base: None,
        plain_markdown_include: false,
        block_attrs: Default::default(),
        target_digest: None,
        block_fingerprint: None,
        extended: Default::default(),
    };
    let canvas = Canvas {
        nodes: vec![node],
        artifact_root: PathBuf::new(),
        artifact_values: Default::default(),
        options: Vec::new(),
    };
    let dir = markdown_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    build_page_for_static_export(
        &canvas,
        dir,
        root_canvas_path,
        current_slot,
        links_base_url,
        None,
        true,
        true,
        pretty_urls,
        access,
        pages,
        PageKind::Document,
    )
}

/// The document's title (its first `# ` line, else the file stem) and the
/// body without that line.
fn split_document_title(source: &str, path: &Path) -> (String, String) {
    let mut offset = 0;
    for line in source.split_inclusive('\n') {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            offset += line.len();
            continue;
        }
        if let Some(title) = trimmed.strip_prefix("# ") {
            let body = source[offset + line.len()..].trim_start_matches('\n');
            return (title.trim().to_string(), body.to_string());
        }
        break;
    }
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "document".to_string());
    (stem, source.to_string())
}

fn build_node_view(
    canvas: &Canvas,
    node: &Node,
    depth: u32,
    ctx: &RenderCtx,
    assets: &mut Vec<Asset>,
    errors: &mut Vec<CopyFilesTargetError>,
    canvas_links: &mut Vec<CanvasLinkTarget>,
) -> NodeView {
    // The directory this node's own relative references (Markdown images
    // in its body, its caption) resolve against — `asset_base` when this
    // node's body actually came from an `include` target living elsewhere
    // on disk, `ctx.canvas_dir` otherwise. See `Node::cwd`'s own doc
    // comment and this module's own doc comment's "Local-file references"
    // section — a `file`-node's own `target` (the `display="code"` branch
    // below) never has this problem: a `file` node can't itself live
    // inside an `include`-dumped body (`meshfox_core::include::resolve` only ever
    // produces plain `Text` nodes, never new addressable structure), so
    // `node.asset_base` is always `None` there and `cwd` reduces to
    // `ctx.canvas_dir` — nothing to thread through for `render_file_code`.
    let base_dir = node.cwd(ctx.canvas_dir);
    let mut link_row = None;
    let (html_body, target) = if node.node_type == NodeType::Group {
        (String::new(), None)
    } else if node.node_type == NodeType::File
        && matches!(node.display, Some(FileDisplay::Code | FileDisplay::Table))
    {
        let is_table = node.display == Some(FileDisplay::Table);
        // `render_file_code` replaces the node's own body with the
        // target's file content — but an optional caption (see
        // `Node::caption`) is still part of that body, and still worth
        // showing. Above the preview, not below (unlike the plain-link
        // display mode, which gets its caption for free below the link by
        // rendering `node.text` — link line + caption — whole) — it reads
        // as a heading/intro for the file content, not a footnote on it.
        let mut html = String::new();
        if let Some(caption) = &node.caption {
            html.push_str(&render_markdown(
                caption,
                &base_dir,
                node.asset_base.as_deref(),
                ctx,
                assets,
                canvas_links,
                None,
            ));
        }
        html.push_str(&if is_table {
            render_file_table(node, ctx)
        } else {
            render_file_code(node, ctx)
        });
        (html, node.target.clone())
    } else {
        // `--copy-files` only ever applies here, to a `file`-node whose
        // rendered body still carries a plain link to its target (the
        // `display="code"` branch above already inlined the content for
        // anything else, nothing left to copy for) — never to a `link`
        // node (an external/preview reference, not a local file the way a
        // `file` node's target is treated) or a plain Markdown link inside
        // `node.text` (`resolve_link_url`, unchanged — see the module doc
        // comment's own reasoning for why those stay lighter-touch).
        //
        // Computed *before* `render_markdown` below, not after: SPEC.md's
        // grammar guarantees a `file`/`link` node's body starts with
        // exactly one Markdown link, so this resolved value is also the
        // *visible* link a reader actually clicks (`html_body`'s own first
        // `<a href>`) — `render_markdown`'s `first_link_override` is what
        // wires the two together, rather than leaving `NodeView.target`
        // correctly rewritten while the rendered page's own link still
        // silently points at the old, unresolved target (a real bug this
        // was caught by hand, rendering this repo's own `README.md` with
        // `--copy-files --recursive`: every `--out` file existed, but
        // nothing on the page actually linked to any of them).
        let target = node.target.as_deref().map(|t| {
            if ctx.copy_files && node.node_type == NodeType::File {
                resolve_file_target_for_copy(
                    &node.id,
                    t,
                    &base_dir,
                    node.asset_base.as_deref(),
                    ctx,
                    assets,
                    errors,
                    canvas_links,
                )
            } else {
                resolve_link_url(t, &base_dir, ctx)
            }
        });
        let first_link_override = (node.node_type == NodeType::File && ctx.copy_files)
            .then_some(target.as_deref())
            .flatten();
        link_row = build_link_row(canvas, node, &base_dir, ctx, first_link_override);
        let blocks = meshfox_core::fence::scan_render_blocks(node.own_text());
        let mut html_body = String::new();
        let mut cursor = 0;
        for (block, result) in blocks.iter().zip(&node.render_results) {
            let text = replace_button_fences(&node.text[cursor..block.span.start], canvas, node);
            html_body.push_str(&render_markdown(
                &text,
                &base_dir,
                node.asset_base.as_deref(),
                ctx,
                assets,
                canvas_links,
                first_link_override,
            ));
            html_body
                .push_str("<section class=\"mesh-render-block\"><details><summary>starlark · ");
            html_body.push_str(&escape_html_text(block.name.as_deref().unwrap_or("render")));
            html_body.push_str(if result.error.is_some() {
                " · ✗"
            } else {
                " · ✓"
            });
            html_body.push_str("</summary>");
            let code = format!(
                "{}starlark\n{}\n{}\n",
                "`".repeat(meshfox_core::output::safe_fence_len(&block.code)),
                block.code,
                "`".repeat(meshfox_core::output::safe_fence_len(&block.code))
            );
            html_body.push_str(&render_markdown(
                &code,
                &base_dir,
                node.asset_base.as_deref(),
                ctx,
                assets,
                canvas_links,
                None,
            ));
            html_body.push_str("</details>");
            if let Some(error) = &result.error {
                html_body.push_str("<pre class=\"mesh-render-error\">");
                html_body.push_str(&escape_html_text(error));
                html_body.push_str("</pre>");
            } else {
                html_body.push_str(&render_markdown(
                    &result.markdown,
                    &base_dir,
                    node.asset_base.as_deref(),
                    ctx,
                    assets,
                    canvas_links,
                    None,
                ));
            }
            html_body.push_str("</section>");
            cursor = block.span.end;
        }
        let text = replace_button_fences(&node.text[cursor..], canvas, node);
        html_body.push_str(&render_markdown(
            &text,
            &base_dir,
            node.asset_base.as_deref(),
            ctx,
            assets,
            canvas_links,
            first_link_override,
        ));
        (html_body, target)
    };
    // `canvas.resolve_absolute_position` is exactly `(node.x, node.y)` for
    // any node not nested under a `group` — it's only for a group member
    // that this differs, resolving the member's own group-relative
    // coordinate against its group's anchor (see
    // `Canvas::resolve_absolute_position`). `None` (no real position, or a
    // group ancestor with no anchor of its own) falls back to CSS flow same
    // as before this existed — no heuristic invented here either way, per
    // this module's own "all real or nothing" rule (see the module doc
    // comment).
    let position = match (
        canvas.resolve_absolute_position(&node.id),
        node.width,
        node.height,
    ) {
        (Some((x, y)), Some(width), Some(height)) => Some(Position {
            x,
            y,
            width,
            height,
        }),
        _ => None,
    };
    let children: Vec<NodeView> = canvas
        .children(&node.id)
        .into_iter()
        .map(|c| build_node_view(canvas, c, depth + 1, ctx, assets, errors, canvas_links))
        .collect();
    let authored_position = match (node.x, node.y, node.width, node.height) {
        (Some(x), Some(y), Some(width), Some(height)) => Some(Position {
            x,
            y,
            width,
            height,
        }),
        _ => None,
    };
    let spatial_children = !children.is_empty()
        && canvas.children(&node.id).iter().all(|child| {
            child.x.is_some()
                && child.y.is_some()
                && child.width.is_some()
                && child.height.is_some()
        });

    NodeView {
        id: node.id.clone(),
        title: node.title.clone(),
        level: node.level,
        node_type: node.node_type.as_str(),
        depth,
        position,
        authored_position,
        spatial_children,
        color: meshfox_core::tag_colors::effective_color(node, ctx.tag_colors).map(css_color),
        tags: node.tags.clone(),
        html_body,
        target,
        link_row,
        foldable: ctx.foldable_ids.contains(node.id.as_str()),
        folded: ctx.folded_ids.contains(node.id.as_str()),
        children,
    }
}

/// Whether `n` renders as an already-title-only, empty-bodied row — folding
/// a node like this never changes its own row (there was never a body to
/// hide), so it can only be worth folding for its subtree's sake (see
/// `resolve_default_fold`, which is what actually decides foldability from
/// this). Mirrors `web/src/App.tsx`'s `isTitleOnlyNode`.
fn is_title_only_node(n: &Node) -> bool {
    n.node_type == NodeType::Text && n.text.trim().is_empty()
}

/// A childless text/file/link node whose body is one or two short plain
/// lines (no fenced block) — folding it saves next to nothing, so it's never
/// foldable. Mirrors `isShortBodyNode` in `web/src/App.tsx`.
fn is_short_body_node(n: &Node) -> bool {
    const SHORT_BODY_MAX_LINES: usize = 2;
    const SHORT_BODY_MAX_CHARS: usize = 120;
    if !matches!(
        n.node_type,
        NodeType::Text | NodeType::File | NodeType::Link
    ) {
        return false;
    }
    // A `display="code"`/`"table"` file node's one-line body is just the
    // link; what it renders is the whole target's content.
    if n.display.is_some_and(|d| !d.is_link()) {
        return false;
    }
    let lines: Vec<&str> = n.text.lines().filter(|l| !l.trim().is_empty()).collect();
    let chars: usize = lines.iter().map(|l| l.trim().chars().count()).sum();
    !lines.is_empty()
        && lines.len() <= SHORT_BODY_MAX_LINES
        && chars <= SHORT_BODY_MAX_CHARS
        && !lines.iter().any(|l| {
            let t = l.trim_start();
            t.starts_with("```") || t.starts_with("~~~")
        })
}

/// The default fold state for every node in `canvas` on a static export's
/// first render — a direct Rust port of `web/src/App.tsx`'s
/// `resolveDefaultFold`/`canFold`, computed once here up front (rather than
/// per node during the `build_node_view` walk, which doesn't have the whole
/// tree's parent-links in scope) and consulted from `RenderCtx` as each
/// `NodeView` is built. Returns `(folded_ids, foldable_ids)` — see
/// `NodeView::folded`/`NodeView::foldable` for what each set backs.
///
/// A static export has no `localStorage` (there's no return visit to persist
/// a reader's own fold clicks across, and no build-time reason to guess at
/// one) — so unlike the web UI, this *is* the whole story: what a reader
/// sees the moment the page loads, and the same every time.
fn resolve_default_fold(
    canvas: &Canvas,
    root_id: &str,
) -> (
    std::collections::HashSet<String>,
    std::collections::HashSet<String>,
) {
    let has_unfold_option = meshfox_core::options::declared_options(canvas)
        .map(|opts| opts.iter().any(|o| o == "unfold"))
        .unwrap_or(false);
    // Ids that are somebody's structural `parent` — mirrors
    // `web/src/App.tsx`'s `nodesWithChildren`.
    let with_children: std::collections::HashSet<&str> = canvas
        .nodes
        .iter()
        .filter_map(|n| n.parent.as_deref())
        .collect();

    let mut folded = std::collections::HashSet::new();
    let mut foldable = std::collections::HashSet::new();
    for n in &canvas.nodes {
        let can_fold = with_children.contains(n.id.as_str())
            || (!is_title_only_node(n) && !is_short_body_node(n));
        if can_fold {
            foldable.insert(n.id.clone());
        }
        let has_explicit_size = n.width.is_some() || n.height.is_some();
        let resolved = can_fold
            && n.fold
                .unwrap_or_else(|| n.id != root_id && !has_unfold_option && !has_explicit_size);
        if resolved {
            folded.insert(n.id.clone());
        }
    }
    (folded, foldable)
}

/// The ids a viewer starts with expanded: every node that has children and is
/// not folded by default (`fold="false"`, the `unfold` option, an explicit
/// size, or the root). The terminal UI uses it as its initial expansion, so
/// it opens the same groups the web UI and a static export do.
pub fn default_expanded_ids(canvas: &Canvas) -> std::collections::HashSet<String> {
    let Ok(root) = canvas.root() else {
        return std::collections::HashSet::new();
    };
    let (folded, _) = resolve_default_fold(canvas, &root.id);
    canvas
        .nodes
        .iter()
        .filter(|n| !canvas.children(&n.id).is_empty() && !folded.contains(&n.id))
        .map(|n| n.id.clone())
        .collect()
}

/// A node/edge `color` as something CSS accepts: one of the six numbered
/// presets (`1` red … `6` purple, see `AGENT_HELP.md`) becomes the hex value
/// the web UI's swatch picker uses for it (`resolveNodeColor` in
/// `web/src/MeshNode.tsx`); anything else is a literal color and passes
/// through unchanged.
fn css_color(color: &str) -> String {
    match color {
        "1" => "#c22b2b",
        "2" => "#d9822b",
        "3" => "#d9c02b",
        "4" => "#3d9e4f",
        "5" => "#3d6ef5",
        "6" => "#a05dd1",
        other => other,
    }
    .to_string()
}

/// Every structural and `meshfox:edge` connection.
fn build_edges(canvas: &Canvas) -> Vec<EdgeView> {
    let mut edges = Vec::new();
    for node in &canvas.nodes {
        if let Some(parent) = &node.parent {
            edges.push(EdgeView {
                from: parent.clone(),
                to: node.id.clone(),
                kind: "tree",
                label: node.edge_label.clone(),
                color: None,
                label_at: node.edge_label_at,
                source_side: node.edge_source_side.map(|side| side.as_str()),
                target_side: node.edge_target_side.map(|side| side.as_str()),
                via: node.edge_via.clone(),
                style: "solid",
                arrow_start: false,
                arrow_end: false,
            });
        }
        for extra in &node.extra_parents {
            if extra.from == node.id {
                continue; // defensively skip a self-loop; shouldn't occur post-`validate`
            }
            edges.push(EdgeView {
                from: extra.from.clone(),
                to: node.id.clone(),
                kind: "extra",
                label: extra.label.clone(),
                color: extra.color.as_deref().map(css_color),
                label_at: extra.label_at,
                source_side: extra.source_side.map(|side| side.as_str()),
                target_side: extra.target_side.map(|side| side.as_str()),
                via: extra.via.clone(),
                style: extra.style.map(|s| s.as_str()).unwrap_or("dashed"),
                arrow_start: matches!(extra.arrow_start, Some(ArrowEnd::Arrow)),
                arrow_end: extra
                    .arrow_end
                    .map(|a| matches!(a, ArrowEnd::Arrow))
                    .unwrap_or(true),
            });
        }
    }
    edges
}

/// Per-`build` context threaded into rendering: where relative references
/// resolve from, and how to treat whatever's left un-copied. See module
/// docs.
struct RenderCtx<'a> {
    access: &'a meshfox_core::FileAccess,
    canvas_dir: &'a Path,
    /// The *original* canvas the whole export started from (its file, not
    /// just its directory) — fixed across a whole recursive export, unlike
    /// `canvas_dir` (this call's own canvas's directory). Only consulted
    /// when `recursive` is `true` — see `canvas_link_subdir`/
    /// `resolve_file_target_for_copy`.
    root_canvas_path: &'a Path,
    /// This canvas's own position in the `--out` tree, relative to the
    /// root's — `""` for the root canvas itself, otherwise whatever
    /// `CanvasLinkTarget::subdir` the *caller* (the CLI's own recursive
    /// driver) discovered this canvas under. Only consulted when
    /// `recursive` is `true`.
    current_slot: &'a str,
    links_base_url: Option<&'a str>,
    /// See `resolve_default_fold` — computed once in `build`, consulted per
    /// node by `build_node_view`.
    folded_ids: &'a std::collections::HashSet<String>,
    foldable_ids: &'a std::collections::HashSet<String>,
    /// This document's own `meshfox:tag-color` defaults (see
    /// `meshfox_core::tag_colors`) — computed once in `build`, consulted per node
    /// by `build_node_view` via `tag_colors::effective_color`. A malformed
    /// declaration just resolves to empty here (no node falls back to a
    /// tag-derived color, same as if none were declared) — `meshfox
    /// validate` is what surfaces that loudly, not a site/PDF export.
    tag_colors: &'a std::collections::HashMap<String, String>,
    /// Pre-fetched `display="code"`/`display="table"` file-node content,
    /// keyed by node id — see `NodePreviews`/`build_with_previews`. `None`
    /// means "read a code target off local disk instead" (`build`'s own
    /// default), and a table gets just its plain link; `Some` means every such
    /// node was already fetched through a worker ahead of time, and a missing
    /// entry means the fetch itself resulted in the same "can't preview
    /// this" outcome `file_read::preview`'s `Err` does locally — never a
    /// silent fall-through to a local disk read.
    previews: Option<&'a NodePreviews>,
    /// `--copy-files` (see `build_for_static_export`) — `false` for `build`/
    /// `build_with_code_previews` (unchanged default behavior: a `file`-
    /// node's own target is a plain link, never copied — see the module
    /// doc comment's "Local-file references" section). `true` copies a
    /// `file`-node's target alongside the site, same as a Markdown image
    /// already is — see `build_node_view`'s own handling of it.
    copy_files: bool,
    /// `--recursive` (see `build_for_static_export`) — only meaningful when
    /// `copy_files` is also `true` (enforced by the CLI, not here). `false`:
    /// a `.canvas.md` target is a `CopyFilesTargetError`. `true`: it's
    /// rewritten to a link at that canvas's own rendered page instead, and
    /// queued into `CanvasLinkTarget` for the caller to actually render.
    recursive: bool,
    /// `--pretty-urls`: links to other rendered pages name the directory
    /// (`x/`) rather than its `index.html`. See `pretty_page_path`.
    pretty_urls: bool,
    pages: &'a PageMap,
    /// What this page is rendered from. A plain Markdown document adds
    /// nothing to the export, so it links only to pages that exist anyway.
    kind: PageKind,
    /// The page's title, as its own heading.
    title: Option<&'a str>,
    /// A canvas page's same-page anchors as written for GitHub, to the node
    /// each one means — see `node_anchors`. Empty for a document page.
    anchors: &'a std::collections::HashMap<String, String>,
}

/// A `file`-node's target resolved to a `.canvas.md` file while
/// `--copy-files` is on, with no `--recursive` to render it as a page
/// instead (or `--recursive` without `--copy-files`, which the CLI refuses
/// before ever reaching here) — copying a canvas source file verbatim into
/// `--out` would sit there as inert Markdown, not the rendered page a
/// reader following the link expects. `build_for_static_export` collects
/// every one of these across the whole tree (not just the first) so a
/// caller can report every offending node in one pass rather than
/// fail-fix-refail once per node.
#[derive(Debug, Clone)]
pub struct CopyFilesTargetError {
    pub node_id: String,
    pub target: String,
}

impl std::fmt::Display for CopyFilesTargetError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "node {:?}'s file target {:?} is a .canvas.md — --copy-files can't just copy it \
             verbatim (that would sit in --out as inert Markdown source, not a rendered page); \
             pass --recursive to render it as a page instead, or point this node somewhere else",
            self.node_id, self.target
        )
    }
}

/// A `file`-node's target resolved to a `.canvas.md` file with `--recursive`
/// on (see `build_for_static_export`) — this canvas's own build doesn't
/// recurse into it itself (no I/O happens in this module at all — see its
/// own doc comment), it only computes where the target's rendered page
/// *will* live and queues it here for the caller (the CLI's own driver,
/// which owns finding-or-spawning a worker for it, fetching its resolved
/// canvas, and calling `build_for_static_export` on it in turn) to actually
/// build. The corresponding `NodeView.target` is already rewritten to the
/// right relative link by the time this is returned — the caller doesn't
/// need to patch anything, just render what `subdir` names.
#[derive(Debug, Clone)]
pub struct CanvasLinkTarget {
    /// Absolute, canonicalized path to the linked file — a `.canvas.md`
    /// (`PageKind::Canvas`) or a plain Markdown file (`PageKind::Document`).
    pub resolved: PathBuf,
    /// What `resolved` is rendered as. Exposed to templates as `page_kind`.
    pub kind: PageKind,
    /// This target's own position in the `--out` tree, relative to the
    /// root's (see `RenderCtx::current_slot`) — computed once, purely from
    /// `resolved` and the root's own path (`canvas_link_subdir`), so every
    /// node anywhere in the tree that links to the same target computes the
    /// same `subdir` independently, with no shared registry needed: the
    /// caller's own `visited`-style dedup (by `resolved`) is what makes sure
    /// it only actually gets rendered once.
    pub subdir: String,
}

/// What a rendered page is, as templates see it (`page_kind` in the context).
/// A `Document` is a plain Markdown file (no canvas structure) rendered as a
/// single-node canvas — a template shows it as one node read full screen
/// instead of a board.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PageKind {
    Canvas,
    Document,
}

/// A `display="code"` file-node's target content, fetched ahead of time by
/// the caller (`build_with_code_previews`) instead of read from local disk
/// during `build` itself — field-for-field what the worker's own
/// `GET /api/nodes/:id/file-content` returns, and what
/// `meshfox_core::file_read::FilePreview` holds for the local-disk case `render_file_code`
/// otherwise falls back to.
#[derive(Debug, Clone)]
pub struct CodePreview {
    pub content: String,
    pub truncated: bool,
}

/// Rows of a `display="table"` node a static export/PDF includes — the same
/// "first screenful" idea as the code preview's size cap: the full table is for
/// the live UI.
pub const TABLE_PREVIEW_ROWS: usize = 100;

/// One column of a [`TablePreview`].
#[derive(Debug, Clone)]
pub struct TablePreviewColumn {
    pub name: String,
    /// DuckDB's own type name.
    pub col_type: String,
    /// `number`, `text`, `temporal`, `bool` or `other` — numbers are
    /// right-aligned.
    pub kind: String,
}

/// A `display="table"` file-node's head, fetched ahead of time through the
/// worker's `/table` and `/table/rows` endpoints.
#[derive(Debug, Clone)]
pub struct TablePreview {
    pub columns: Vec<TablePreviewColumn>,
    /// At most [`TABLE_PREVIEW_ROWS`]; `None` is SQL NULL.
    pub rows: Vec<Vec<Option<String>>>,
    pub total_rows: u64,
    pub file_size: u64,
}

/// Everything a caller fetches through a worker ahead of `build`, by node id:
/// `display="code"` content and `display="table"` heads. A table that can't be
/// fetched (no `duckdb`, an unreadable file) has no entry here because the
/// caller has already failed the export with the reason — see
/// `meshfox static`/`meshfox pdf`.
#[derive(Debug, Clone, Default)]
pub struct NodePreviews {
    pub code: std::collections::HashMap<String, CodePreview>,
    pub tables: std::collections::HashMap<String, TablePreview>,
}

fn title_anchor(kind: PageKind, title: &str) -> Option<String> {
    (kind == PageKind::Document).then(|| heading_ids::Ids::new().take(title))
}

/// What `#fragment` in a canvas's own text can mean, to a node id: the id
/// itself, or the anchor GitHub gives the node's heading. A node's element is
/// `node-<id>`, so without this such a link would lead nowhere.
fn node_anchors(canvas: &Canvas, kind: PageKind) -> std::collections::HashMap<String, String> {
    if kind != PageKind::Canvas {
        return Default::default();
    }
    let mut ids = heading_ids::Ids::new();
    let mut anchors: std::collections::HashMap<String, String> = canvas
        .nodes
        .iter()
        .map(|n| (ids.take(&n.title), n.id.clone()))
        .collect();
    anchors.extend(canvas.nodes.iter().map(|n| (n.id.clone(), n.id.clone())));
    anchors
}

/// GFM-flavored Markdown -> HTML, with meshfox's own fence attributes
/// stripped first (see `meshfox_core::fence::strip_fence_attrs`) so a runnable
/// block's `name=`/`cache`/`deps=` don't leak into the rendered
/// `class="language-..."`, and every image/link URL rewritten per `ctx`
/// (see `resolve_image_url`/`resolve_link_url`). External web links additionally
/// get `target="_blank"` (see `add_target_blank`).
///
/// Also handles two of meshfox's own narrow Markdown extensions (see
/// SPEC.md's "Formal grammar" / TODO.canvas.md's `image-attrs` and
/// `sub-superscript` tasks) that `pulldown-cmark` has no built-in support
/// for — `{width=..}`/`{height=..}` right after an image (`image_attrs`)
/// and `~sub~`/`^sup^` (`subsup`) — plus GFM alert blockquotes
/// (`> [!NOTE]`/...), which `Options::ENABLE_GFM` *does* parse and render
/// natively (as `<blockquote class="markdown-alert-note">`, no marker
/// text left behind); `site-template/style.css`'s own `.markdown-alert-*`
/// rules are what actually style those, nothing more is needed here.
fn render_markdown(
    text: &str,
    base_dir: &Path,
    asset_base: Option<&str>,
    ctx: &RenderCtx,
    assets: &mut Vec<Asset>,
    canvas_links: &mut Vec<CanvasLinkTarget>,
    first_link_override: Option<&str>,
) -> String {
    // Taken (once) by the very first `Tag::Link` event below, if set —
    // `--copy-files`'s own resolution for a `file`-node's own target (see
    // `build_node_view`'s own caller). SPEC.md's grammar guarantees a
    // `file`/`link` node's body starts with *exactly one* Markdown link, so
    // "the first link in this text" and "this node's own target" are the
    // same thing whenever this is `Some` — every link after that first one
    // (there normally isn't one — the rest is a plain-text caption) still
    // goes through the ordinary `resolve_link_url` below, unaffected.
    let mut first_link_override = first_link_override.map(str::to_string);
    use pulldown_cmark::{html, Event, Options, Parser, Tag, TagEnd};
    let stripped = meshfox_core::fence::strip_fence_attrs(text);
    let stripped = strip_ansi_outside_fences(&stripped);
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_GFM
        | Options::ENABLE_MATH;
    // `$$` blocks that a list marker or `=` would break apart are joined first
    // (same rule as the TUI's renderer).
    let stripped = meshfox_math::join_display_math(&stripped);
    // Where saved results are: the comments that mark them are dropped below.
    let saved = meshfox_core::output::output_byte_ranges(&stripped);
    // Text-mode results are one block, handled where it is met; the other
    // modes' results are Markdown, wrapped from marker to marker.
    let mut rich: std::collections::VecDeque<RichResult> = saved
        .iter()
        .filter_map(|region| RichResult::of(&stripped, region))
        .collect();
    let mut open_until: Option<usize> = None;
    let mut stderr_at: Option<usize> = None;
    // Raw HTML (`Event::Html`/`Event::InlineHtml`) straight from a node's
    // own Markdown text — `<script>` and friends — is dropped here, not
    // sanitized: web UI's `ReactMarkdown` renders without `rehype-raw`,
    // so `mdast-util-to-hast` already drops any raw-HTML node outright
    // (no `rehype-sanitize`-style safe-subset passthrough either) rather
    // than showing it as escaped text. Matching that means dropping, not
    // allowlisting. This must run on `raw` (straight off the parser)
    // *before* the transform loop below, which synthesizes its own
    // legitimate `Event::Html` for spliced `<img>` attrs and `<sub>`/
    // `<sup>` (`subsup_events`) — filtering the final `events` list
    // instead would strip those too.
    let (raw, spans): (Vec<Event>, Vec<_>) = meshfox_core::color_spans::events(
        &stripped,
        Parser::new_ext(&stripped, options)
            .into_offset_iter()
            .filter(|(e, _)| !matches!(e, Event::Html(_) | Event::InlineHtml(_)))
            .collect(),
    )
    .into_iter()
    .map(|(e, span)| (e.into_html(), span))
    .unzip();
    let mut events: Vec<Event> = Vec::with_capacity(raw.len());
    let mut in_code = false;
    let mut i = 0;
    while i < raw.len() {
        let (is_end, span) = (matches!(raw[i], Event::End(_)), spans[i].clone());
        // The result's end: what follows it, or the end of what encloses it.
        if let Some(end) = open_until {
            let past = if is_end {
                span.end >= end && span.start < end
            } else {
                span.start >= end
            };
            if past {
                events.push(Event::Html("</div>\n".into()));
                open_until = None;
            }
        }
        while !is_end && rich.front().is_some_and(|r| span.start >= r.region.start) {
            let result = rich.pop_front().expect("just seen");
            events.push(Event::Html(result.status.opening(true).into()));
            if span.start >= result.region.end {
                events.push(Event::Html("</div>\n".into()));
            } else {
                open_until = Some(result.region.end);
                stderr_at = result.stderr_at;
            }
        }
        if !matches!(raw[i], Event::End(_)) && result_failure_at(&stripped, &saved, spans[i].start)
        {
            i += skip_block(&raw[i..]);
            continue;
        }
        match raw[i].clone() {
            Event::Start(Tag::Image {
                link_type,
                dest_url,
                title,
                id,
            }) => {
                let new_url = resolve_image_url(&dest_url, base_dir, asset_base, ctx, assets);
                let mut image_events = vec![Event::Start(Tag::Image {
                    link_type,
                    dest_url: new_url.into(),
                    title,
                    id,
                })];
                i += 1;
                loop {
                    let ev = raw[i].clone();
                    let is_end = matches!(ev, Event::End(TagEnd::Image));
                    image_events.push(ev);
                    i += 1;
                    if is_end {
                        break;
                    }
                }
                let mut attrs = meshfox_core::image_attrs::ImageAttrs::default();
                if let Some(Event::Text(t)) = raw.get(i) {
                    if let Some((parsed, consumed)) = meshfox_core::image_attrs::parse(t) {
                        attrs = parsed;
                        let rest = t[consumed..].to_string();
                        i += 1;
                        if !rest.is_empty() {
                            events.extend(subsup_events(&rest));
                        }
                    }
                }
                let mut img_html = String::new();
                html::push_html(&mut img_html, image_events.into_iter());
                if !attrs.is_empty() {
                    img_html = splice_img_attrs(&img_html, &attrs);
                }
                events.push(Event::Html(img_html.into()));
            }
            Event::Start(Tag::Link {
                link_type,
                dest_url,
                title,
                id,
            }) => {
                // `$VAR/...` is a file a run produces: nothing to link to.
                if dest_url.starts_with('$') {
                    first_link_override = None;
                    let end = raw[i..]
                        .iter()
                        .position(|e| matches!(e, Event::End(TagEnd::Link)))
                        .map_or(raw.len(), |n| i + n);
                    events.extend(raw[i + 1..end].iter().cloned());
                    i = end + 1;
                    continue;
                }
                let new_url = first_link_override
                    .take()
                    .unwrap_or_else(|| link_href(&dest_url, base_dir, ctx, canvas_links));
                events.push(Event::Start(Tag::Link {
                    link_type,
                    dest_url: new_url.into(),
                    title,
                    id,
                }));
                i += 1;
            }
            // Saved output is a `text` fence; with escape codes in it, it
            // is drawn in color, as the web UI does. No `language-` class,
            // so the page's highlighter leaves the spans alone.
            Event::Start(Tag::CodeBlock(kind)) if is_plain_text_block(&kind) => {
                let mut code = String::new();
                let mut end = i + 1;
                while let Some(Event::Text(t)) = raw.get(end) {
                    code.push_str(t);
                    end += 1;
                }
                if stderr_at == Some(spans[i].start) {
                    events.push(Event::Html(stderr_block(&code, &kind).into()));
                    i = end + 1;
                } else if let Some(result) = saved_result(&stripped, &saved, &spans[i], &code) {
                    events.push(Event::Html(result.to_html(&kind).into()));
                    i = end + 1;
                } else if code.contains('\x1b') {
                    events.push(Event::Html(ansi_block(&code).into()));
                    i = end + 1;
                } else {
                    events.push(Event::Start(Tag::CodeBlock(kind)));
                    in_code = true;
                    i += 1;
                }
            }
            event @ Event::Start(Tag::CodeBlock(_)) => {
                in_code = true;
                events.push(event);
                i += 1;
            }
            event @ Event::End(TagEnd::CodeBlock) => {
                in_code = false;
                events.push(event);
                i += 1;
            }
            Event::Text(t) if !in_code => {
                events.extend(subsup_events(&t));
                i += 1;
            }
            // A formula becomes an inline SVG (glyphs embedded: no JS, no
            // web fonts, same in a browser, offline and in the PDF). One RaTeX
            // cannot typeset keeps pulldown-cmark's own output, the escaped
            // TeX source in a `math` span.
            Event::InlineMath(t) => {
                events.push(match meshfox_math::html_svg(&t, false) {
                    Some(svg) => {
                        Event::Html(format!("<span class=\"math-inline\">{svg}</span>").into())
                    }
                    None => Event::InlineMath(t),
                });
                i += 1;
            }
            Event::DisplayMath(t) => {
                events.push(match meshfox_math::html_svg(&t, true) {
                    Some(svg) => {
                        Event::Html(format!("<div class=\"math-display\">{svg}</div>").into())
                    }
                    None => Event::DisplayMath(t),
                });
                i += 1;
            }
            event => {
                events.push(event);
                i += 1;
            }
        }
    }
    // A result that reaches the end of the text, and one with nothing in it
    // there.
    if open_until.is_some() {
        events.push(Event::Html("</div>\n".into()));
    }
    for result in rich {
        events.push(Event::Html(
            (result.status.opening(true) + "</div>\n").into(),
        ));
    }
    let mut out = String::new();
    if ctx.kind == PageKind::Document {
        let mut ids = heading_ids::Ids::new();
        // The page's title comes first, so a later heading like it is `-1`.
        if let Some(title) = ctx.title {
            ids.take(title);
        }
        ids.assign(&mut events);
    }
    html::push_html(&mut out, events.into_iter());
    add_target_blank(&out)
}

fn is_plain_text_block(kind: &pulldown_cmark::CodeBlockKind) -> bool {
    match kind {
        pulldown_cmark::CodeBlockKind::Fenced(info) => matches!(info.trim(), "" | "text"),
        pulldown_cmark::CodeBlockKind::Indented => false,
    }
}

fn ansi_block(code: &str) -> String {
    format!(
        "<pre class=\"mesh-ansi\"><code>{}</code></pre>\n",
        ansi::to_html(code)
    )
}

/// How a saved run ended, as far as the file says.
struct Status<'a> {
    exit_code: i32,
    duration: Option<&'a str>,
}

impl<'a> Status<'a> {
    /// `exit code: N` with an optional ` · duration`.
    fn parse(text: &'a str) -> Option<Self> {
        let text = text.strip_prefix("exit code: ")?;
        let (exit_code, duration) = match text.split_once(" · ") {
            Some((code, duration)) => (code, Some(duration)),
            None => (text, None),
        };
        Some(Status {
            exit_code: exit_code.parse().ok()?,
            duration,
        })
    }

    /// Opens a result's box with its status as text of its own, readable
    /// without scripts and on paper.
    fn opening(&self, rich: bool) -> String {
        let mut class = String::from("mesh-result");
        if rich {
            class.push_str(" mesh-result-rich");
        }
        if self.exit_code != 0 {
            class.push_str(" mesh-result-failed");
        }
        let mut out = format!(
            "<div class=\"{class}\">\n<p class=\"mesh-result-status\">Output · \
             <span class=\"mesh-result-exit\">exit code: {}</span>",
            self.exit_code
        );
        if let Some(duration) = self.duration {
            out.push_str(" · ");
            out.push_str(&duration.replace('&', "&amp;").replace('<', "&lt;"));
        }
        out.push_str("</p>\n");
        out
    }
}

/// A run's saved text output (SPEC.md, "Cached output").
struct SavedResult<'a> {
    status: Status<'a>,
    output: &'a str,
}

/// The result `code` holds, if the block at `span` is a whole
/// `meshfox:output` region of the text mode. What the block says is not
/// enough: any `text` block may begin with `exit code: 0`.
fn saved_result<'a>(
    text: &str,
    saved: &[std::ops::Range<usize>],
    span: &std::ops::Range<usize>,
    code: &'a str,
) -> Option<SavedResult<'a>> {
    let region = saved.iter().find(|r| r.contains(&span.start))?;
    // With `output="markdown"` a `text` block is stderr, followed by more.
    let after = text.get(span.end..region.end)?.trim_start();
    if !after.starts_with("<!-- /meshfox:output") {
        return None;
    }
    let (header, rest) = code.split_once('\n').unwrap_or((code, ""));
    let status = Status::parse(header)?;
    // One blank line separates the header from what the command printed.
    let output = rest.strip_prefix('\n').unwrap_or(rest);
    Some(SavedResult {
        status,
        output: if output.trim_end_matches('\n').is_empty() {
            ""
        } else {
            output
        },
    })
}

impl SavedResult<'_> {
    fn to_html(&self, kind: &pulldown_cmark::CodeBlockKind) -> String {
        let mut out = self.status.opening(false);
        if !self.output.is_empty() {
            out.push_str(&code_block(self.output, kind));
        }
        out.push_str("</div>\n");
        out
    }
}

/// A saved `output="markdown"` or `output="image"` result.
struct RichResult<'a> {
    region: std::ops::Range<usize>,
    status: Status<'a>,
    /// Where its stderr block and its failure line start, if it has them.
    stderr_at: Option<usize>,
    failure_at: Option<usize>,
}

const FAILURE_LINE: &str = "**⚠ ";

impl<'a> RichResult<'a> {
    /// `None` for a text-mode region: one `text` block with its header.
    fn of(text: &'a str, region: &std::ops::Range<usize>) -> Option<Self> {
        let inner = &text[region.clone()];
        let start = region.start + inner.find('\n')? + 1;
        let end = region.start + inner.rfind("<!-- /meshfox:output")?;
        let body = text.get(start..end)?;
        let mut at = start + (body.len() - body.trim_start().len());
        let mut rest = body.trim();

        // A leading `text` block is stderr, as every reader takes it.
        let mut stderr_at = None;
        let ticks = rest.len() - rest.trim_start_matches('`').len();
        if ticks >= 3 && rest[ticks..].starts_with("text\n") {
            let fence = &rest[..ticks];
            let close = rest[ticks..].find(&format!("\n{fence}"))? + ticks;
            let after = &rest[close + 1 + ticks..];
            if rest[ticks + "text\n".len()..].starts_with("exit code: ") && after.trim().is_empty()
            {
                return None;
            }
            stderr_at = Some(at);
            at += rest.len() - after.trim_start().len();
            rest = after.trim_start();
        }

        let failure = rest
            .lines()
            .next()
            .and_then(|line| Status::parse(line.strip_prefix(FAILURE_LINE)?.strip_suffix("**")?));
        Some(RichResult {
            region: region.clone(),
            failure_at: failure.is_some().then_some(at),
            status: failure.unwrap_or(Status {
                exit_code: 0,
                duration: None,
            }),
            stderr_at,
        })
    }
}

/// Whether the block starting at `at` is a saved result's failure line.
fn result_failure_at(text: &str, saved: &[std::ops::Range<usize>], at: usize) -> bool {
    saved
        .iter()
        .filter(|r| r.contains(&at))
        .filter_map(|r| RichResult::of(text, r))
        .any(|r| r.failure_at == Some(at))
}

/// How many events the block that `events` begins with takes.
fn skip_block(events: &[pulldown_cmark::Event]) -> usize {
    let mut depth = 0;
    for (n, event) in events.iter().enumerate() {
        match event {
            pulldown_cmark::Event::Start(_) => depth += 1,
            pulldown_cmark::Event::End(_) => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            return n + 1;
        }
    }
    events.len()
}

fn code_block(code: &str, kind: &pulldown_cmark::CodeBlockKind) -> String {
    use pulldown_cmark::{html, Event, Tag, TagEnd};
    if code.contains('\x1b') {
        return ansi_block(code);
    }
    let mut out = String::new();
    html::push_html(
        &mut out,
        [
            Event::Start(Tag::CodeBlock(kind.clone())),
            Event::Text(code.into()),
            Event::End(TagEnd::CodeBlock),
        ]
        .into_iter(),
    );
    out
}

/// A rich result's stderr, named in the page's own text.
fn stderr_block(code: &str, kind: &pulldown_cmark::CodeBlockKind) -> String {
    let block = code_block(code, kind);
    let block = match block.strip_prefix("<pre class=\"mesh-ansi\">") {
        Some(rest) => format!("<pre class=\"mesh-ansi mesh-stderr\">{rest}"),
        None => block.replacen("<pre>", "<pre class=\"mesh-stderr\">", 1),
    };
    format!("<p class=\"mesh-result-stream\">stderr</p>\n{block}")
}

/// Drops escape codes from the Markdown itself (an `output="markdown"`
/// block's saved stdout) before parsing: their `[` would otherwise be read as
/// link syntax. Fenced code is left as it is.
fn strip_ansi_outside_fences(text: &str) -> std::borrow::Cow<'_, str> {
    if !text.contains('\x1b') {
        return text.into();
    }
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    for fence in meshfox_core::fence::scan_raw_fences(text) {
        out.push_str(&ansi::strip(&text[cursor..fence.span.start]));
        out.push_str(&text[fence.span.clone()]);
        cursor = fence.span.end;
    }
    out.push_str(&ansi::strip(&text[cursor..]));
    out.into()
}

/// A `button` fence has no code of its own: it exists to run its `deps=`
/// chain, and a static page can't run anything. Rather than leave its caption
/// as an inert code block, it becomes the caption followed by links to the
/// nodes its dependencies live in (`**Install** → [Install](#node-install)`).
/// A button whose dependencies are all in its own node, or don't resolve to a
/// node of this canvas, is dropped — there is nothing to point at.
fn replace_button_fences(text: &str, canvas: &Canvas, owner: &Node) -> String {
    if !text.contains("button") {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    for fence in meshfox_core::fence::scan_raw_fences(text) {
        let (lang, attrs) = meshfox_core::fence::parse_info_string(&fence.info);
        if fence.delim_char != '`' || lang != "button" {
            continue;
        }
        out.push_str(&text[cursor..fence.span.start]);
        cursor = fence.span.end;

        let mut targets: Vec<&Node> = Vec::new();
        for r in meshfox_core::fence::parse_deps_list(
            attrs.get("deps").map(String::as_str).unwrap_or(""),
        ) {
            let addr = meshfox_core::deps::resolve_ref(&owner.id, &r);
            if addr.node_id == owner.id {
                continue;
            }
            if let Some(node) = canvas.node(&addr.node_id) {
                if !targets.iter().any(|t| t.id == node.id) {
                    targets.push(node);
                }
            }
        }
        if targets.is_empty() {
            continue;
        }
        let caption = fence.code.split_whitespace().collect::<Vec<_>>().join(" ");
        let caption = if caption.is_empty() {
            attrs.get("name").cloned().unwrap_or_default()
        } else {
            caption
        };
        let links: Vec<String> = targets
            .iter()
            .map(|t| format!("[{}](#node-{})", escape_markdown_inline(&t.title), t.id))
            .collect();
        out.push_str(&format!(
            "\n**{}** → {}\n",
            escape_markdown_inline(&caption),
            links.join(", ")
        ));
    }
    out.push_str(&text[cursor..]);
    out
}

/// Backslash-escapes the characters that would turn plain text into Markdown
/// markup (`*`, `_`, `` ` ``, `[`, `]`, `<`, `\`).
fn escape_markdown_inline(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if matches!(c, '*' | '_' | '`' | '[' | ']' | '<' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Splits `text` on `meshfox_core::subsup`'s `~sub~`/`^sup^` syntax and turns
/// each marked run into a raw `<sub>`/`<sup>` HTML event (content
/// HTML-escaped — these bypass `pulldown-cmark`'s own escaping, since
/// they're never real Markdown text nodes) alongside ordinary `Text`
/// events for everything in between. A single `Text` event in, in
/// general several events out — hence `extend` at each call site rather
/// than a plain `map`.
fn subsup_events(text: &str) -> Vec<pulldown_cmark::Event<'static>> {
    use meshfox_core::subsup::{scan, Piece, Script};
    use pulldown_cmark::Event;
    scan(text)
        .into_iter()
        .map(|piece| match piece {
            Piece::Text(t) => Event::Text(t.to_string().into()),
            Piece::Marked(Script::Sub, inner) => {
                Event::Html(format!("<sub>{}</sub>", escape_html_text(inner)).into())
            }
            Piece::Marked(Script::Sup, inner) => {
                Event::Html(format!("<sup>{}</sup>", escape_html_text(inner)).into())
            }
        })
        .collect()
}

/// Minimal HTML-escaping for text dropped into a raw `Event::Html` chunk
/// (`subsup_events` above) — `pulldown-cmark`'s own escaping only applies
/// to `Event::Text`, never to `Event::Html`, which is emitted verbatim.
fn escape_html_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(c),
        }
    }
    out
}

/// Inserts ` width=".."`/` height=".."` (see `image_attrs::html_attrs`)
/// into an already-rendered `<img ... />` tag, right before its trailing
/// `/>` — the one spot `pulldown-cmark`'s own HTML writer always ends an
/// image tag with, self-closing slash included, regardless of which of
/// `alt`/`title` it did or didn't have to write first.
fn splice_img_attrs(img_html: &str, attrs: &meshfox_core::image_attrs::ImageAttrs) -> String {
    match img_html.rfind("/>") {
        Some(idx) => {
            let prefix = img_html[..idx].trim_end();
            format!(
                "{prefix}{} />",
                meshfox_core::image_attrs::html_attrs(attrs)
            )
        }
        None => img_html.to_string(),
    }
}

/// Opens absolute web links in a new tab, leaving relative site navigation,
/// fragments, and non-web schemes (such as mailto:) to the current context.
/// A template that knows the site's canonical origin can additionally keep
/// absolute same-site links in the current tab.
///
/// A plain string scan rather than an `Event`-level rewrite: pulldown-
/// Where a link written as `url` points on the exported page.
fn link_href(
    url: &str,
    base_dir: &Path,
    ctx: &RenderCtx,
    canvas_links: &mut Vec<CanvasLinkTarget>,
) -> String {
    if let Some(id) = url.strip_prefix('#').and_then(|f| ctx.anchors.get(f)) {
        return format!("#node-{id}");
    }
    resolve_canvas_page_link(url, base_dir, ctx, canvas_links)
        .unwrap_or_else(|| resolve_link_url(url, base_dir, ctx))
}

/// [`NodeView::link_row`]: for a childless `file`/`link` node whose body is
/// one paragraph holding one link to something that is there.
fn build_link_row(
    canvas: &Canvas,
    node: &Node,
    base_dir: &Path,
    ctx: &RenderCtx,
    first_link_override: Option<&str>,
) -> Option<LinkRow> {
    use pulldown_cmark::{html, Event, Parser, Tag, TagEnd};
    if !matches!(node.node_type, NodeType::File | NodeType::Link)
        || node.display.is_some_and(|d| !d.is_link())
        || node.is_runnable_file()
        || !node.render_results.is_empty()
        || !canvas.children(&node.id).is_empty()
    {
        return None;
    }
    let mut events = Parser::new(&node.text);
    if !matches!(events.next(), Some(Event::Start(Tag::Paragraph))) {
        return None;
    }
    let Some(Event::Start(Tag::Link {
        link_type,
        dest_url,
        title,
        id,
    })) = events.next()
    else {
        return None;
    };
    let mut label = String::new();
    loop {
        match events.next()? {
            Event::End(TagEnd::Link) => break,
            Event::Text(t) | Event::Code(t) => label.push_str(&t),
            Event::Start(Tag::Emphasis | Tag::Strong | Tag::Strikethrough)
            | Event::End(TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough) => {}
            _ => return None,
        }
    }
    if !matches!(events.next(), Some(Event::End(TagEnd::Paragraph))) || events.next().is_some() {
        return None;
    }
    if dest_url.starts_with('$') {
        return None;
    }
    if let Some(fragment) = dest_url.strip_prefix('#') {
        ctx.anchors.get(fragment)?;
    } else if !is_external_or_absolute(&dest_url) {
        let path = dest_url.split(['?', '#']).next().unwrap_or_default();
        if !base_dir.join(path).exists() {
            return None;
        }
    }
    // The canvases this link publishes are collected when the body is rendered.
    let href = match first_link_override {
        Some(href) => href.to_string(),
        None => link_href(&dest_url, base_dir, ctx, &mut Vec::new()),
    };
    if href.is_empty() {
        return None;
    }
    let external = href.starts_with("//") || href.contains("://") || href.starts_with("mailto:");
    let mut open_tag = String::new();
    html::push_html(
        &mut open_tag,
        std::iter::once(Event::Start(Tag::Link {
            link_type,
            dest_url: href.into(),
            title,
            id,
        })),
    );
    let label = label.trim();
    Some(LinkRow {
        open_tag: add_target_blank(&open_tag),
        label: (!label.is_empty() && label.to_lowercase() != node.title.trim().to_lowercase())
            .then(|| label.to_string()),
        external,
    })
}

/// cmark's own HTML writer (`html::push_html`) has no way to attach extra
/// attributes to a link through `Tag::Link`'s fields, but it *does* always
/// render one exactly as `<a href="..."` (see its own `src/html.rs`) —
/// including a footnote's own internally-generated anchors, which never
/// pass through `Tag::Link`/this module's own event-mapping at all and so
/// couldn't be reached that way regardless. `<a href="` is therefore an
/// unambiguous, exhaustive marker for "a link starts here" in whatever this
/// function ever produces.
fn add_target_blank(html: &str) -> String {
    const MARKER: &str = "<a href=\"";
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(idx) = rest.find(MARKER) {
        out.push_str(&rest[..idx]);
        rest = &rest[idx + MARKER.len()..];
        let href = rest.split('"').next().unwrap_or(rest);
        if href.starts_with("//")
            || href
                .get(..7)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("http://"))
            || href
                .get(..8)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("https://"))
        {
            out.push_str("<a target=\"_blank\" rel=\"noopener noreferrer\" href=\"");
        } else {
            out.push_str(MARKER);
        }
    }
    out.push_str(rest);
    out
}

/// A relative reference resolved from `canvas_dir` and authorized by
/// `FileAccess` (also used by the server's own file-node
/// endpoints and `constraint`'s `.content()`/`.json()`/...), plus this
/// module's own two extra requirements: query/fragment stripped first (a
/// Markdown link can carry a `#section` a bare filesystem path never
/// would), and the result must be a real file, not a directory. `None` for
/// anything that doesn't resolve — an escaping target, a missing one, or
/// one that's a directory — same "leave it alone" fallback every caller
/// here already takes.
fn resolve_canvas_relative(
    url: &str,
    canvas_dir: &Path,
    access: &meshfox_core::FileAccess,
) -> Option<PathBuf> {
    let clean = url.split(['?', '#']).next().unwrap_or(url);
    if clean.is_empty() {
        return None;
    }
    let clean = meshfox_core::image_attrs::decode_image_path(clean);
    let resolved = access.confine(canvas_dir, &clean).ok()?;
    resolved.is_file().then_some(resolved)
}

/// Keep canvas-relative destinations when possible; namespace included and
/// shared assets so all copies stay inside the output tree. `include_asset`
/// carries the source base/path for worker-routed reads through FileAccess.
fn dest_rel_for(
    resolved: &Path,
    canvas_dir: &Path,
    base_dir: &Path,
    asset_base: Option<&str>,
) -> (String, Option<(String, String)>) {
    if let Ok(rel) = resolved.strip_prefix(canvas_dir) {
        return (rel.to_string_lossy().replace('\\', "/"), None);
    }
    if let (Ok(rel), Some(asset_base)) = (resolved.strip_prefix(base_dir), asset_base) {
        let rel_str = rel.to_string_lossy().replace('\\', "/");
        return (
            format!("_include-assets/{rel_str}"),
            Some((asset_base.to_string(), rel_str)),
        );
    }
    // Never let a shared asset's absolute source path escape the output tree.
    // Namespace by the complete path so equally named files cannot collide.
    use std::hash::{Hash, Hasher};
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    resolved.hash(&mut hash);
    let name = resolved.file_name().unwrap_or_default().to_string_lossy();
    (
        format!("_shared-assets/{:016x}/{name}", hash.finish()),
        Some((
            canvas_dir.to_string_lossy().into_owned(),
            resolved.to_string_lossy().into_owned(),
        )),
    )
}

/// Whether a Markdown link/image URL may reach the output at all — the
/// same rule the web UI applies through `react-markdown`'s
/// `defaultUrlTransform` (and its own `allowDataImageUrls` for images): a
/// URL with a scheme must be `http(s)`, `irc(s)`, `mailto` or `xmpp`;
/// anything without one (relative, `/root`, `#anchor`, `?query`) is fine,
/// and an image alone may also be a `data:image/...` URI (a pasted image).
/// Anything else (`javascript:`, `vbscript:`, `data:text/html`, ...) is
/// replaced by an empty URL, so a canvas cannot smuggle a script into the
/// exported page through a link.
fn url_allowed(url: &str, is_image: bool) -> bool {
    if is_image && url.starts_with("data:image/") {
        return true;
    }
    // Same scheme detection as `react-markdown`: a colon only starts a
    // scheme if no `/`, `?` or `#` comes before it.
    let Some(colon) = url.find(':') else {
        return true;
    };
    if [url.find('/'), url.find('?'), url.find('#')]
        .into_iter()
        .flatten()
        .any(|i| colon > i)
    {
        return true;
    }
    matches!(
        url[..colon].to_ascii_lowercase().as_str(),
        "http" | "https" | "irc" | "ircs" | "mailto" | "xmpp"
    )
}

/// True for anything this module leaves untouched no matter what: an
/// in-page anchor, a URL with a scheme (`https://`, `mailto:`, `data:`,
/// ...), or a root-absolute path (ambiguous once site root and repo root
/// are different things — not this module's call to resolve).
fn is_external_or_absolute(url: &str) -> bool {
    url.starts_with('#')
        || url.starts_with('/')
        || url.contains("://")
        || url.starts_with("mailto:")
        || url.starts_with("data:")
}

/// A Markdown image's `src`: copies the referenced local file (queuing an
/// `Asset`) and points `src` at that copy, or — external/unresolvable —
/// leaves the URL exactly as written (never `links_base_url`-prefixed: an image
/// that couldn't be resolved under `base_dir` was never going to be
/// bundled, and `links_base_url` is for the deliberately-left-alone case, not the
/// failed-to-copy one). `base_dir` is the *owning node's* own directory
/// (`Node::cwd(ctx.canvas_dir)` — `ctx.canvas_dir` itself for an ordinary
/// node, an `include` target's own directory for a node spliced in from
/// one), not always `ctx.canvas_dir`; `asset_base` is that same node's own
/// raw `Node::asset_base` (`None` for an ordinary node) — see the module
/// doc comment's "Local-file references" section and `dest_rel_for`.
fn resolve_image_url(
    url: &str,
    base_dir: &Path,
    asset_base: Option<&str>,
    ctx: &RenderCtx,
    assets: &mut Vec<Asset>,
) -> String {
    if !url_allowed(url, true) {
        return String::new();
    }
    if is_external_or_absolute(url) {
        return url.to_string();
    }
    match resolve_canvas_relative(url, base_dir, ctx.access) {
        Some(resolved) => {
            // `resolved` came out of `confine`, which canonicalizes `dir`
            // before comparing — `ctx.canvas_dir` was already canonicalized
            // once, up front, in `build_with_code_previews`, but `base_dir`
            // (an `include`'s own `asset_base`, when set) never has been.
            // Comparing an uncanonicalized `base_dir` against a canonical
            // `resolved` would spuriously miss the `strip_prefix` below on
            // any platform where a temp/asset directory is itself a symlink
            // (macOS: `/var` -> `/private/var`), always falling through to
            // the last-resort absolute-path branch in `dest_rel_for`. Only
            // for that comparison — `asset_base` itself (passed separately)
            // stays exactly the raw string it came in as, for
            // `Asset::include_asset`'s own reasons.
            let canonical_base_dir = base_dir
                .canonicalize()
                .unwrap_or_else(|_| base_dir.to_path_buf());
            let (dest_rel, include_asset) =
                dest_rel_for(&resolved, ctx.canvas_dir, &canonical_base_dir, asset_base);
            assets.push(Asset {
                source: resolved,
                dest_rel: dest_rel.clone(),
                include_asset,
            });
            dest_rel
        }
        None => url.to_string(),
    }
}

/// A plain link's `href` (Markdown or a `file`/`link` node's own target):
/// left untouched unless it's relative and `links_base_url` is set, in which case
/// it's prefixed with it. Never copies anything — see the module doc
/// comment for why plain links get this lighter treatment than images.
fn resolve_link_url(url: &str, base_dir: &Path, ctx: &RenderCtx) -> String {
    if !url_allowed(url, false) {
        return String::new();
    }
    if is_external_or_absolute(url) {
        return url.to_string();
    }
    match ctx.links_base_url {
        Some(base) => format!(
            "{}/{}",
            base.trim_end_matches('/'),
            root_relative_link(url, base_dir, ctx)
        ),
        None => url.to_string(),
    }
}

/// `url`, written relative to the directory it appears in (`base_dir`), as a
/// path relative to the *root* canvas's directory — what `links_base_url`
/// (the root of the sources) is joined with. A canvas rendered from a
/// subdirectory (`examples/x.canvas.md`) links `helper.py` meaning
/// `examples/helper.py`, and `../x.canvas.md` meaning `x.canvas.md`. Left as
/// written (minus a leading `./`) for the root canvas, for a directory
/// outside the root's, and for a link that climbs out of the root.
fn root_relative_link(url: &str, base_dir: &Path, ctx: &RenderCtx) -> String {
    let plain = url.trim_start_matches("./");
    // Only a recursive export renders canvases from other directories;
    // otherwise `root_canvas_path` is not even a canvas file (see `build`).
    if !ctx.recursive {
        return plain.to_string();
    }
    let Some(root_dir) = ctx.root_canvas_path.parent() else {
        return plain.to_string();
    };
    let base = base_dir
        .canonicalize()
        .unwrap_or_else(|_| base_dir.to_path_buf());
    let Ok(rel) = base.strip_prefix(root_dir) else {
        return plain.to_string();
    };
    let mut parts: Vec<String> = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    if parts.is_empty() {
        return plain.to_string();
    }
    let split = plain.find(['?', '#']).unwrap_or(plain.len());
    let (path, suffix) = plain.split_at(split);
    for segment in path.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                if parts.pop().is_none() {
                    return plain.to_string();
                }
            }
            other => parts.push(other.to_string()),
        }
    }
    let trailing = if path.ends_with('/') { "/" } else { "" };
    format!("{}{trailing}{suffix}", parts.join("/"))
}

/// Whether `path` is a canvas (`mdcanvas::is_canvas`: a `*.canvas.md`, or a
/// plain `*.md` opening with the `meshfox:canvas` marker, like this repo's own
/// README.md) — what `resolve_file_target_for_copy` uses to tell a canvas
/// target apart from an ordinary file. Not a guarantee the target actually
/// parses as one.
fn is_canvas_file(path: &Path) -> bool {
    meshfox_core::mdcanvas::is_canvas(path)
}

/// `resolved`'s position in the `--out` tree relative to the *root*
/// canvas's own directory (`root_canvas_dir` — `RenderCtx::root_canvas_path`'s
/// own parent), stripped of its `.canvas.md` suffix (`other.canvas.md`
/// becomes `other`, a directory name — not `other.canvas.md`, which would
/// look like the source file sitting there un-rendered). A pure function of
/// `(resolved, root_canvas_dir)` alone, deliberately — every node anywhere
/// in the whole tree that links to the same target canvas calls this with
/// the same two inputs and must get the same answer back, with no shared
/// mutable registry to keep them in sync (see `CanvasLinkTarget`'s own doc
/// comment).
///
/// Nested under `root_canvas_dir` when possible — the common case (a
/// self-contained set of canvases all under one directory tree), giving a
/// readable path that mirrors the source layout. When `resolved` lives
/// outside `root_canvas_dir` entirely, falls back to a hash of the full
/// path instead — can't fall back to "relative to *this* node's own
/// directory" the way `dest_rel_for`'s own `_include-assets/` fallback does
/// (that only works there because an asset has one single owning include
/// directory; a canvas link has no such single "owner" — it's whatever
/// canvas happens to link to it, from wherever in the tree).
/// A plain `.md` file that is not a `.canvas.md` — rendered as a document page.
fn is_plain_markdown_file(path: &Path) -> bool {
    !is_canvas_file(path) && path.to_string_lossy().to_ascii_lowercase().ends_with(".md")
}

fn canvas_link_subdir(resolved: &Path, root_canvas_dir: &Path) -> String {
    let rel = match resolved.strip_prefix(root_canvas_dir) {
        Ok(rel) => rel.to_string_lossy().replace('\\', "/"),
        Err(_) => {
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            std::hash::Hash::hash(&resolved, &mut hasher);
            format!("external-pages/{:016x}", std::hash::Hasher::finish(&hasher))
        }
    };
    strip_canvas_md_suffix(&rel)
}

/// `rel` with a trailing `.canvas.md`, or else `.md` (case-insensitive),
/// removed — `canvas_link_subdir`'s page directory name for a canvas
/// (`other.canvas.md` -> `other`), a marker-opening plain `.md` canvas, or a
/// document (`SPEC.md` -> `SPEC`). Leaves `rel` untouched if it ends neither
/// way, or if nothing would be left.
fn strip_canvas_md_suffix(rel: &str) -> String {
    let lower = rel.to_ascii_lowercase();
    for suffix in [".canvas.md", ".md"] {
        if rel.len() > suffix.len() && lower.ends_with(suffix) {
            return rel[..rel.len() - suffix.len()].to_string();
        }
    }
    rel.to_string()
}

/// The relative path (a sequence of `/`-joined directory names, no leading
/// or trailing slash — `""` means "the same directory") from a page at
/// `from_slot` to a page at `to_slot`, both themselves relative to the same
/// `--out` root (`RenderCtx::current_slot`/`CanvasLinkTarget::subdir`) —
/// ordinary `..`-counting path-diffing, computed purely from the two slot
/// strings, no filesystem access. `from_slot`/`to_slot` `""` means the
/// `--out` root itself (the root canvas's own page). Used to build an
/// `<a href>` from *this* canvas's own rendered page to a linked canvas's
/// one, wherever each of them actually ends up under `--out` — critical for
/// a link back to an already-visited canvas (the root itself, most
/// commonly, via a cycle) to still resolve to wherever that canvas *really*
/// rendered, not to a location naively computed as if this were the first
/// time anyone had linked to it.
fn relative_slot_path(from_slot: &str, to_slot: &str) -> String {
    let from_parts: Vec<&str> = from_slot.split('/').filter(|s| !s.is_empty()).collect();
    let to_parts: Vec<&str> = to_slot.split('/').filter(|s| !s.is_empty()).collect();
    let common = from_parts
        .iter()
        .zip(to_parts.iter())
        .take_while(|(a, b)| a == b)
        .count();
    let mut parts: Vec<&str> = std::iter::repeat_n("..", from_parts.len() - common).collect();
    parts.extend(&to_parts[common..]);
    if parts.is_empty() {
        ".".to_string()
    } else {
        parts.join("/")
    }
}

/// `--copy-files`' own handling of a `file`-node's own `target` (never
/// touched by `resolve_link_url`, which every other node's target still
/// goes through) — copies the referenced local file alongside the site,
/// the same treatment a Markdown image already gets (`resolve_image_url`),
/// and points the rendered link at that copy instead of leaving it as a bare
/// relative reference. `base_dir`/`asset_base` are this node's own (see
/// `resolve_image_url`'s own doc comment) — a `file`-node can't itself live
/// inside an `include`-dumped body (see `build_node_view`'s own comment on
/// this), so `asset_base` is always `None` in practice here, but threaded
/// through anyway rather than special-cased away, in case that invariant
/// ever changes.
///
/// The URL form of a rendered page's output path: a directory's `index.html`
/// is addressed as the directory itself (`x/index.html` -> `x/`, a bare
/// `index.html` -> ``), any other path is left alone. The one rule behind
/// `--pretty-urls` links, `page_url` and the sitemap's `<loc>`.
pub fn pretty_page_path(path: &str) -> &str {
    match path.strip_suffix("index.html") {
        Some(dir) if dir.is_empty() || dir.ends_with('/') => dir,
        _ => path,
    }
}

/// A relative `href` from the current page to the page rendered in `href_dir`.
fn page_href(href_dir: &str, ctx: &RenderCtx) -> String {
    let file = format!("{href_dir}/index.html");
    if ctx.pretty_urls {
        pretty_page_path(&file).to_string()
    } else {
        file
    }
}

/// The relative `href` of `resolved`'s own rendered canvas page (a
/// `other.canvas.md#node-id` deep link carries its fragment over as
/// `#node-<id>`), queuing the canvas into `canvas_links` for the caller to
/// actually build and render. Shared by a `file` node's target and a plain
/// Markdown link, so both land on the same page.
fn canvas_page_href(
    url: &str,
    resolved: PathBuf,
    ctx: &RenderCtx,
    canvas_links: &mut Vec<CanvasLinkTarget>,
) -> String {
    let target_slot = ctx.pages.slot(&resolved, ctx.root_canvas_path);
    let href_dir = relative_slot_path(ctx.current_slot, &target_slot);
    let (path, fragment) = url.split_once('#').unwrap_or((url, ""));
    let mut href = page_href(&href_dir, ctx);
    if let Some((_, query)) = path.split_once('?') {
        href.push('?');
        href.push_str(query);
    }
    if !fragment.is_empty() {
        href.push_str("#node-");
        href.push_str(fragment);
    }
    canvas_links.push(CanvasLinkTarget {
        resolved,
        kind: PageKind::Canvas,
        subdir: target_slot,
    });
    href
}

/// A plain Markdown link to a local canvas, with `--copy-files --recursive`:
/// that canvas is rendered as a page of the site anyway, so the link goes
/// there rather than to the source file on `links_base_url` (a canvas read
/// as raw Markdown, `meshfox:` comments and all). `None` for anything else —
/// external or unresolvable targets, plain files and Markdown documents — and
/// without both flags, which leave it to `resolve_link_url` as before.
fn resolve_canvas_page_link(
    url: &str,
    base_dir: &Path,
    ctx: &RenderCtx,
    canvas_links: &mut Vec<CanvasLinkTarget>,
) -> Option<String> {
    if !(ctx.copy_files && ctx.recursive) || is_external_or_absolute(url) {
        return None;
    }
    // A link between pages of this site goes to the page, wherever the two
    // sources are: it reads nothing, so the canvas's own file access doesn't
    // limit it.
    let path = url.split(['?', '#']).next().unwrap_or(url);
    if let Some(target) = (!path.is_empty())
        .then(|| base_dir.join(path).canonicalize().ok())
        .flatten()
        .filter(|target| ctx.pages.is_published(target))
    {
        let slot = ctx.pages.slot(&target, ctx.root_canvas_path);
        let mut href = page_href(&relative_slot_path(ctx.current_slot, &slot), ctx);
        let (before, fragment) = url.split_once('#').unwrap_or((url, ""));
        if let Some((_, query)) = before.split_once('?') {
            href.push('?');
            href.push_str(query);
        }
        if !fragment.is_empty() {
            // A canvas anchors its nodes; a document's headings keep theirs.
            href.push_str(if is_canvas_file(&target) {
                "#node-"
            } else {
                "#"
            });
            href.push_str(fragment);
        }
        return Some(href);
    }
    // Otherwise a canvas's link to a canvas publishes it; a document's adds
    // nothing to the site.
    let resolved = resolve_canvas_relative(url, base_dir, ctx.access)?;
    let adds_pages = ctx.kind == PageKind::Canvas || ctx.pages.published.is_none();
    (adds_pages && is_canvas_file(&resolved))
        .then(|| canvas_page_href(url, resolved, ctx, canvas_links))
}

/// A target that resolves to a `.canvas.md` file, with `ctx.recursive`:
/// rewritten to a relative link at that target's own rendered page (see
/// `canvas_link_subdir`/`relative_slot_path`, and — for a
/// `other.canvas.md#node-id`-style deep link — the fragment is carried over
/// as `#node-<id>`, matching the bundled template's own per-node anchor
/// convention, `site-template/_macros.html.tera`'s `id="node-{{ n.id }}"`),
/// and queues the target into `canvas_links` for the caller to actually
/// build+render. Without `ctx.recursive`, pushes a `CopyFilesTargetError`
/// onto `errors` instead — see that type's own doc comment for why. A
/// target that's external/absolute, or doesn't resolve locally at all
/// (missing, a directory, outside confinement), falls back to
/// `resolve_link_url`'s own plain-link handling — the same "leave it alone"
/// outcome `resolve_image_url` already has for an unresolvable image, not a
/// hard error: `--copy-files` copies what it can find, it doesn't require
/// every `file`-node's target to resolve.
#[allow(clippy::too_many_arguments)]
fn resolve_file_target_for_copy(
    node_id: &str,
    url: &str,
    base_dir: &Path,
    asset_base: Option<&str>,
    ctx: &RenderCtx,
    assets: &mut Vec<Asset>,
    errors: &mut Vec<CopyFilesTargetError>,
    canvas_links: &mut Vec<CanvasLinkTarget>,
) -> String {
    if is_external_or_absolute(url) {
        return resolve_link_url(url, base_dir, ctx);
    }
    match resolve_canvas_relative(url, base_dir, ctx.access) {
        Some(resolved) if is_canvas_file(&resolved) => {
            if !ctx.recursive {
                errors.push(CopyFilesTargetError {
                    node_id: node_id.to_string(),
                    target: url.to_string(),
                });
                // `errors` being non-empty fails the whole build in
                // `build_for_static_export` before this ever reaches a
                // template — what's returned here doesn't matter for
                // correctness, only for not panicking on the way there.
                return resolve_link_url(url, base_dir, ctx);
            }
            canvas_page_href(url, resolved, ctx, canvas_links)
        }
        // A plain Markdown file, with `--recursive`: rendered as a document
        // page (see `build_document_for_static_export`) rather than copied
        // as inert source text.
        Some(resolved) if ctx.recursive && is_plain_markdown_file(&resolved) => {
            let target_slot = ctx.pages.slot(&resolved, ctx.root_canvas_path);
            let href_dir = relative_slot_path(ctx.current_slot, &target_slot);
            canvas_links.push(CanvasLinkTarget {
                resolved,
                kind: PageKind::Document,
                subdir: target_slot,
            });
            page_href(&href_dir, ctx)
        }
        Some(resolved) => {
            let canonical_base_dir = base_dir
                .canonicalize()
                .unwrap_or_else(|_| base_dir.to_path_buf());
            let (dest_rel, include_asset) =
                dest_rel_for(&resolved, ctx.canvas_dir, &canonical_base_dir, asset_base);
            assets.push(Asset {
                source: resolved,
                dest_rel: dest_rel.clone(),
                include_asset,
            });
            dest_rel
        }
        None => resolve_link_url(url, base_dir, ctx),
    }
}

/// Inline `<pre><code>` replacement for a `file`-type node's `display="code"`
/// preview (`web/src/MeshNode.tsx`'s `FileCodePreview`, backed there by a
/// live `GET /api/nodes/:id/file-content` fetch — nothing to fetch from
/// once static). `ctx.previews`, when set, is consulted first (see its
/// own doc comment) — the worker-routed path, content already fetched
/// through that same `GET /api/nodes/:id/file-content` route ahead of time.
/// `None` (or no entry for this node) falls back to reading the target once
/// at build time instead, via `meshfox_core::file_read::preview` — same
/// confinement/binary-sniff/size-cap as that route. Falls back to a plain
/// link (same as the web UI falls back to an error message) when the target
/// is missing, unreadable, outside `canvas_dir`, or looks binary.
fn render_file_code(node: &Node, ctx: &RenderCtx) -> String {
    let Some(target) = node.target.as_deref() else {
        return "<p><em>no target</em></p>".to_string();
    };
    let fallback_link = || {
        if target.starts_with('$') {
            return format!(
                "<p><code>{}</code> <em>(written when the document runs)</em></p>",
                html_escape(target)
            );
        }
        format!(
            "<p><a target=\"_blank\" rel=\"noopener noreferrer\" href=\"{0}\">{0}</a></p>",
            html_escape(target)
        )
    };

    let (content, truncated) = match ctx.previews.map(|p| &p.code) {
        Some(map) => {
            let Some(preview) = map.get(&node.id) else {
                return fallback_link();
            };
            (preview.content.clone(), preview.truncated)
        }
        None => {
            let Ok(preview) = ctx.access.preview(ctx.canvas_dir, target) else {
                return fallback_link();
            };
            (preview.content, preview.truncated)
        }
    };
    let lang = node.lang.clone().unwrap_or_else(|| guess_lang(target));
    let class_attr = if lang.is_empty() {
        String::new()
    } else {
        format!(" class=\"language-{}\"", html_escape(&lang))
    };
    let note = if truncated {
        "<p class=\"file-preview-truncated\">(truncated)</p>"
    } else {
        ""
    };
    format!(
        "<pre><code{class_attr}>{}</code></pre>{note}",
        html_escape(&content)
    )
}

/// Inline HTML for a `file`-type node's `display="table"` preview: a caption
/// (`1,234 rows × 5 cols · first 100 shown`) over a plain `<table>` of the
/// head of the table, values escaped, NULLs marked, number columns
/// right-aligned. With no fetched table for the node (a plain `build`, which
/// has no worker to ask) it is just the node's plain link — the CLI never
/// gets here without one, it fails the export first.
fn render_file_table(node: &Node, ctx: &RenderCtx) -> String {
    let Some(target) = node.target.as_deref() else {
        return "<p><em>no target</em></p>".to_string();
    };
    let Some(table) = ctx.previews.and_then(|p| p.tables.get(&node.id)) else {
        return format!(
            "<p><a target=\"_blank\" rel=\"noopener noreferrer\" href=\"{0}\">{0}</a></p>",
            html_escape(target)
        );
    };

    let shown = table.rows.len();
    let mut caption = format!(
        "{} row{} \u{d7} {} col{}",
        group_thousands(table.total_rows),
        if table.total_rows == 1 { "" } else { "s" },
        table.columns.len(),
        if table.columns.len() == 1 { "" } else { "s" }
    );
    if (shown as u64) < table.total_rows {
        caption.push_str(&format!(
            " \u{b7} first {} shown",
            group_thousands(shown as u64)
        ));
    }

    let mut html = format!(
        "<div class=\"file-table\"><p class=\"file-table-status\">{}</p>\
         <div class=\"file-table-scroll\"><table class=\"file-table-grid\"><thead><tr><th class=\"row-num\">#</th>",
        html_escape(&caption)
    );
    for c in &table.columns {
        let class = if c.kind == "number" {
            " class=\"num\""
        } else {
            ""
        };
        html.push_str(&format!(
            "<th{class}>{}<span class=\"type\">{}</span></th>",
            html_escape(&c.name),
            html_escape(&c.col_type.to_lowercase())
        ));
    }
    html.push_str("</tr></thead><tbody>");
    for (i, row) in table.rows.iter().enumerate() {
        html.push_str(&format!("<tr><td class=\"row-num\">{}</td>", i + 1));
        for (j, c) in table.columns.iter().enumerate() {
            let class = if c.kind == "number" { "num" } else { "" };
            match row.get(j) {
                Some(Some(v)) => html.push_str(&format!(
                    "<td{}>{}</td>",
                    if class.is_empty() {
                        String::new()
                    } else {
                        format!(" class=\"{class}\"")
                    },
                    html_escape(v)
                )),
                _ => html.push_str(&format!(
                    "<td class=\"null{}\">NULL</td>",
                    if class.is_empty() {
                        String::new()
                    } else {
                        format!(" {class}")
                    }
                )),
            }
        }
        html.push_str("</tr>");
    }
    html.push_str("</tbody></table></div></div>");
    html
}

/// `1234567` -> `1,234,567`.
fn group_thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Extension-based language guess for a `display="code"` preview whose node
/// has no explicit `lang=` — the static-render substitute for the web UI's
/// `pickLanguage`/CodeMirror `LanguageDescription.matchFilename` (no
/// language-data table to match against here, just a small, common-case
/// map); an unrecognized extension gets no `class` at all, same as
/// CodeMirror returning no match there.
fn guess_lang(path: &str) -> String {
    let ext = Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "rs" => "rust",
        "py" => "python",
        "js" | "mjs" | "cjs" => "javascript",
        "ts" => "typescript",
        "tsx" => "tsx",
        "jsx" => "jsx",
        "go" => "go",
        "java" => "java",
        "c" | "h" => "c",
        "cpp" | "cc" | "cxx" | "hpp" => "cpp",
        "sh" | "bash" => "bash",
        "json" => "json",
        "yaml" | "yml" => "yaml",
        "toml" => "toml",
        "md" | "markdown" => "markdown",
        "html" | "htm" => "html",
        "css" => "css",
        "sql" => "sql",
        "rb" => "ruby",
        "php" => "php",
        "swift" => "swift",
        "kt" | "kts" => "kotlin",
        "xml" => "xml",
        _ => "",
    }
    .to_string()
}

fn html_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use meshfox_core::mdcanvas::parse;
    use std::fs;

    fn canvas(md: &str) -> Canvas {
        parse(md).unwrap()
    }

    fn saved(header: &str, output: &str) -> String {
        format!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n\
             ```bash name=\"a\" cache\ntrue\n```\n\
             <!-- meshfox:output name=\"a\" hash=\"x\" -->\n\
             ```text\n{header}\n\n{output}\n```\n\
             <!-- /meshfox:output -->\n"
        )
    }

    #[test]
    fn a_saved_result_has_its_status_apart_from_the_output() {
        let html = build_site(&canvas(&saved(
            "exit code: 0 · 22ms",
            "\n  two <b>\n\nlines",
        )))
        .root
        .html_body;
        assert!(
            html.contains(
                "<div class=\"mesh-result\">\n<p class=\"mesh-result-status\">Output · \
                 <span class=\"mesh-result-exit\">exit code: 0</span> · 22ms</p>\n\
                 <pre><code class=\"language-text\">\n  two &lt;b&gt;\n\nlines\n</code></pre>\n</div>"
            ),
            "{html}"
        );
    }

    #[test]
    fn a_failed_result_is_marked_and_an_empty_one_has_no_output_block() {
        let html = build_site(&canvas(&saved("exit code: 3", "")))
            .root
            .html_body;
        assert!(
            html.contains("<div class=\"mesh-result mesh-result-failed\">")
                && html.contains("exit code: 3</span></p>\n</div>"),
            "{html}"
        );
    }

    #[test]
    fn a_text_block_that_only_looks_like_a_result_stays_a_text_block() {
        let html = build_site(&canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "```text\nexit code: 0\n\nmine\n```\n\n",
            // stderr of a markdown-mode block: more follows it.
            "```bash name=\"a\" cache output=\"markdown\"\ntrue\n```\n",
            "<!-- meshfox:output name=\"a\" hash=\"x\" -->\n\n",
            "```text\nexit code: 1\n```\n\nbody\n\n<!-- /meshfox:output -->\n",
        )))
        .root
        .html_body;
        // Only the second block is a result, and a Markdown one.
        assert_eq!(html.matches("class=\"mesh-result ").count(), 1, "{html}");
        assert!(html.contains("exit code: 0\n\nmine"), "{html}");
        assert!(
            html.contains("<p class=\"mesh-result-stream\">stderr</p>"),
            "{html}"
        );
    }

    fn rich(body: &str) -> String {
        build_site(&canvas(&format!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n\
             ```bash name=\"a\" cache output=\"markdown\"\ntrue\n```\n\
             <!-- meshfox:output name=\"a\" hash=\"x\" -->\n\n{body}\n\n\
             <!-- /meshfox:output -->\n\nafter\n"
        )))
        .root
        .html_body
    }

    #[test]
    fn a_markdown_result_is_wrapped_with_its_status() {
        let html = rich("| a |\n|---|\n| 1 |");
        let (inside, after) = html.split_once("</table>\n</div>\n").expect(&html);
        assert!(
            inside.contains(
                "<div class=\"mesh-result mesh-result-rich\">\n<p class=\"mesh-result-status\">\
                 Output · <span class=\"mesh-result-exit\">exit code: 0</span></p>"
            ),
            "{html}"
        );
        assert!(after.contains("<p>after</p>"), "{html}");
    }

    #[test]
    fn a_failed_markdown_result_moves_its_failure_line_into_the_status() {
        let html = rich("```text\nboom\n```\n\n**⚠ exit code: 2 · 5ms**\n\n**partial**");
        assert!(
            html.contains("mesh-result-failed")
                && html.contains("exit code: 2</span> · 5ms</p>")
                && html.contains("<pre class=\"mesh-stderr\"><code class=\"language-text\">boom")
                && html.contains("<strong>partial</strong>"),
            "{html}"
        );
        assert!(!html.contains('⚠'), "{html}");
    }

    #[test]
    fn an_empty_markdown_result_still_has_its_status() {
        let html = rich("");
        assert!(
            html.contains("exit code: 0</span></p>\n</div>\n<p>after</p>"),
            "{html}"
        );
    }

    #[test]
    fn a_saved_result_in_color_has_its_status_apart_too() {
        let html = build_site(&canvas(&saved("exit code: 0", "\x1b[32mok\x1b[0m")))
            .root
            .html_body;
        assert!(
            html.contains("exit code: 0</span></p>\n<pre class=\"mesh-ansi\"><code><span"),
            "{html}"
        );
    }

    #[test]
    fn saved_output_with_ansi_codes_is_drawn_in_color() {
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "```text\nexit code: 0\n\n\x1b[32mok\x1b[0m <done>\n```\n\n",
            "**\x1b[1mbold\x1b[0m** [link](#node-root)\n",
        ));
        let html = build_site(&c).root.html_body;
        assert!(!html.contains('\x1b') && !html.contains("[32m"), "{html}");
        assert!(
            html.contains("<pre class=\"mesh-ansi\"><code>exit code: 0\n\n<span style=\"color:rgb(0,187,0)\">ok</span> &lt;done&gt;\n</code></pre>"),
            "{html}"
        );
        assert!(html.contains("<strong>bold</strong>"), "{html}");
    }

    #[test]
    fn formulas_become_inline_svg_and_bad_tex_stays_source() {
        let c = canvas("# Root\nEnergy $E = mc^2$ is small.\n\n$$\n- \\frac{a}{b} = c\n$$\n\nBad: $\\foo{x}$ and costs $5 and $6.\n");
        let site = build_site(&c);
        let html = &site.root.html_body;
        assert!(html.contains("<span class=\"math-inline\"><svg"), "{html}");
        assert!(html.contains("<div class=\"math-display\"><svg"), "{html}");
        assert!(!html.contains("\\frac"), "{html}");
        // RaTeX cannot typeset an unknown command: the escaped source stays.
        assert!(html.contains("\\foo{x}"), "{html}");
        // Dollar amounts are not math.
        assert!(html.contains("costs $5 and $6"), "{html}");
        assert_eq!(html.matches("<svg").count(), 2, "{html}");
    }

    #[test]
    fn inline_color_spans_export_with_nested_markdown() {
        let c = canvas("# Root\n[Outer **bold** [inner]{color='#abc'} tail]{color=\"#e06c75\" background-color=\"#fff3b0\"} plain\n");
        let site = build_site(&c);
        let html = &site.root.html_body;
        assert!(html.contains("<span style=\"color:#e06c75;background-color:#fff3b0;\">Outer <strong>bold</strong> <span style=\"color:#aabbcc;\">inner</span> tail</span> plain"), "{html}");
    }

    #[test]
    fn computed_starlark_export_has_collapsible_source_and_a_real_table() {
        let mut c = canvas("# Root\n```starlark render name=\"counts\"\nprint(md.table(headers=[\"Tag\", \"Count\"], rows=[[md.link(\"todo\", \"https://example.com\"), 2]]))\n```\n");
        meshfox_core::starlark_render::annotate(
            &mut c,
            None,
            &meshfox_core::FileAccess::none(),
            &Default::default(),
        );
        let site = build_site(&c);
        let html = &site.root.html_body;
        assert!(
            html.contains("<details><summary>starlark · counts · ✓</summary>"),
            "{html}"
        );
        assert!(html.contains("<table>"), "{html}");
        assert!(html.contains("href=\"https://example.com\""), "{html}");
        assert!(!html.contains("<details open"));
    }

    /// `build` with no real `canvas_dir` (nothing to resolve images/
    /// `display="code"` targets against) and no `links_base_url` — what every
    /// test that isn't specifically about those two features wants.
    fn build_site(c: &Canvas) -> SiteData {
        build(c, Path::new("/nonexistent-meshfox-test-dir"), None).0
    }

    /// A fresh temp directory for a test that needs real files on disk —
    /// same pattern `include.rs`'s own tests use, `tag` keeping concurrent
    /// tests in this module from colliding on the same path.
    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "meshfox-staticgen-test-{tag}-{}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write(dir: &Path, name: &str, contents: &[u8]) {
        fs::write(dir.join(name), contents).unwrap();
    }

    #[test]
    fn configured_shared_assets_export_inside_output_with_distinct_names() {
        let root = temp_dir("configured-shared-export");
        for sub in [".meshfox", "docs/a", "docs/b", "child"] {
            fs::create_dir_all(root.join(sub)).unwrap();
        }
        write(
            &root,
            ".meshfox/config.toml",
            b"[files]\nallow = [\"docs\"]\n",
        );
        write(&root, "docs/a/same.svg", b"first");
        write(&root, "docs/b/same.svg", b"second");
        write(&root, "docs/readme.md", b"shared text");
        let c = canvas("# Root\n<!-- meshfox:node id=\"root\" -->\n\n![a](../docs/a/same.svg) ![b](../docs/b/same.svg)\n\n## File\n<!-- meshfox:node id=\"f\" type=\"file\" display=\"code\" -->\n\n[doc](../docs/readme.md)\n\n## Attachment\n<!-- meshfox:node id=\"attachment\" type=\"file\" -->\n\n[doc](../docs/readme.md)\n");
        let child = root.join("child");
        let (site, assets, _) = build_for_static_export(
            &c,
            &child,
            &child.join("README.canvas.md"),
            "",
            None,
            None,
            true,
            false,
        )
        .unwrap();
        assert_eq!(assets.len(), 3);
        let destinations: std::collections::HashSet<_> =
            assets.iter().map(|a| &a.dest_rel).collect();
        assert_eq!(destinations.len(), 3);
        for asset in &assets {
            assert!(
                asset.dest_rel.starts_with("_shared-assets/"),
                "{}",
                asset.dest_rel
            );
            assert!(!Path::new(&asset.dest_rel).is_absolute());
            assert!(!asset.dest_rel.split('/').any(|c| c == ".."));
            assert!(asset.include_asset.is_some());
        }
        assert!(serde_json::to_string(&site)
            .unwrap()
            .contains("shared text"));
        write(&root, ".meshfox/config.toml", b"[files]\nallow = []\n");
        assert!(build(&c, &child, None).1.is_empty());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn maps_basic_node_fields() {
        let c = canvas(
            "# Root\n<!-- meshfox:node id=\"root\" color=\"red\" tags=\"a,b\" -->\n\nhello\n",
        );
        let site = build_site(&c);
        let root = site.find("root").unwrap();
        assert_eq!(root.title, "Root");
        assert_eq!(root.level, 1);
        assert_eq!(root.node_type, "text");
        assert_eq!(root.color.as_deref(), Some("red"));
        assert_eq!(root.tags, vec!["a".to_string(), "b".to_string()]);
        assert!(root.html_body.contains("hello"));
        assert_eq!(site.title, "Root");
    }

    // TODO.canvas.md: "Node colour by tag" — `build`'s own resolution of
    // `NodeView.color`, end to end through `declared_tag_colors`/
    // `effective_color`.
    #[test]
    fn a_node_with_no_explicit_color_falls_back_to_its_first_matching_tags_color() {
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n",
            "<!-- meshfox:tag-color tag=\"bug\" color=\"1\" -->\n\n",
            "## Child\n<!-- meshfox:node id=\"child\" tags=\"untagged,bug\" -->\n\nbody\n",
        ));
        let site = build_site(&c);
        assert_eq!(
            site.find("child").unwrap().color.as_deref(),
            Some("#c22b2b")
        );
    }

    #[test]
    fn an_explicit_color_wins_over_a_tag_default() {
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n",
            "<!-- meshfox:tag-color tag=\"bug\" color=\"1\" -->\n\n",
            "## Child\n<!-- meshfox:node id=\"child\" color=\"3\" tags=\"bug\" -->\n\nbody\n",
        ));
        let site = build_site(&c);
        assert_eq!(
            site.find("child").unwrap().color.as_deref(),
            Some("#d9c02b")
        );
    }

    // TODO.canvas.md: "Base64 image" — a `data:` image `src` must pass
    // through `resolve_image_url` byte-for-byte, same as any other
    // external URL (`is_external_or_absolute`): a browser/headless-Chrome
    // decodes it natively, there's no local file to queue as an `Asset`.
    #[test]
    fn a_data_url_image_src_passes_through_unresolved_and_unqueued() {
        let c = canvas("# Root\n<!-- meshfox:node id=\"root\" -->\n\n![x](data:image/png;base64,iVBORw0KGgo=)\n");
        let (site, assets) = build(&c, Path::new("/nonexistent-meshfox-test-dir"), None);
        let body = &site.find("root").unwrap().html_body;
        assert!(
            body.contains("src=\"data:image/png;base64,iVBORw0KGgo=\""),
            "{body}"
        );
        assert!(assets.is_empty(), "a data: URL has no local file to copy");
    }

    // TODO.canvas.md: "Static export не санитайзит сырой HTML из тела нод"
    // — a static site has no `ReactMarkdown` deciding what's safe to
    // render at view time, unlike web UI, so raw HTML in a node's body
    // (however it got there — hand-typed, or spliced in via a runnable
    // fence's `output="markdown"`) must be dropped at render time here
    // instead, the same way web UI's `ReactMarkdown` (no `rehype-raw`)
    // already drops it rather than rendering or sanitizing it.
    #[test]
    fn raw_html_in_a_node_body_is_dropped_not_rendered() {
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "before <script>alert(1)</script> after\n\n",
            "<div onclick=\"evil()\">block html</div>\n",
        ));
        let site = build_site(&c);
        let body = &site.find("root").unwrap().html_body;
        assert!(!body.contains("<script"), "{body}");
        assert!(!body.contains("onclick"), "{body}");
        assert!(!body.contains("<div"), "{body}");
        assert!(body.contains("before"), "{body}");
        assert!(body.contains("after"), "{body}");
    }

    // Same posture as the raw-HTML test above, for URLs: the web UI's
    // `react-markdown` (`defaultUrlTransform`) blanks a link whose scheme
    // isn't http(s)/irc(s)/mailto/xmpp, so `javascript:`/`data:text/html`
    // must not survive into the exported page either — with or without a
    // `links_base_url` to (mis)prefix them with.
    #[test]
    fn links_with_a_script_capable_scheme_are_blanked() {
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "[a](javascript:alert(1)) [b](JaVaScript:alert(2)) [c](data:text/html,x) ",
            "[d](vbscript:x) [ok](https://example.com) [mail](mailto:a@b.c) ",
            "[rel](foo.md) [anchor](#top) [root](/x?a:b)\n",
        ));
        let site = build_site(&c);
        let body = &site.find("root").unwrap().html_body;
        for bad in ["javascript:", "JaVaScript:", "data:text/html", "vbscript:"] {
            assert!(!body.contains(bad), "{bad} survived: {body}");
        }
        for good in [
            "href=\"https://example.com\"",
            "href=\"mailto:a@b.c\"",
            "href=\"foo.md\"",
            "href=\"#top\"",
            "href=\"/x?a:b\"",
        ] {
            assert!(body.contains(good), "{good} missing: {body}");
        }
    }

    #[test]
    fn numbered_color_presets_become_css_colors_for_nodes_and_edges() {
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" color=\"4\" -->\n\n",
            "## A\n<!-- meshfox:node id=\"a\" color=\"#123456\" -->\n\n",
            "## B\n<!-- meshfox:node id=\"b\" -->\n",
            "<!-- meshfox:edge from=\"a\" color=\"1\" -->\n",
        ));
        let site = build_site(&c);
        assert_eq!(site.find("root").unwrap().color.as_deref(), Some("#3d9e4f"));
        assert_eq!(site.find("a").unwrap().color.as_deref(), Some("#123456"));
        let extra = site.edges.iter().find(|e| e.kind == "extra").unwrap();
        assert_eq!(extra.color.as_deref(), Some("#c22b2b"));
    }

    #[test]
    fn only_an_image_may_be_a_data_image_uri() {
        assert!(url_allowed("data:image/png;base64,AAAA", true));
        assert!(!url_allowed("data:image/png;base64,AAAA", false));
        assert!(!url_allowed("data:text/html,x", true));
        assert!(!url_allowed("javascript:alert(1)", true));
        assert!(url_allowed("pics/a.png", true));
    }

    // Raw-HTML filtering (above) must only touch what the parser itself
    // read off the node's own Markdown text — not the `Event::Html` this
    // renderer synthesizes for its own spliced `<img>` attrs, or dropping
    // this would silently regress `image_size_attrs_become_html_width_height`.
    #[test]
    fn image_size_attrs_still_render_alongside_dropped_raw_html() {
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "<script>alert(1)</script>\n\n",
            "![alt](pic.png){width=300}\n",
        ));
        let site = build_site(&c);
        let body = &site.find("root").unwrap().html_body;
        assert!(!body.contains("<script"), "{body}");
        assert!(body.contains(r#"width="300""#), "{body}");
    }

    #[test]
    fn a_rendered_link_opens_in_a_new_tab() {
        let c = canvas("# Root\n<!-- meshfox:node id=\"root\" -->\n\n[meshfox](https://github.com/example/meshfox)\n");
        let site = build_site(&c);
        let body = &site.find("root").unwrap().html_body;
        assert!(
            body.contains("<a target=\"_blank\" rel=\"noopener noreferrer\" href=\"https://github.com/example/meshfox\">"),
            "{body}"
        );
    }

    #[test]
    fn site_links_stay_in_the_current_tab_while_external_web_links_open_new_tabs() {
        let html = concat!(
            "<a href=\"guide/index.html#example\">guide</a>",
            "<a href=\"../index.html\">parent</a>",
            "<a href=\"/docs/\">root</a>",
            "<a href=\"?page=2\">query</a>",
            "<a href=\"#section\">anchor</a>",
            "<a href=\"mailto:hello@example.com\">email</a>",
            "<a href=\"https://example.com\">external</a>",
            "<a href=\"//example.com/docs\">protocol relative</a>",
            "<a href=\"HTTPS://example.com\">uppercase scheme</a>",
        );
        let out = add_target_blank(html);
        for href in [
            "guide/index.html#example",
            "../index.html",
            "/docs/",
            "?page=2",
            "#section",
            "mailto:hello@example.com",
        ] {
            assert!(out.contains(&format!("<a href=\"{href}\"")), "{out}");
        }
        assert_eq!(out.matches("target=\"_blank\"").count(), 3, "{out}");
        assert_eq!(
            out.matches("rel=\"noopener noreferrer\"").count(),
            3,
            "{out}"
        );
    }

    // TODO.canvas.md: "Формальные граматики для meshfox:*" subtree ->
    // "Атрибуты картинок в markdown" — `{width=..}`/`{height=..}` right
    // after an image (`meshfox_core::image_attrs`), spliced into the rendered
    // `<img>` tag.
    #[test]
    fn image_size_attrs_become_html_width_height() {
        let c = canvas(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n![alt](pic.png){width=300 height=50%}\n",
        );
        let (site, _assets) = build(&c, Path::new("/nonexistent-meshfox-test-dir"), None);
        let body = &site.find("root").unwrap().html_body;
        assert!(
            body.contains(r#"<img src="pic.png" alt="alt" width="300" height="50%" />"#),
            "{body}"
        );
    }

    #[test]
    fn image_bg_attr_becomes_an_inline_background_style() {
        let c = canvas(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n![alt](pic.svg){width=50% bg=#FFF}\n",
        );
        let (site, _assets) = build(&c, Path::new("/nonexistent-meshfox-test-dir"), None);
        let body = &site.find("root").unwrap().html_body;
        assert!(
            body.contains(r#"width="50%" style="background:#ffffff" />"#),
            "{body}"
        );
    }

    #[test]
    fn text_right_after_an_image_with_no_size_attrs_is_left_alone() {
        let c = canvas("# Root\n<!-- meshfox:node id=\"root\" -->\n\n![alt](pic.png) not attrs\n");
        let (site, _assets) = build(&c, Path::new("/nonexistent-meshfox-test-dir"), None);
        let body = &site.find("root").unwrap().html_body;
        assert!(body.contains("not attrs"), "{body}");
        assert!(!body.contains("width="), "{body}");
    }

    #[test]
    fn leftover_text_after_a_partial_image_attrs_match_still_renders() {
        let c = canvas(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n![alt](pic.png){width=300} tail\n",
        );
        let (site, _assets) = build(&c, Path::new("/nonexistent-meshfox-test-dir"), None);
        let body = &site.find("root").unwrap().html_body;
        assert!(body.contains(r#"width="300""#), "{body}");
        assert!(body.contains("tail"), "{body}");
    }

    // TODO.canvas.md: same subtree -> "Подстрочный/надстрочный".
    #[test]
    fn subscript_and_superscript_render_as_sub_sup_tags() {
        let c = canvas("# Root\n<!-- meshfox:node id=\"root\" -->\n\nH~2~O and x^n^\n");
        let site = build_site(&c);
        let body = &site.find("root").unwrap().html_body;
        assert!(body.contains("H<sub>2</sub>O"), "{body}");
        assert!(body.contains("x<sup>n</sup>"), "{body}");
    }

    #[test]
    fn subsup_markup_never_applies_inside_a_code_block() {
        let c = canvas("# Root\n<!-- meshfox:node id=\"root\" -->\n\n```text\nx~2~\n```\n");
        let site = build_site(&c);
        let body = &site.find("root").unwrap().html_body;
        assert!(body.contains("x~2~"), "{body}");
        assert!(!body.contains("<sub>"), "{body}");
    }

    #[test]
    fn doubled_tilde_strikethrough_is_unaffected_by_subsup() {
        let c = canvas("# Root\n<!-- meshfox:node id=\"root\" -->\n\n~~gone~~\n");
        let site = build_site(&c);
        let body = &site.find("root").unwrap().html_body;
        assert!(body.contains("<del>gone</del>"), "{body}");
        assert!(!body.contains("<sub>"), "{body}");
    }

    // TODO.canvas.md: same subtree -> "Admonition/callout-блоки" (GFM
    // variant) — `Options::ENABLE_GFM` parses `> [!NOTE]`/... natively,
    // stripping the marker line and giving the blockquote a
    // `markdown-alert-*` class; `site-template/style.css` styles it.
    #[test]
    fn a_gfm_alert_blockquote_gets_its_type_class_and_no_marker_text() {
        let c = canvas("# Root\n<!-- meshfox:node id=\"root\" -->\n\n> [!WARNING]\n> be careful\n");
        let site = build_site(&c);
        let body = &site.find("root").unwrap().html_body;
        assert!(
            body.contains(r#"<blockquote class="markdown-alert-warning">"#),
            "{body}"
        );
        assert!(body.contains("be careful"), "{body}");
        assert!(!body.contains("[!WARNING]"), "{body}");
    }

    #[test]
    fn an_ordinary_blockquote_is_unaffected_by_gfm_alerts() {
        let c = canvas("# Root\n<!-- meshfox:node id=\"root\" -->\n\n> just a quote\n");
        let site = build_site(&c);
        let body = &site.find("root").unwrap().html_body;
        assert!(body.contains("<blockquote>\n<p>just a quote"), "{body}");
    }

    #[test]
    fn an_in_page_anchor_link_does_not_open_in_a_new_tab() {
        // A plain user-written `#heading` link, and a footnote reference
        // (pulldown-cmark's own internally-generated `<a href="#...">`,
        // never passing through this module's own Tag::Link handling at
        // all) — both navigate within the same page, where a new tab is
        // wrong, not right.
        let c = canvas(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n\
             [jump](#somewhere) and a footnote[^1].\n\n\
             [^1]: the footnote body\n",
        );
        let site = build_site(&c);
        let body = &site.find("root").unwrap().html_body;
        assert!(!body.contains("target=\"_blank\""), "{body}");
        assert!(body.contains("<a href=\"#somewhere\">"), "{body}");
    }

    #[test]
    fn a_fully_positioned_node_keeps_its_exact_authored_position() {
        let c = canvas("# Root\n<!-- meshfox:node id=\"root\" x=10 y=20 w=200 h=80 -->\n");
        let site = build_site(&c);
        let pos = site
            .find("root")
            .unwrap()
            .position
            .expect("all four values were set");
        assert_eq!(
            (pos.x, pos.y, pos.width, pos.height),
            (10.0, 20.0, 200.0, 80.0)
        );
    }

    #[test]
    fn an_unpositioned_node_gets_no_position_at_all() {
        let c = canvas("# Root\n\n## Child\n<!-- meshfox:node id=\"child\" -->\n\nbody\n");
        let site = build_site(&c);
        let child = site.find("child").unwrap();
        assert!(child.position.is_none());
    }

    #[test]
    fn a_partially_positioned_node_still_gets_no_position() {
        // Only x/y set, not width/height — same "all four or nothing" rule.
        let c = canvas("# Root\n<!-- meshfox:node id=\"root\" x=10 y=20 -->\n");
        let site = build_site(&c);
        assert!(site.find("root").unwrap().position.is_none());
    }

    #[test]
    fn default_expansion_follows_the_fold_rules_of_the_web_ui() {
        let plain = Canvas::from_markdown(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n",
            "## A\n<!-- meshfox:node id=\"a\" type=\"group\" -->\n",
            "### Leaf\n<!-- meshfox:node id=\"leaf\" -->\n\nbody\n",
            "## B\n<!-- meshfox:node id=\"b\" type=\"group\" fold=\"false\" -->\n",
            "### Leaf 2\n<!-- meshfox:node id=\"leaf2\" -->\n\nbody\n",
        ))
        .unwrap();
        let open = default_expanded_ids(&plain);
        // The root never folds, a group folds unless it says `fold="false"`.
        assert!(open.contains("root") && open.contains("b"));
        assert!(!open.contains("a"));

        let unfolded = Canvas::from_markdown(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n<!-- meshfox:option name=\"unfold\" -->\n",
            "## A\n<!-- meshfox:node id=\"a\" type=\"group\" -->\n",
            "### Leaf\n<!-- meshfox:node id=\"leaf\" -->\n\nbody\n",
            "## C\n<!-- meshfox:node id=\"c\" type=\"group\" fold=\"true\" -->\n",
            "### Leaf 2\n<!-- meshfox:node id=\"leaf2\" -->\n\nbody\n",
        ))
        .unwrap();
        let open = default_expanded_ids(&unfolded);
        assert!(open.contains("a"), "`unfold` opens everything");
        assert!(!open.contains("c"), "an explicit fold=\"true\" still wins");
    }

    #[test]
    fn a_group_members_position_resolves_relative_to_its_anchored_group() {
        let c = canvas(
            "# Root\n\n## Frame\n<!-- meshfox:node id=\"frame\" type=\"group\" x=1000 y=1000 -->\n\n\
             ### Member\n<!-- meshfox:node id=\"member\" x=20 y=20 w=100 h=80 -->\n\nbody\n",
        );
        let site = build_site(&c);
        let pos = site
            .find("member")
            .unwrap()
            .position
            .expect("group has a real anchor");
        assert_eq!(
            (pos.x, pos.y, pos.width, pos.height),
            (1020.0, 1020.0, 100.0, 80.0)
        );
    }

    #[test]
    fn a_group_members_position_is_none_when_its_group_has_no_anchor() {
        // Real x/y/w/h on the member itself, but the enclosing group has
        // never been dragged — nothing for the member's own coordinate to
        // be relative *to*, so this falls back to flowed CSS same as any
        // other unpositioned node, rather than misreading the member's
        // group-relative number as if it were absolute.
        let c = canvas(
            "# Root\n\n## Frame\n<!-- meshfox:node id=\"frame\" type=\"group\" -->\n\n\
             ### Member\n<!-- meshfox:node id=\"member\" x=20 y=20 w=100 h=80 -->\n\nbody\n",
        );
        let site = build_site(&c);
        assert!(site.find("member").unwrap().position.is_none());
        assert!(site.find("frame").unwrap().spatial_children);
        let authored = site.find("member").unwrap().authored_position.unwrap();
        assert_eq!(
            (authored.x, authored.y, authored.width, authored.height),
            (20.0, 20.0, 100.0, 80.0)
        );
    }

    #[test]
    fn root_never_folds_by_default() {
        let c = canvas("# Root\n<!-- meshfox:node id=\"root\" -->\n\nhello\n");
        let site = build_site(&c);
        assert!(!site.find("root").unwrap().folded);
    }

    #[test]
    fn a_plain_child_folds_by_default() {
        let c = canvas("# Root\n\n## Child\n<!-- meshfox:node id=\"child\" -->\n\na\nb\nc\n");
        let site = build_site(&c);
        let child = site.find("child").unwrap();
        assert!(child.foldable);
        assert!(child.folded);
    }

    #[test]
    fn the_unfold_option_flips_the_default_to_expanded() {
        let c = canvas(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n<!-- meshfox:option name=\"unfold\" -->\n\nprose\n\n\
             ## Child\n<!-- meshfox:node id=\"child\" -->\n\na\nb\nc\n",
        );
        let site = build_site(&c);
        assert!(!site.find("child").unwrap().folded);
    }

    #[test]
    fn an_explicit_fold_override_always_wins() {
        // `fold="false"` keeps a child expanded despite the document's own
        // default; `fold="true"` folds root despite root normally never
        // folding by default.
        let c = canvas(
            "# Root\n<!-- meshfox:node id=\"root\" fold=\"true\" -->\n\n\
             ## Child\n<!-- meshfox:node id=\"child\" fold=\"false\" -->\n\na\nb\nc\n",
        );
        let site = build_site(&c);
        assert!(site.find("root").unwrap().folded);
        assert!(!site.find("child").unwrap().folded);
    }

    #[test]
    fn a_node_with_an_explicit_size_does_not_fold_by_default() {
        let c = canvas(
            "# Root\n\n## Child\n<!-- meshfox:node id=\"child\" x=10 y=20 w=200 h=80 -->\n\na\nb\nc\n",
        );
        let site = build_site(&c);
        assert!(!site.find("child").unwrap().folded);
    }

    #[test]
    fn a_childless_title_only_node_is_not_foldable_and_never_folds_by_default() {
        let c = canvas("# Root\n\n## Child\n<!-- meshfox:node id=\"child\" -->\n");
        let site = build_site(&c);
        let child = site.find("child").unwrap();
        assert!(!child.foldable);
        assert!(!child.folded);
    }

    #[test]
    fn a_childless_short_body_node_is_not_foldable() {
        let c = canvas(
            "# Root\n\n## One\n<!-- meshfox:node id=\"one\" -->\n\nline\n\n\
             ## Two\n<!-- meshfox:node id=\"two\" -->\n\na\nb\n\n\
             ## Three\n<!-- meshfox:node id=\"three\" -->\n\na\nb\nc\n",
        );
        let site = build_site(&c);
        for id in ["one", "two"] {
            let n = site.find(id).unwrap();
            assert!(!n.foldable && !n.folded, "{id}");
        }
        let three = site.find("three").unwrap();
        assert!(three.foldable && three.folded);
    }

    #[test]
    fn a_title_only_node_with_children_is_foldable() {
        let c = canvas("# Root\n\n## Child\n<!-- meshfox:node id=\"child\" -->\n\n### Grandchild\n<!-- meshfox:node id=\"grandchild\" -->\n\nbody\n");
        let site = build_site(&c);
        let child = site.find("child").unwrap();
        assert!(child.foldable);
        assert!(child.folded);
    }

    #[test]
    fn children_nest_under_their_structural_parent() {
        let c = canvas(
            "# Root\n\n## A\n<!-- meshfox:node id=\"a\" -->\n\n\
             ### A1\n<!-- meshfox:node id=\"a1\" -->\n\nbody\n\n\
             ## B\n<!-- meshfox:node id=\"b\" -->\n",
        );
        let site = build_site(&c);
        assert_eq!(site.root.children.len(), 2);
        assert_eq!(site.root.children[0].id, "a");
        assert_eq!(site.root.children[1].id, "b");
        assert_eq!(site.root.children[0].children.len(), 1);
        assert_eq!(site.root.children[0].children[0].id, "a1");
        assert!(site.root.children[1].children.is_empty());
    }

    #[test]
    fn depth_is_the_real_tree_depth_not_the_heading_level() {
        // depth 0/1/2 mirror `web/src/autolayout.ts`'s own depth-based
        // regimes (root+its direct children stay put; depth >=2 is where
        // real rightward branching, JS-repositioned, starts) — see the
        // module doc comment.
        let c = canvas(
            "# Root\n\n## A\n<!-- meshfox:node id=\"a\" -->\n\n\
             ### A1\n<!-- meshfox:node id=\"a1\" -->\n\nbody\n\n\
             ## B\n<!-- meshfox:node id=\"b\" -->\n",
        );
        let site = build_site(&c);
        assert_eq!(site.find("root").unwrap().depth, 0);
        assert_eq!(site.find("a").unwrap().depth, 1);
        assert_eq!(site.find("b").unwrap().depth, 1);
        assert_eq!(site.find("a1").unwrap().depth, 2);
    }

    #[test]
    fn two_parents_own_children_stay_nested_under_their_own_parent() {
        // Two depth-1 parents, each with their own depth-2 children — each
        // set of children nests under its own parent, not merged into a
        // shared list the way an earlier columnar design grouped them (see
        // the module doc comment for why that was dropped: it decoupled a
        // child visually from its own real parent).
        let c = canvas(
            "# Root\n\n## A\n<!-- meshfox:node id=\"a\" -->\n\n\
             ### A1\n<!-- meshfox:node id=\"a1\" -->\n\n\
             ### A2\n<!-- meshfox:node id=\"a2\" -->\n\n\
             ## B\n<!-- meshfox:node id=\"b\" -->\n\n\
             ### B1\n<!-- meshfox:node id=\"b1\" -->\n",
        );
        let site = build_site(&c);
        let a = site.find("a").unwrap();
        let a_children: Vec<&str> = a.children.iter().map(|n| n.id.as_str()).collect();
        assert_eq!(a_children, vec!["a1", "a2"]);
        let b = site.find("b").unwrap();
        let b_children: Vec<&str> = b.children.iter().map(|n| n.id.as_str()).collect();
        assert_eq!(b_children, vec!["b1"]);
    }

    #[test]
    fn group_nodes_have_no_body() {
        let c = canvas("# Root\n\n## Frame\n<!-- meshfox:node id=\"frame\" type=\"group\" -->\n");
        let site = build_site(&c);
        let frame = site.find("frame").unwrap();
        assert_eq!(frame.node_type, "group");
        assert_eq!(frame.html_body, "");
    }

    #[test]
    fn fence_attrs_are_stripped_from_rendered_bodies() {
        let c = canvas(
            "# Root\n\n## Block\n<!-- meshfox:node id=\"block\" -->\n\n```bash name=\"build\" cache\necho hi\n```\n",
        );
        let site = build_site(&c);
        let block = site.find("block").unwrap();
        assert!(
            block.html_body.contains("language-bash"),
            "{}",
            block.html_body
        );
        assert!(!block.html_body.contains("name="), "{}", block.html_body);
    }

    #[test]
    fn structural_parent_child_links_are_available_to_templates() {
        let c = canvas("# Root\n\n## Child\n<!-- meshfox:node id=\"child\" -->\n");
        let (site, _) = build(&c, Path::new("/nonexistent-meshfox-test-dir"), None);
        assert_eq!(site.edges.len(), 1);
        assert_eq!(site.edges[0].kind, "tree");
    }

    #[test]
    fn extra_edge_is_always_included() {
        let c = canvas(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n\
             ## A\n<!-- meshfox:node id=\"a\" -->\n\n\
             ## B\n<!-- meshfox:node id=\"b\" -->\n<!-- meshfox:edge from=\"a\" -->\n",
        );
        let site = build_site(&c);
        let extra = site.edges.iter().find(|e| e.kind == "extra").unwrap();
        assert_eq!((extra.from.as_str(), extra.to.as_str()), ("a", "b"));
    }

    #[test]
    fn authored_edge_routes_and_labels_reach_the_template() {
        let c = canvas(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n\
             ## A\n<!-- meshfox:node id=\"a\" edgeLabel=\"parent clue\" edgeLabelAt=\"725\" edgeSourceSide=\"bottom\" edgeVia=\"20,30\" -->\n\n\
             ## B\n<!-- meshfox:node id=\"b\" -->\n<!-- meshfox:edge from=\"a\" label=\"witness\" labelAt=\"250\" sourceSide=\"right\" targetSide=\"top\" via=\"40,20;60,30\" arrowStart=\"arrow\" -->\n",
        );
        let site = build_site(&c);
        let tree = site.edges.iter().find(|e| e.kind == "tree").unwrap();
        assert_eq!(tree.label.as_deref(), Some("parent clue"));
        assert_eq!(tree.label_at, Some(725));
        assert_eq!(tree.source_side, Some("bottom"));
        assert_eq!((tree.via[0].x, tree.via[0].y), (20, 30));
        let extra = site.edges.iter().find(|e| e.kind == "extra").unwrap();
        assert_eq!(extra.label.as_deref(), Some("witness"));
        assert_eq!(extra.label_at, Some(250));
        assert_eq!(extra.source_side, Some("right"));
        assert_eq!(extra.target_side, Some("top"));
        assert_eq!(extra.via.len(), 2);
        assert!(extra.arrow_start);
    }

    #[test]
    fn local_image_is_queued_as_an_asset_and_src_is_rewritten() {
        let dir = temp_dir("image");
        write(&dir, "shot.png", b"not a real png, just bytes");
        let c = canvas("# Root\n<!-- meshfox:node id=\"root\" -->\n\n![Screenshot](shot.png)\n");

        let (site, assets) = build(&c, &dir, None);
        assert!(
            site.find("root")
                .unwrap()
                .html_body
                .contains("src=\"shot.png\""),
            "{}",
            site.find("root").unwrap().html_body
        );
        assert_eq!(assets.len(), 1);
        assert_eq!(assets[0].dest_rel, "shot.png");
        assert_eq!(
            fs::read(&assets[0].source).unwrap(),
            b"not a real png, just bytes"
        );

        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn image_outside_canvas_dir_is_left_unresolved_and_not_queued() {
        let dir = temp_dir("image-escape");
        let c = canvas("# Root\n<!-- meshfox:node id=\"root\" -->\n\n![x](../../etc/passwd)\n");

        let (site, assets) = build(&c, &dir, None);
        assert!(
            site.find("root")
                .unwrap()
                .html_body
                .contains("src=\"../../etc/passwd\""),
            "{}",
            site.find("root").unwrap().html_body
        );
        assert!(assets.is_empty());

        fs::remove_dir_all(&dir).ok();
    }

    // TODO.canvas.md: asset_base bug — `staticgen` used to always resolve a
    // node's own Markdown images against `canvas_dir`, even for a node
    // whose body actually came from an `include` target living in a
    // different directory (`Node::asset_base`/`cwd`) — so an image
    // referenced relative to *that* target's own directory either resolved
    // to the wrong file (one that coincidentally exists at the same
    // relative path under `canvas_dir`) or didn't resolve at all. Two
    // sibling temp dirs, each with their own same-named file with different
    // content, proves which directory actually got read.
    #[test]
    fn an_image_inside_an_include_dump_resolves_against_its_own_asset_base_not_canvas_dir() {
        let canvas_dir = temp_dir("asset-base-canvas-dir");
        let include_dir = temp_dir("asset-base-include-dir");
        fs::create_dir_all(canvas_dir.join(".meshfox")).unwrap();
        fs::write(
            canvas_dir.join(".meshfox/config.toml"),
            format!("[files]\nallow = [{:?}]\n", include_dir.to_string_lossy()),
        )
        .unwrap();
        write(
            &canvas_dir,
            "shot.png",
            b"wrong file: lives next to the canvas",
        );
        write(
            &include_dir,
            "shot.png",
            b"right file: lives next to the include target",
        );

        let mut c =
            canvas("# Root\n<!-- meshfox:node id=\"root\" -->\n\n![Screenshot](shot.png)\n");
        c.nodes[0].asset_base = Some(include_dir.to_string_lossy().into_owned());

        let (_site, assets) = build(&c, &canvas_dir, None);
        assert_eq!(assets.len(), 1, "{assets:?}");
        assert_eq!(
            fs::read(&assets[0].source).unwrap(),
            b"right file: lives next to the include target",
            "resolved against canvas_dir instead of the node's own asset_base"
        );

        fs::remove_dir_all(&canvas_dir).ok();
        fs::remove_dir_all(&include_dir).ok();
    }

    // Since the two temp dirs above are siblings (neither nested under the
    // other), `dest_rel` can't just be "relative to canvas_dir" for the
    // asset_base case — falls back to a `_include-assets/`-namespaced path
    // relative to the include's own directory instead (see `dest_rel_for`).
    #[test]
    fn an_asset_base_image_outside_canvas_dir_gets_a_namespaced_dest_rel() {
        let canvas_dir = temp_dir("asset-base-dest-rel-canvas-dir");
        let include_dir = temp_dir("asset-base-dest-rel-include-dir");
        fs::create_dir_all(canvas_dir.join(".meshfox")).unwrap();
        fs::write(
            canvas_dir.join(".meshfox/config.toml"),
            format!("[files]\nallow = [{:?}]\n", include_dir.to_string_lossy()),
        )
        .unwrap();
        write(&include_dir, "shot.png", b"bytes");

        let mut c =
            canvas("# Root\n<!-- meshfox:node id=\"root\" -->\n\n![Screenshot](shot.png)\n");
        c.nodes[0].asset_base = Some(include_dir.to_string_lossy().into_owned());

        let (_site, assets) = build(&c, &canvas_dir, None);
        assert_eq!(assets.len(), 1, "{assets:?}");
        assert_eq!(assets[0].dest_rel, "_include-assets/shot.png");
        // The ordinary canvas-relative fallback route can't serve this (it's
        // confined to `canvas_dir`, and this asset lives outside it) — a
        // worker-routed copy step needs `include_asset` instead, exactly the
        // `dir`/`file` pair `GET /api/include-asset` expects.
        assert_eq!(
            assets[0].include_asset,
            Some((
                include_dir.to_string_lossy().into_owned(),
                "shot.png".to_string()
            ))
        );

        fs::remove_dir_all(&canvas_dir).ok();
        fs::remove_dir_all(&include_dir).ok();
    }

    // The common real-world shape (`README.md`/`SPEC.md` includes in this
    // very repo): the include target lives in the *same* directory as the
    // primary canvas, or a subdirectory of it — `asset_base` is set, but
    // `dest_rel` should stay a plain canvas-relative path, unnamespaced,
    // exactly as if `asset_base` had never been introduced.
    #[test]
    fn an_asset_base_image_nested_under_canvas_dir_gets_a_plain_dest_rel() {
        let canvas_dir = temp_dir("asset-base-nested-canvas-dir");
        let include_dir = canvas_dir.join("included");
        fs::create_dir_all(&include_dir).unwrap();
        write(&include_dir, "shot.png", b"bytes");

        let mut c =
            canvas("# Root\n<!-- meshfox:node id=\"root\" -->\n\n![Screenshot](shot.png)\n");
        c.nodes[0].asset_base = Some(include_dir.to_string_lossy().into_owned());

        let (_site, assets) = build(&c, &canvas_dir, None);
        assert_eq!(assets.len(), 1, "{assets:?}");
        assert_eq!(assets[0].dest_rel, "included/shot.png");
        // Nested under canvas_dir — the ordinary fallback route can serve
        // it directly, no `/api/include-asset` round trip needed.
        assert_eq!(assets[0].include_asset, None);

        fs::remove_dir_all(&canvas_dir).ok();
    }

    // TODO.canvas.md: "Опция: копировать file-таргет в dist; canvas-таргет
    // — ошибка" — `--copy-files`'s own core support, via
    // `build_for_static_export(..., copy_files: true)`.
    #[test]
    fn copy_files_queues_a_plain_file_nodes_target_as_an_asset() {
        let dir = temp_dir("copy-files-plain");
        write(&dir, "report.pdf", b"not a real pdf, just bytes");
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "## Report\n<!-- meshfox:node id=\"f\" type=\"file\" -->\n\n[report](report.pdf)\n",
        ));

        let (site, assets, canvas_links) =
            build_for_static_export(&c, &dir, &dir, "", None, None, true, false).unwrap();
        assert_eq!(
            site.find("f").unwrap().target.as_deref(),
            Some("report.pdf")
        );
        assert!(canvas_links.is_empty(), "{canvas_links:?}");
        assert_eq!(assets.len(), 1, "{assets:?}");
        assert_eq!(assets[0].dest_rel, "report.pdf");
        assert_eq!(
            fs::read(&assets[0].source).unwrap(),
            b"not a real pdf, just bytes"
        );

        fs::remove_dir_all(&dir).ok();
    }

    // Regression test for a real bug, caught by hand rendering this repo's
    // own README.md with `--copy-files --recursive`: `NodeView.target` was
    // correctly rewritten, every file actually landed in `--out` — but the
    // bundled `site-template/` never reads `target` at all, only
    // `html_body` (the node's own rendered Markdown) — which was still
    // going through the *old* `resolve_link_url`/`links_base_url` path,
    // completely unaware `--copy-files` existed. Every generated page
    // existed; nothing on the site actually linked to any of them.
    // `links_base_url` set here specifically so the two paths' outputs
    // provably differ if the fix ever regresses.
    #[test]
    fn copy_files_rewrites_the_visible_link_not_just_node_view_target() {
        let dir = temp_dir("copy-files-visible-link");
        write(&dir, "report.pdf", b"bytes");
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "## Report\n<!-- meshfox:node id=\"f\" type=\"file\" -->\n\n[report](report.pdf)\n",
        ));

        let (site, _assets, _canvas_links) = build_for_static_export(
            &c,
            &dir,
            &dir,
            "",
            Some("https://example.com/repo"),
            None,
            true,
            false,
        )
        .unwrap();
        let f = site.find("f").unwrap();
        assert_eq!(f.target.as_deref(), Some("report.pdf"));
        assert!(
            f.html_body.contains("href=\"report.pdf\""),
            "the visible link must match NodeView.target, not links_base_url: {}",
            f.html_body
        );
        assert!(
            !f.html_body.contains("https://example.com/repo"),
            "{}",
            f.html_body
        );

        fs::remove_dir_all(&dir).ok();
    }

    // Same regression, `--recursive` case: the visible link must point at
    // the rendered nested page, not the old links_base_url-prefixed target.
    #[test]
    fn recursive_rewrites_the_visible_link_not_just_node_view_target() {
        let dir = temp_dir("recursive-visible-link");
        write(
            &dir,
            "other.canvas.md",
            b"# Other\n<!-- meshfox:node id=\"root\" -->\n",
        );
        write(
            &dir,
            "doc.canvas.md",
            b"unused: build() is given `c` directly, not read from disk",
        );
        let root_path = dir.join("doc.canvas.md");
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "## Other\n<!-- meshfox:node id=\"f\" type=\"file\" -->\n\n[other](other.canvas.md)\n",
        ));

        let (site, _assets, _canvas_links) = build_for_static_export(
            &c,
            &dir,
            &root_path,
            "",
            Some("https://example.com/repo"),
            None,
            true,
            true,
        )
        .unwrap();
        let f = site.find("f").unwrap();
        assert_eq!(f.target.as_deref(), Some("other/index.html"));
        assert!(
            f.html_body.contains("href=\"other/index.html\""),
            "{}",
            f.html_body
        );

        fs::remove_dir_all(&dir).ok();
    }

    // User's own clarification: a `display="code"` target is already
    // inlined into the HTML — copying it alongside would just be dead
    // weight, nobody follows that link.
    #[test]
    fn copy_files_never_copies_a_display_code_targets_content() {
        let dir = temp_dir("copy-files-display-code");
        write(&dir, "snippet.txt", b"inlined already");
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "## Snippet\n<!-- meshfox:node id=\"f\" type=\"file\" display=\"code\" -->\n\n",
            "[snippet](snippet.txt)\n",
        ));

        let (_site, assets, _canvas_links) =
            build_for_static_export(&c, &dir, &dir, "", None, None, true, false).unwrap();
        assert!(assets.is_empty(), "{assets:?}");

        fs::remove_dir_all(&dir).ok();
    }

    // `--copy-files` only ever applies to a `file`-node's own target — a
    // `link`-type node (external/preview reference) is left exactly as
    // `resolve_link_url` already handles it, same as without the flag.
    #[test]
    fn copy_files_never_touches_a_link_type_nodes_target() {
        let dir = temp_dir("copy-files-link-node");
        write(&dir, "sibling.md", b"# irrelevant");
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "## Ref\n<!-- meshfox:node id=\"l\" type=\"link\" -->\n\n[sibling](sibling.md)\n",
        ));

        let (site, assets, _canvas_links) =
            build_for_static_export(&c, &dir, &dir, "", None, None, true, false).unwrap();
        assert_eq!(
            site.find("l").unwrap().target.as_deref(),
            Some("sibling.md")
        );
        assert!(assets.is_empty(), "{assets:?}");

        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn copy_files_errors_on_a_canvas_md_target_instead_of_copying_it() {
        let dir = temp_dir("copy-files-canvas-target");
        write(
            &dir,
            "other.canvas.md",
            b"# Other\n<!-- meshfox:node id=\"root\" -->\n",
        );
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "## Other\n<!-- meshfox:node id=\"f\" type=\"file\" -->\n\n[other](other.canvas.md)\n",
        ));

        let errors =
            build_for_static_export(&c, &dir, &dir, "", None, None, true, false).unwrap_err();
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert_eq!(errors[0].node_id, "f");
        assert_eq!(errors[0].target, "other.canvas.md");

        fs::remove_dir_all(&dir).ok();
    }

    // Without `--copy-files` (plain `build`), a `.canvas.md` target is just
    // an ordinary, untouched link — exactly today's pre-`--copy-files`
    // behavior, not a new error mode for anyone who never passes the flag.
    #[test]
    fn without_copy_files_a_canvas_md_target_is_left_as_a_plain_link() {
        let dir = temp_dir("no-copy-files-canvas-target");
        write(
            &dir,
            "other.canvas.md",
            b"# Other\n<!-- meshfox:node id=\"root\" -->\n",
        );
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "## Other\n<!-- meshfox:node id=\"f\" type=\"file\" -->\n\n[other](other.canvas.md)\n",
        ));

        let (site, assets) = build(&c, &dir, None);
        assert_eq!(
            site.find("f").unwrap().target.as_deref(),
            Some("other.canvas.md")
        );
        assert!(assets.is_empty(), "{assets:?}");

        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn links_base_url_is_joined_with_the_path_from_the_root_canvas_directory() {
        let dir = temp_dir("links-nested");
        let sub = dir.join("sub");
        fs::create_dir_all(&sub).unwrap();
        write(&dir, "doc.canvas.md", b"unused: `c` is given directly");
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "[a](helper.py) [b](../top.md#x) [c](./dir/) [d](../../out.md)\n",
        ));
        let links = "https://github.com/me/repo/blob/main/";
        let root_path = dir.join("doc.canvas.md");

        // Rendered as a page of its own, one directory below the root canvas.
        let (nested, ..) =
            build_for_static_export(&c, &sub, &root_path, "sub", Some(links), None, true, true)
                .unwrap();
        let body = &nested.root.html_body;
        for want in [
            "href=\"https://github.com/me/repo/blob/main/sub/helper.py\"",
            "href=\"https://github.com/me/repo/blob/main/top.md#x\"",
            "href=\"https://github.com/me/repo/blob/main/sub/dir/\"",
            // Climbing out of the root is left as written.
            "href=\"https://github.com/me/repo/blob/main/../../out.md\"",
        ] {
            assert!(body.contains(want), "{want} missing from {body}");
        }

        // The root canvas itself: as written.
        let (top, ..) =
            build_for_static_export(&c, &dir, &root_path, "", Some(links), None, true, true)
                .unwrap();
        assert!(
            top.root
                .html_body
                .contains("href=\"https://github.com/me/repo/blob/main/helper.py\""),
            "{}",
            top.root.html_body
        );
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn recursive_sends_a_plain_link_to_a_canvas_to_its_rendered_page() {
        let dir = temp_dir("recursive-plain-link");
        write(
            &dir,
            "other.canvas.md",
            b"# Other\n<!-- meshfox:node id=\"root\" -->\n",
        );
        write(&dir, "notes.txt", b"not a canvas");
        write(&dir, "doc.canvas.md", b"unused: `c` is given directly");
        let root_path = dir.join("doc.canvas.md");
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "See [other](other.canvas.md#sec), [notes](notes.txt) and [web](https://example.com).\n",
        ));

        let links = "https://github.com/me/repo/blob/main/";
        let (site, _assets, canvas_links) =
            build_for_static_export(&c, &dir, &root_path, "", Some(links), None, true, true)
                .unwrap();
        let body = &site.root.html_body;
        assert!(
            body.contains("href=\"other/index.html#node-sec\""),
            "{body}"
        );
        assert!(
            body.contains(&format!("href=\"{links}notes.txt\"")),
            "a plain file keeps going to links_base_url: {body}"
        );
        assert!(body.contains("href=\"https://example.com\""), "{body}");
        assert_eq!(canvas_links.len(), 1, "{canvas_links:?}");
        assert_eq!(canvas_links[0].subdir, "other");

        // Without `--recursive` there is no page to go to: unchanged.
        let (site, _assets, canvas_links) =
            build_for_static_export(&c, &dir, &root_path, "", Some(links), None, false, false)
                .unwrap();
        assert!(
            site.root
                .html_body
                .contains(&format!("href=\"{links}other.canvas.md#sec\"")),
            "{}",
            site.root.html_body
        );
        assert!(canvas_links.is_empty());
        fs::remove_dir_all(&dir).ok();
    }

    // TODO.canvas.md: "Опция рекурсивного рендеринга canvas-таргетов" —
    // `--recursive`'s own core support (`copy_files: true, recursive: true`).
    #[test]
    fn recursive_rewrites_a_sibling_canvas_target_to_its_own_rendered_page() {
        let dir = temp_dir("recursive-sibling");
        write(
            &dir,
            "other.canvas.md",
            b"# Other\n<!-- meshfox:node id=\"root\" -->\n",
        );
        // `root_canvas_path` must exist on disk to canonicalize — a
        // non-canonical fallback here would desync from `resolved` (always
        // canonical, via `confine`) and spuriously hit the
        // `external-pages/` fallback (see `canvas_link_subdir`'s own doc
        // comment) even though `other.canvas.md` genuinely lives right next
        // to it.
        write(
            &dir,
            "doc.canvas.md",
            b"unused: build() is given `c` directly, not read from disk",
        );
        let root_path = dir.join("doc.canvas.md");
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "## Other\n<!-- meshfox:node id=\"f\" type=\"file\" -->\n\n[other](other.canvas.md)\n",
        ));

        let (site, _assets, canvas_links) =
            build_for_static_export(&c, &dir, &root_path, "", None, None, true, true).unwrap();
        assert_eq!(
            site.find("f").unwrap().target.as_deref(),
            Some("other/index.html")
        );
        assert_eq!(canvas_links.len(), 1, "{canvas_links:?}");
        assert_eq!(canvas_links[0].subdir, "other");
        assert_eq!(
            canvas_links[0].resolved,
            dir.canonicalize().unwrap().join("other.canvas.md")
        );

        fs::remove_dir_all(&dir).ok();
    }

    // A plain Markdown file (not a `.canvas.md`) is rendered as a document
    // page: queued as `PageKind::Document` under its own stem.
    #[test]
    fn recursive_queues_a_plain_markdown_target_as_a_document_page() {
        let dir = temp_dir("recursive-document");
        write(
            &dir,
            "SPEC.md",
            b"# The spec\n\nBody.\n\n## Part\n\nMore.\n",
        );
        write(&dir, "doc.canvas.md", b"unused");
        let root_path = dir.join("doc.canvas.md");
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "## Spec\n<!-- meshfox:node id=\"f\" type=\"file\" -->\n\n[spec](SPEC.md)\n",
        ));

        let (site, _assets, canvas_links) =
            build_for_static_export(&c, &dir, &root_path, "", None, None, true, true).unwrap();
        assert_eq!(
            site.find("f").unwrap().target.as_deref(),
            Some("SPEC/index.html")
        );
        assert_eq!(canvas_links.len(), 1, "{canvas_links:?}");
        assert_eq!(canvas_links[0].subdir, "SPEC");
        assert_eq!(canvas_links[0].kind, PageKind::Document);

        // Without --recursive it is still just copied, not rendered.
        let (site, assets, canvas_links) =
            build_for_static_export(&c, &dir, &root_path, "", None, None, true, false).unwrap();
        assert_eq!(site.find("f").unwrap().target.as_deref(), Some("SPEC.md"));
        assert_eq!(assets.len(), 1);
        assert!(canvas_links.is_empty());

        fs::remove_dir_all(&dir).ok();
    }

    // A `button` fence can't run in a static page: it becomes its caption and
    // links to the nodes its `deps=` live in, and is dropped when there is
    // nothing to link to.
    #[test]
    fn a_button_fence_becomes_links_to_its_dependency_nodes() {
        let dir = temp_dir("button-fence");
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "```button name=\"go\" deps=\"install/install,tests/unit,install/other\"\n",
            "🔨 Install *it*\n",
            "```\n\n",
            "```button name=\"self\" deps=\"go\"\nSame node\n```\n\n",
            "```button name=\"nowhere\" deps=\"missing/x\"\nNowhere\n```\n\n",
            "## Install\n<!-- meshfox:node id=\"install\" -->\n\n",
            "```bash name=\"install\"\necho hi\n```\n\n",
            "## Unit tests\n<!-- meshfox:node id=\"tests\" -->\n\n",
            "```bash name=\"unit\"\necho t\n```\n",
        ));
        let (site, _assets, _links) = build_for_static_export(
            &c,
            &dir,
            &dir.join("doc.canvas.md"),
            "",
            None,
            None,
            false,
            false,
        )
        .unwrap();
        let body = &site.root.html_body;
        assert!(
            body.contains("<strong>🔨 Install *it*</strong> → <a href=\"#node-install\">Install</a>, <a href=\"#node-tests\">Unit tests</a>"),
            "{body}"
        );
        assert!(!body.contains("language-button"), "{body}");
        assert!(
            !body.contains("Same node") && !body.contains("Nowhere"),
            "{body}"
        );

        fs::remove_dir_all(&dir).ok();
    }

    // A plain `.md` that opens with the `meshfox:canvas` marker is a canvas
    // (same check as everywhere else), not a document: queued as
    // `PageKind::Canvas`, in a directory named after its stem.
    #[test]
    fn recursive_treats_a_marked_plain_markdown_target_as_a_canvas() {
        let dir = temp_dir("recursive-marked-md");
        write(
            &dir,
            "notes.md",
            b"<!-- meshfox:canvas -->\n# Notes\n<!-- meshfox:node id=\"root\" -->\n",
        );
        write(&dir, "doc.canvas.md", b"unused");
        let root_path = dir.join("doc.canvas.md");
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "## Notes\n<!-- meshfox:node id=\"f\" type=\"file\" -->\n\n[notes](notes.md)\n",
        ));

        let (site, _assets, canvas_links) =
            build_for_static_export(&c, &dir, &root_path, "", None, None, true, true).unwrap();
        assert_eq!(
            site.find("f").unwrap().target.as_deref(),
            Some("notes/index.html")
        );
        assert_eq!(canvas_links[0].kind, PageKind::Canvas);
        assert_eq!(canvas_links[0].subdir, "notes");

        fs::remove_dir_all(&dir).ok();
    }

    // The document's first `# ` line is its title; its headings stay inside
    // the one body instead of becoming nodes.
    #[test]
    fn a_canvas_pages_own_anchors_lead_to_its_nodes() {
        let canvas = Canvas::from_markdown(
            "<!-- meshfox:canvas -->\n# Home\n<!-- meshfox:node id=\"root\" -->\n\n\
             [a](#second) [b](#the-second-one) [c](#elsewhere) [d]($OUT/x.json)\n\n\
             ## The second one\n<!-- meshfox:node id=\"second\" -->\n",
        )
        .unwrap();
        let site = node_anchors(&canvas, PageKind::Canvas);
        assert_eq!(site["second"], "second");
        assert_eq!(site["the-second-one"], "second");
        assert!(!site.contains_key("elsewhere"));
        assert!(node_anchors(&canvas, PageKind::Document).is_empty());
    }

    #[test]
    fn a_document_page_is_one_node_titled_by_its_first_heading() {
        let dir = temp_dir("document-page");
        write(
            &dir,
            "SPEC.md",
            b"\n# The spec\n\nBody.\n\n## Part\n\nMore.\n",
        );
        let root_path = dir.join("doc.canvas.md");
        let access =
            meshfox_core::FileAccess::from_values(&dir.join(".static-export"), Default::default());

        let (site, _assets) = build_document_for_static_export(
            &dir.join("SPEC.md"),
            &root_path,
            "SPEC",
            None,
            false,
            &access,
        )
        .unwrap();
        assert_eq!(site.title, "The spec");
        assert!(site.root.children.is_empty());
        assert!(
            site.root.html_body.contains("<p>Body.</p>"),
            "{}",
            site.root.html_body
        );
        assert!(
            site.root.html_body.contains("<h2 id=\"part\">Part</h2>"),
            "{}",
            site.root.html_body
        );
        assert!(
            !site.root.html_body.contains("The spec"),
            "title is not repeated in the body"
        );

        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_document_without_a_heading_is_titled_by_its_file_stem() {
        let (title, body) = split_document_title("Just prose.\n", Path::new("notes.md"));
        assert_eq!(title, "notes");
        assert_eq!(body, "Just prose.\n");
    }

    // `other.canvas.md#some-node` deep-links to a specific node — carried
    // over as `#node-some-node`, matching the bundled template's own
    // per-node anchor convention (`site-template/_macros.html.tera`'s
    // `id="node-{{ n.id }}"`), not just dropped.
    #[test]
    fn recursive_carries_a_deep_link_fragment_over_as_a_node_anchor() {
        let dir = temp_dir("recursive-fragment");
        write(
            &dir,
            "other.canvas.md",
            b"# Other\n<!-- meshfox:node id=\"root\" -->\n",
        );
        write(
            &dir,
            "doc.canvas.md",
            b"unused: build() is given `c` directly, not read from disk",
        );
        let root_path = dir.join("doc.canvas.md");
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "## Other\n<!-- meshfox:node id=\"f\" type=\"file\" -->\n\n",
            "[other](other.canvas.md#some-node)\n",
        ));

        let (site, _assets, _canvas_links) =
            build_for_static_export(&c, &dir, &root_path, "", None, None, true, true).unwrap();
        assert_eq!(
            site.find("f").unwrap().target.as_deref(),
            Some("other/index.html#node-some-node")
        );

        fs::remove_dir_all(&dir).ok();
    }

    // A link back to the root canvas itself (directly, or as the closing
    // edge of a longer cycle) must resolve to wherever the root *actually*
    // renders (`--out`'s own top level, `current_slot: ""`) — not to a
    // nonexistent filename-derived subdirectory `canvas_link_subdir` would
    // naively compute for it like any other target.
    #[test]
    fn recursive_a_link_back_to_the_root_canvas_resolves_to_the_out_root() {
        let dir = temp_dir("recursive-root-cycle");
        let root_path = dir.join("doc.canvas.md");
        let c = canvas(concat!(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
            "## Self\n<!-- meshfox:node id=\"f\" type=\"file\" -->\n\n[self](doc.canvas.md)\n",
        ));
        write(
            &dir,
            "doc.canvas.md",
            b"unused: build() is given `c` directly, not read from disk",
        );

        let (site, _assets, canvas_links) =
            build_for_static_export(&c, &dir, &root_path, "", None, None, true, true).unwrap();
        assert_eq!(
            site.find("f").unwrap().target.as_deref(),
            Some("./index.html")
        );
        assert_eq!(canvas_links[0].subdir, "");

        fs::remove_dir_all(&dir).ok();
    }

    // The same link, followed from a canvas already nested one level deep
    // (`current_slot: "other"`) — the relative path back to the root needs
    // an extra `../` to still land on `--out`'s own top level, not on
    // `other/index.html` (its own page) or `other/../index.html` written
    // out literally.
    #[test]
    fn recursive_a_link_back_to_the_root_from_a_nested_canvas_climbs_out_correctly() {
        let dir = temp_dir("recursive-root-cycle-nested");
        write(
            &dir,
            "doc.canvas.md",
            b"unused: build() is given `c` directly, not read from disk",
        );
        let root_path = dir.join("doc.canvas.md");
        let c = canvas(concat!(
            "# Other\n<!-- meshfox:node id=\"root\" -->\n\n",
            "## Back\n<!-- meshfox:node id=\"f\" type=\"file\" -->\n\n[back](doc.canvas.md)\n",
        ));

        let (site, _assets, _canvas_links) =
            build_for_static_export(&c, &dir, &root_path, "other", None, None, true, true).unwrap();
        assert_eq!(
            site.find("f").unwrap().target.as_deref(),
            Some("../index.html")
        );

        fs::remove_dir_all(&dir).ok();
    }

    // A canvas link is confined to *its own linking node's* directory, same
    // boundary an image/asset reference already has (`meshfox_core::file_read::
    // confine`, via `resolve_canvas_relative`) — a `../other.canvas.md` that
    // would have to climb out of the linking canvas's own directory doesn't
    // resolve there either, `--recursive` or not, so it's left as a plain,
    // untouched link (the `None` branch of `resolve_file_target_for_copy`'s
    // own match, same "leave it alone" outcome an out-of-bounds image gets)
    // rather than either an error or a silently-broken rewritten href.
    #[test]
    fn recursive_a_canvas_target_outside_the_linking_nodes_own_directory_is_left_untouched() {
        let root_dir = temp_dir("recursive-confinement-root");
        let nested_dir = root_dir.join("nested");
        fs::create_dir_all(&nested_dir).unwrap();
        write(
            &root_dir,
            "doc.canvas.md",
            b"unused: build() is given `c` directly, not read from disk",
        );
        write(
            &root_dir,
            "sibling.canvas.md",
            b"# Sibling\n<!-- meshfox:node id=\"root\" -->\n",
        );
        let root_path = root_dir.join("doc.canvas.md");
        // `c` here stands in for `nested/b.canvas.md`'s own resolved
        // content — `canvas_dir` (`nested_dir`) is what confinement is
        // checked against, matching its real location on disk.
        let c = canvas(concat!(
            "# B\n<!-- meshfox:node id=\"root\" -->\n\n",
            "## Escape\n<!-- meshfox:node id=\"f\" type=\"file\" -->\n\n",
            "[sibling](../sibling.canvas.md)\n",
        ));

        let (site, _assets, canvas_links) = build_for_static_export(
            &c,
            &nested_dir,
            &root_path,
            "nested",
            None,
            None,
            true,
            true,
        )
        .unwrap();
        assert_eq!(
            site.find("f").unwrap().target.as_deref(),
            Some("../sibling.canvas.md"),
            "escaping the linking node's own directory must leave the link untouched, not rewrite or error"
        );
        assert!(canvas_links.is_empty(), "{canvas_links:?}");

        fs::remove_dir_all(&root_dir).ok();
    }

    #[test]
    fn relative_slot_path_from_root_to_a_nested_slot_is_just_the_slot() {
        assert_eq!(relative_slot_path("", "sub/other"), "sub/other");
    }

    #[test]
    fn relative_slot_path_between_sibling_nested_slots_climbs_out_once() {
        assert_eq!(relative_slot_path("sub/b", "sub/other"), "../other");
    }

    #[test]
    fn relative_slot_path_from_a_nested_slot_to_root_climbs_out_fully() {
        assert_eq!(relative_slot_path("sub/b", ""), "../..");
    }

    #[test]
    fn relative_slot_path_between_identical_slots_is_dot() {
        assert_eq!(relative_slot_path("a/b", "a/b"), ".");
    }

    #[test]
    fn canvas_link_subdir_outside_the_root_dir_is_still_deterministic() {
        let root_dir = temp_dir("canvas-link-subdir-root");
        let outside = temp_dir("canvas-link-subdir-outside").join("other.canvas.md");
        let a = canvas_link_subdir(&outside, &root_dir);
        let b = canvas_link_subdir(&outside, &root_dir);
        assert_eq!(a, b, "same inputs must give the same subdir every time");
        assert!(a.starts_with("external-pages/"), "{a}");

        fs::remove_dir_all(&root_dir).ok();
        fs::remove_dir_all(outside.parent().unwrap()).ok();
    }

    #[test]
    fn external_image_url_is_never_queued_as_an_asset() {
        let dir = temp_dir("image-external");
        let c = canvas(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n![x](https://example.com/x.png)\n",
        );

        let (site, assets) = build(&c, &dir, None);
        assert!(
            site.find("root")
                .unwrap()
                .html_body
                .contains("src=\"https://example.com/x.png\""),
            "{}",
            site.find("root").unwrap().html_body
        );
        assert!(assets.is_empty());

        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn display_code_file_node_gets_its_target_inlined() {
        let dir = temp_dir("code-preview");
        write(&dir, "hello.rs", b"fn main() {\n    println!(\"hi\");\n}\n");
        let c = canvas(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n\
             ## Src\n<!-- meshfox:node id=\"src\" type=\"file\" display=\"code\" -->\n\n[hello.rs](hello.rs)\n",
        );

        let (site, assets) = build(&c, &dir, None);
        let src = site.find("src").unwrap();
        assert!(src.html_body.contains("language-rust"), "{}", src.html_body);
        assert!(src.html_body.contains("println!"), "{}", src.html_body);
        // Inlined, not copied — no separate asset needed for a code preview.
        assert!(assets.is_empty());

        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn display_code_file_node_puts_its_caption_above_the_preview() {
        let dir = temp_dir("code-preview-caption");
        write(&dir, "hello.rs", b"fn main() {}\n");
        let c = canvas(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n\
             ## Src\n<!-- meshfox:node id=\"src\" type=\"file\" display=\"code\" -->\n\n\
             [hello.rs](hello.rs)\n\nA short **caption**.\n",
        );

        let (site, _assets) = build(&c, &dir, None);
        let src = site.find("src").unwrap();
        assert!(src.html_body.contains("language-rust"), "{}", src.html_body);
        let caption_at = src
            .html_body
            .find("<strong>caption</strong>")
            .unwrap_or_else(|| panic!("caption missing: {}", src.html_body));
        let preview_at = src
            .html_body
            .find("language-rust")
            .unwrap_or_else(|| panic!("preview missing: {}", src.html_body));
        assert!(
            caption_at < preview_at,
            "caption should render above the file preview: {}",
            src.html_body
        );

        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn link_node_renders_its_caption_below_the_plain_link() {
        // No dedicated branch for this in `build_node_view` — a `link`
        // node's `html_body` is just `render_markdown(&node.text, ...)`
        // whole, so the caption (already part of `node.text`) comes along
        // for free; this is the regression test for that staying true.
        let c = canvas(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n\
             ## Post\n<!-- meshfox:node id=\"post\" type=\"link\" -->\n\n\
             [example](https://example.com)\n\nA short note.\n",
        );

        let site = build_site(&c);
        let post = site.find("post").unwrap();
        assert!(post.html_body.contains("example.com"), "{}", post.html_body);
        assert!(
            post.html_body.contains("A short note."),
            "{}",
            post.html_body
        );
    }

    #[test]
    fn display_code_escapes_html_in_the_previewed_content() {
        let dir = temp_dir("code-preview-escape");
        write(&dir, "snippet.html", b"<script>alert(1)</script>");
        let c = canvas(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n\
             ## Src\n<!-- meshfox:node id=\"src\" type=\"file\" display=\"code\" -->\n\n[snippet.html](snippet.html)\n",
        );

        let (site, _assets) = build(&c, &dir, None);
        let src = site.find("src").unwrap();
        assert!(
            src.html_body.contains("&lt;script&gt;"),
            "{}",
            src.html_body
        );
        assert!(
            !src.html_body.contains("<script>alert"),
            "{}",
            src.html_body
        );

        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn display_code_falls_back_to_a_link_for_a_binary_target() {
        let dir = temp_dir("code-preview-binary");
        write(&dir, "blob.bin", &[0u8, 1, 2, 3, 0, 5]);
        let c = canvas(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n\
             ## Src\n<!-- meshfox:node id=\"src\" type=\"file\" display=\"code\" -->\n\n[blob.bin](blob.bin)\n",
        );

        let (site, _assets) = build(&c, &dir, None);
        let src = site.find("src").unwrap();
        assert!(!src.html_body.contains("<pre>"), "{}", src.html_body);
        assert!(
            src.html_body.contains("href=\"blob.bin\""),
            "{}",
            src.html_body
        );

        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn display_code_falls_back_to_a_link_when_the_target_is_missing() {
        let dir = temp_dir("code-preview-missing");
        let c = canvas(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n\
             ## Src\n<!-- meshfox:node id=\"src\" type=\"file\" display=\"code\" -->\n\n[nope.rs](nope.rs)\n",
        );

        let (site, _assets) = build(&c, &dir, None);
        let src = site.find("src").unwrap();
        assert!(
            src.html_body.contains("href=\"nope.rs\""),
            "{}",
            src.html_body
        );

        fs::remove_dir_all(&dir).ok();
    }

    const TABLE_CANVAS: &str = "# Root\n<!-- meshfox:node id=\"root\" -->\n\n\
         ## Sales\n<!-- meshfox:node id=\"sales\" type=\"file\" display=\"table\" -->\n\n[sales.csv](sales.csv)\n";

    fn sample_table(total_rows: u64) -> TablePreview {
        let col = |name: &str, ty: &str, kind: &str| TablePreviewColumn {
            name: name.into(),
            col_type: ty.into(),
            kind: kind.into(),
        };
        TablePreview {
            columns: vec![
                col("id", "BIGINT", "number"),
                col("note <b>", "VARCHAR", "text"),
            ],
            rows: vec![
                vec![Some("1".into()), Some("a < b & \"c\"".into())],
                vec![Some("22".into()), None],
            ],
            total_rows,
            file_size: 2048,
        }
    }

    fn previews_with(node: &str, table: TablePreview) -> NodePreviews {
        let mut previews = NodePreviews::default();
        previews.tables.insert(node.to_string(), table);
        previews
    }

    #[test]
    fn display_table_renders_the_head_as_an_escaped_grid() {
        let dir = temp_dir("table-grid");
        let c = canvas(TABLE_CANVAS);
        let previews = previews_with("sales", sample_table(2));

        let (site, _assets) = build_with_previews(&c, &dir, None, Some(&previews));
        let html = &site.find("sales").unwrap().html_body;
        assert!(
            html.contains("<p class=\"file-table-status\">2 rows \u{d7} 2 cols</p>"),
            "{html}"
        );
        // All rows shown: no "first N shown" suffix.
        assert!(!html.contains("shown"), "{html}");
        assert!(
            html.contains("<th class=\"num\">id<span class=\"type\">bigint</span></th>"),
            "{html}"
        );
        // Names and values are escaped, not interpreted.
        assert!(html.contains("note &lt;b&gt;"), "{html}");
        assert!(html.contains("a &lt; b &amp; &quot;c&quot;"), "{html}");
        assert!(!html.contains("<b>"), "{html}");
        // Numbers are right-aligned, NULL is marked.
        assert!(html.contains("<td class=\"num\">22</td>"), "{html}");
        assert!(html.contains("<td class=\"null\">NULL</td>"), "{html}");
        assert!(html.contains("<td class=\"row-num\">2</td>"), "{html}");

        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn display_table_says_how_many_rows_are_not_shown() {
        let dir = temp_dir("table-truncated");
        let c = canvas(TABLE_CANVAS);
        let previews = previews_with("sales", sample_table(1_234_567));

        let (site, _assets) = build_with_previews(&c, &dir, None, Some(&previews));
        let html = &site.find("sales").unwrap().html_body;
        assert!(
            html.contains("1,234,567 rows \u{d7} 2 cols \u{b7} first 2 shown"),
            "{html}"
        );

        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn display_table_without_fetched_previews_is_just_its_link() {
        let dir = temp_dir("table-plain");
        let c = canvas(TABLE_CANVAS);

        // `build` has no worker to ask: no table, no error text, the link.
        let (site, _assets) = build(&c, &dir, None);
        let html = &site.find("sales").unwrap().html_body;
        assert!(html.contains("href=\"sales.csv\""), "{html}");
        assert!(!html.contains("file-table"), "{html}");

        // A fetched set with no entry for this node behaves the same.
        let (site, _assets) = build_with_previews(&c, &dir, None, Some(&NodePreviews::default()));
        let html = &site.find("sales").unwrap().html_body;
        assert!(html.contains("href=\"sales.csv\""), "{html}");
        assert!(!html.contains("file-table"), "{html}");

        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn display_table_puts_its_caption_above_the_grid() {
        let dir = temp_dir("table-caption");
        let c = canvas(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n\
             ## Sales\n<!-- meshfox:node id=\"sales\" type=\"file\" display=\"table\" -->\n\n\
             [sales.csv](sales.csv)\n\nQuarterly **numbers**.\n",
        );
        let previews = previews_with("sales", sample_table(2));

        let (site, _assets) = build_with_previews(&c, &dir, None, Some(&previews));
        let html = &site.find("sales").unwrap().html_body;
        let caption_at = html.find("<strong>numbers</strong>").expect("caption");
        let table_at = html.find("<table").expect("table");
        assert!(caption_at < table_at, "{html}");

        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn links_base_url_prefixes_a_relative_link_left_uncopied() {
        let dir = temp_dir("base-url-link");
        let c = canvas("# Root\n<!-- meshfox:node id=\"root\" -->\n\n[LICENSE](./LICENSE)\n");

        let (site, _assets) = build(&c, &dir, Some("https://example.com/repo"));
        assert!(
            site.find("root")
                .unwrap()
                .html_body
                .contains("href=\"https://example.com/repo/LICENSE\""),
            "{}",
            site.find("root").unwrap().html_body
        );

        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn links_base_url_never_touches_a_copied_image() {
        let dir = temp_dir("base-url-image");
        write(&dir, "shot.png", b"bytes");
        let c = canvas("# Root\n<!-- meshfox:node id=\"root\" -->\n\n![Screenshot](shot.png)\n");

        let (site, assets) = build(&c, &dir, Some("https://example.com/repo"));
        assert!(
            site.find("root")
                .unwrap()
                .html_body
                .contains("src=\"shot.png\""),
            "{}",
            site.find("root").unwrap().html_body
        );
        assert_eq!(assets.len(), 1);

        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn links_base_url_never_touches_an_external_link() {
        let dir = temp_dir("base-url-external");
        let c = canvas("# Root\n<!-- meshfox:node id=\"root\" -->\n\n[meshfox](https://github.com/example/meshfox)\n");

        let (site, _assets) = build(&c, &dir, Some("https://example.com/repo"));
        assert!(
            site.find("root")
                .unwrap()
                .html_body
                .contains("href=\"https://github.com/example/meshfox\""),
            "{}",
            site.find("root").unwrap().html_body
        );

        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn links_base_url_prefixes_a_link_type_nodes_target_too() {
        let dir = temp_dir("base-url-link-node");
        let c = canvas(
            "# Root\n<!-- meshfox:node id=\"root\" -->\n\n\
             ## Homepage\n<!-- meshfox:node id=\"homepage\" type=\"link\" -->\n\n[home](./docs/home.html)\n",
        );

        let (site, _assets) = build(&c, &dir, Some("https://example.com/repo"));
        let homepage = site.find("homepage").unwrap();
        assert_eq!(
            homepage.target.as_deref(),
            Some("https://example.com/repo/docs/home.html")
        );

        fs::remove_dir_all(&dir).ok();
    }
}
