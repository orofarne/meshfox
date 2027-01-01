//! `meshfox static`: every page is built and every output file named before
//! anything is written, so an export that would lose or overwrite something
//! writes nothing.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Component, Path, PathBuf};

use crate::{
    canvas_git_commit, coordinator, error_chain, fetch_node_previews, static_page_url,
    template_asset_files, worker_client, write_output_file, SitemapEntry, TemplateConfig, VERSION,
};

pub fn fail(errors: &[impl std::fmt::Display]) -> ! {
    for error in errors {
        eprintln!("meshfox static: {error}");
    }
    std::process::exit(1);
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct RoutesFile {
    #[serde(default)]
    routes: BTreeMap<String, String>,
}

/// Reads a `--routes` file into canonical source path to page directory.
pub fn load_routes(path: &Path, entry: &Path) -> Result<HashMap<PathBuf, String>, String> {
    let shown = path.display();
    let text = std::fs::read_to_string(path).map_err(|e| format!("{shown}: {e}"))?;
    let file: RoutesFile = toml::from_str(&text).map_err(|e| format!("{shown}: {e}"))?;
    let base = entry
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let entry = entry.canonicalize().map_err(|e| e.to_string())?;
    let mut routes = HashMap::new();
    for (source, page) in file.routes {
        let resolved = base
            .join(&source)
            .canonicalize()
            .map_err(|e| format!("{shown}: source {source:?}: {e}"))?;
        if resolved == entry {
            return Err(format!(
                "{shown}: {source:?} is the input document, which stays at the root"
            ));
        }
        let dir = page.strip_suffix('/').unwrap_or(&page);
        let inside = !dir.is_empty()
            && !dir.contains('\\')
            && dir.split('/').all(|part| !matches!(part, "" | "." | ".."));
        if !inside {
            return Err(format!(
                "{shown}: {source:?} is routed to {page:?}, which is not a directory below the site root"
            ));
        }
        if routes.insert(resolved, dir.to_string()).is_some() {
            return Err(format!("{shown}: {source:?} names a source listed twice"));
        }
    }
    Ok(routes)
}

pub struct Request<'a> {
    pub entry: &'a Path,
    pub template_dir: &'a Path,
    pub tera: &'a tera::Tera,
    pub config: &'a TemplateConfig,
    pub copy_files: bool,
    pub recursive: bool,
    pub pretty_urls: bool,
    pub routes: HashMap<PathBuf, String>,
}

/// One source that gets a page, with what was read from it.
struct Source {
    path: PathBuf,
    canonical: PathBuf,
    slot: String,
    kind: meshfox_export::PageKind,
    /// The canvas as its worker serves it; `None` for a plain document.
    canvas: Option<(
        meshfox_core::Canvas,
        meshfox_export::NodePreviews,
        meshfox_core::FileAccess,
        u16,
    )>,
}

type Built = (
    meshfox_export::SiteData,
    Vec<meshfox_export::Asset>,
    Vec<meshfox_export::CanvasLinkTarget>,
);

impl Request<'_> {
    async fn read(&self, path: PathBuf, slot: String, kind: meshfox_export::PageKind) -> Source {
        let canonical = path.canonicalize().unwrap_or_else(|_| path.clone());
        let canvas = match kind {
            meshfox_export::PageKind::Canvas => {
                let port = coordinator::get_or_spawn(&path).await.unwrap_or_else(|e| {
                    fail(&[format!(
                        "failed to start or reach the worker for {}: {e}",
                        path.display()
                    )])
                });
                let canvas = worker_client::get_canvas(port).await.unwrap_or_else(|e| {
                    fail(&[format!(
                        "failed to read {} through the worker: {e}",
                        path.display()
                    )])
                });
                let previews = fetch_node_previews(port, &canvas)
                    .await
                    .unwrap_or_else(|errors| fail(&errors));
                let access = meshfox_core::FileAccess::for_canvas_path(&canvas, &path);
                Some((canvas, previews, access, port))
            }
            meshfox_export::PageKind::Document => None,
        };
        Source {
            path,
            canonical,
            slot,
            kind,
            canvas,
        }
    }

    fn build(&self, source: &Source, pages: &meshfox_export::PageMap) -> Built {
        let links_base_url = self.config.links_base_url.as_deref();
        let built = match &source.canvas {
            Some((canvas, previews, access, _)) => {
                // A bare file name has an empty parent, not a missing one.
                let dir = source
                    .path
                    .parent()
                    .filter(|p| !p.as_os_str().is_empty())
                    .unwrap_or_else(|| Path::new("."));
                meshfox_export::build_page_for_static_export(
                    canvas,
                    dir,
                    self.entry,
                    &source.slot,
                    links_base_url,
                    Some(previews),
                    self.copy_files,
                    self.recursive,
                    self.pretty_urls,
                    access,
                    pages,
                    source.kind,
                )
            }
            None => {
                let access = meshfox_core::FileAccess::for_canvas_path(
                    &meshfox_core::Canvas::default(),
                    self.entry,
                );
                meshfox_export::build_document_page(
                    &source.path,
                    self.entry,
                    &source.slot,
                    links_base_url,
                    self.pretty_urls,
                    &access,
                    pages,
                )
            }
        };
        built.unwrap_or_else(|errors| fail(&errors))
    }
}

/// Where an output file's bytes come from.
enum Contents {
    Rendered(Vec<u8>),
    Template(PathBuf),
    Asset(meshfox_export::Asset, Option<u16>),
}

pub struct PlannedFile {
    /// Path below the output directory, with `/` separators.
    dest: String,
    /// The source the file is written for, as shown in a conflict.
    owner: String,
    contents: Contents,
}

pub struct Site {
    pub files: Vec<PlannedFile>,
    pub sitemap_entries: Vec<SitemapEntry>,
}

fn join(slot: &str, rel: &str) -> String {
    if slot.is_empty() {
        rel.to_string()
    } else {
        format!("{slot}/{rel}")
    }
}

/// `dest` with `.` and `..` folded; `None` if it leaves the output directory.
fn inside_output(dest: &str) -> Option<String> {
    let mut parts: Vec<&str> = Vec::new();
    for component in Path::new(dest).components() {
        match component {
            Component::Normal(part) => parts.push(part.to_str()?),
            Component::CurDir => {}
            Component::ParentDir => {
                parts.pop()?;
            }
            Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// Every way the planned files would lose something, one line per pair of
/// sources.
fn conflicts(files: &[PlannedFile]) -> Vec<String> {
    let mut problems = Vec::new();
    let mut reported = HashSet::new();
    let mut taken: BTreeMap<&str, &PlannedFile> = BTreeMap::new();
    for file in files {
        if let Some(first) = taken.insert(file.dest.as_str(), file) {
            let same = match (&first.contents, &file.contents) {
                (Contents::Asset(a, _), Contents::Asset(b, _)) => a.source == b.source,
                _ => false,
            };
            if !same && reported.insert((first.owner.clone(), file.owner.clone())) {
                problems.push(format!(
                    "{} and {} would both write {}",
                    first.owner, file.owner, file.dest
                ));
            }
        }
    }
    // Where the file system ignores case these are one path, and where it
    // doesn't they are two addresses a reader can't tell apart.
    let mut spelled: HashMap<String, (&str, &str)> = HashMap::new();
    for file in files {
        let ends = file.dest.match_indices('/').map(|(at, _)| at);
        for end in ends.chain([file.dest.len()]) {
            let path = &file.dest[..end];
            let (first, owner) = *spelled
                .entry(path.to_lowercase())
                .or_insert((path, &file.owner));
            if first != path && reported.insert((owner.to_string(), file.owner.clone())) {
                problems.push(format!(
                    "{owner} writes {first} and {} writes {path}, which differ only in case",
                    file.owner
                ));
            }
        }
    }
    for file in files {
        for (at, _) in file.dest.match_indices('/') {
            if let Some(parent) = taken.get(&file.dest[..at]) {
                if reported.insert((parent.owner.clone(), file.owner.clone())) {
                    problems.push(format!(
                        "{} writes the file {}, which {} needs as a directory",
                        parent.owner,
                        &file.dest[..at],
                        file.owner
                    ));
                }
            }
        }
    }
    problems
}

/// Reads every page, then names every file the export would write. Exits
/// with every conflict found, before anything is written.
pub async fn plan(request: &Request<'_>) -> Site {
    // Depth first, in the order links appear; a source is read once however
    // many pages link to it.
    let mut pages = meshfox_export::PageMap {
        routes: request.routes.clone(),
        published: None,
    };
    let mut sources: Vec<Source> = Vec::new();
    let mut visited = HashSet::new();
    let mut queue = vec![(
        request.entry.to_path_buf(),
        String::new(),
        meshfox_export::PageKind::Canvas,
    )];
    while let Some((path, slot, kind)) = queue.pop() {
        if !visited.insert(path.canonicalize().unwrap_or_else(|_| path.clone())) {
            continue;
        }
        let source = request.read(path, slot, kind).await;
        let (_, _, links) = request.build(&source, &pages);
        // A document adds no pages of its own.
        if kind == meshfox_export::PageKind::Canvas {
            for link in links.into_iter().rev() {
                queue.push((link.resolved, link.subdir, link.kind));
            }
        }
        sources.push(source);
    }
    for unused in request.routes.keys().filter(|p| !visited.contains(*p)) {
        eprintln!(
            "meshfox static: warning: {} is routed but no page of this site links to it",
            unused.display()
        );
    }
    // Now that the published sources are known, links between them can be
    // written.
    pages.published = Some(sources.iter().map(|s| s.canonical.clone()).collect());

    let entry_dir = request
        .entry
        .canonicalize()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_default();
    let templates: Vec<String> = request
        .tera
        .get_template_names()
        // A `_`-prefixed basename is a partial, imported rather than rendered.
        .filter(|name| {
            !Path::new(name)
                .file_name()
                .and_then(std::ffi::OsStr::to_str)
                .is_some_and(|b| b.starts_with('_'))
        })
        .map(str::to_string)
        .collect();
    let assets_of_template =
        template_asset_files(request.template_dir).unwrap_or_else(|e| fail(&[e]));

    let mut files = Vec::new();
    let mut sitemap_entries = Vec::new();
    let mut outside = Vec::new();
    for source in &sources {
        let (site, assets, _) = request.build(source, &pages);
        let owner = source
            .canonical
            .strip_prefix(&entry_dir)
            .unwrap_or(&source.canonical)
            .display()
            .to_string();
        let mut add = |dest: String, contents: Contents| match inside_output(&dest) {
            Some(dest) => files.push(PlannedFile {
                dest,
                owner: owner.clone(),
                contents,
            }),
            None => outside.push(format!("{owner} would write outside the output: {dest}")),
        };

        let mut context = tera::Context::new();
        context.insert("site", &site);
        context.insert("page_kind", &source.kind);
        // Relative URL of the site root from this page (`./`, `../`, `../../`).
        let depth = source.slot.split('/').filter(|p| !p.is_empty()).count();
        context.insert(
            "root_href",
            &if depth == 0 {
                "./".to_string()
            } else {
                "../".repeat(depth)
            },
        );
        context.insert("icons", &request.config.icons);
        context.insert("meshfox_version", VERSION);
        let canvas_dir = source
            .path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        context.insert("canvas_commit", &canvas_git_commit(canvas_dir));

        for name in &templates {
            let page_rel = Path::new(name).with_extension("");
            let out_rel = join(&source.slot, &page_rel.to_string_lossy().replace('\\', "/"));
            // Each template output has its own URL, including non-index pages.
            let page_url = request
                .config
                .base_url
                .as_deref()
                .map(|base| static_page_url(base, &out_rel));
            context.insert("page_url", &page_url);
            let rendered = request.tera.render(name, &context).unwrap_or_else(|e| {
                let cause = error_chain(&e);
                eprintln!(
                    "meshfox static: failed to render {name} for {}: {cause}",
                    source.path.display()
                );
                if cause.contains("not found in context") {
                    eprintln!(
                        "meshfox static: the template uses a variable this meshfox ({VERSION}) \
                         does not provide — it may be written for a newer meshfox; update it, or \
                         guard the variable with `| default(value=...)`"
                    );
                }
                std::process::exit(1);
            });
            add(out_rel.clone(), Contents::Rendered(rendered.into_bytes()));
            sitemap_entries.push(SitemapEntry {
                out_rel,
                canvas_path: source.path.clone(),
            });
        }
        // Every page directory gets its own copy of the template's static
        // files, so a template's relative references work at any depth.
        for (path, rel) in &assets_of_template {
            add(join(&source.slot, rel), Contents::Template(path.clone()));
        }
        let port = source.canvas.as_ref().map(|c| c.3);
        for asset in assets {
            add(
                join(&source.slot, &asset.dest_rel),
                Contents::Asset(asset, port),
            );
        }
    }
    let mut problems = outside;
    problems.extend(conflicts(&files));
    if !problems.is_empty() {
        problems.push(
            "nothing was written; give pages that clash their own place with --routes".into(),
        );
        fail(&problems);
    }
    Site {
        files,
        sitemap_entries,
    }
}

impl Site {
    pub async fn write(&self, out_dir: &Path) {
        for file in &self.files {
            let bytes = match &file.contents {
                Contents::Rendered(bytes) => Ok(bytes.clone()),
                Contents::Template(path) => tokio::fs::read(path)
                    .await
                    .map_err(|e| format!("failed to read {}: {e}", path.display())),
                // Worker-routed where there is a worker: nothing here reads a
                // canvas's directory on its own.
                Contents::Asset(asset, port) => match (&asset.include_asset, port) {
                    (Some((dir, source)), Some(port)) => {
                        worker_client::get_include_asset(*port, dir, source).await
                    }
                    (None, Some(port)) => {
                        worker_client::get_relative_file(*port, &asset.dest_rel).await
                    }
                    (_, None) => tokio::fs::read(&asset.source)
                        .await
                        .map_err(|e| e.to_string()),
                }
                .map_err(|e| format!("failed to read {} through the worker: {e}", asset.dest_rel)),
            };
            let bytes = bytes.unwrap_or_else(|e| fail(&[e]));
            write_output_file(&out_dir.join(&file.dest), &bytes).unwrap_or_else(|e| fail(&[e]));
        }
    }
}
