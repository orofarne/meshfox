//! Where the web UI's static files come from.
//!
//! This crate doesn't embed `web/dist` itself: the `meshfox` binary crate does
//! (`meshfox-webui`) and hands the result over once at startup through
//! [`set_web_assets`]. Keeping the embedding out of here means a frontend-only
//! change doesn't recompile this (very large) crate.
//!
//! The source is an [`AssetSource`]: the embedded copy, or [`DirAssets`] (a
//! directory read from disk) — `meshfox_app::run_with_assets` picks the latter
//! when `MESHFOX_WEB_DIR` is set, so a release binary can serve a freshly built
//! `web/dist` without being rebuilt (`MESHFOX_WEB_DIR=web/dist meshfox view …`).

use std::borrow::Cow;
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;

/// A place the web UI's static files come from.
pub trait AssetSource: Send + Sync {
    /// Bytes of the asset at a relative path (no leading slash).
    fn get(&self, path: &str) -> Option<Cow<'static, [u8]>>;
    /// Paths of every asset.
    fn list(&self) -> Vec<String>;
}

/// Assets read from a directory on every request (so a rebuilt `web/dist` is
/// picked up without restarting).
pub struct DirAssets(PathBuf);

impl DirAssets {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self(dir.into())
    }

    /// The directory named by `MESHFOX_WEB_DIR`, if set and non-empty.
    pub fn from_env() -> Option<Self> {
        std::env::var_os("MESHFOX_WEB_DIR")
            .filter(|v| !v.is_empty())
            .map(Self::new)
    }
}

/// `rel` joined under `dir`, refusing anything that isn't a plain relative
/// path (no `..`, no absolute components).
fn safe_join(dir: &Path, rel: &str) -> Option<PathBuf> {
    let rel = Path::new(rel);
    rel.components()
        .all(|c| matches!(c, Component::Normal(_)))
        .then(|| dir.join(rel))
}

impl AssetSource for DirAssets {
    fn get(&self, path: &str) -> Option<Cow<'static, [u8]>> {
        std::fs::read(safe_join(&self.0, path)?)
            .ok()
            .map(Cow::Owned)
    }

    fn list(&self) -> Vec<String> {
        let mut out = Vec::new();
        collect(&self.0, &self.0, &mut out);
        out
    }
}

fn collect(root: &Path, dir: &Path, out: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect(root, &path, out);
        } else if let Ok(rel) = path.strip_prefix(root) {
            out.push(rel.to_string_lossy().replace('\\', "/"));
        }
    }
}

static SOURCE: OnceLock<Box<dyn AssetSource>> = OnceLock::new();

/// Registers the UI's source. The first call wins; later ones are ignored.
pub fn set_web_assets(source: Box<dyn AssetSource>) {
    let _ = SOURCE.set(source);
}

pub(crate) fn web_asset(path: &str) -> Option<Cow<'static, [u8]>> {
    SOURCE.get()?.get(path)
}

pub(crate) fn web_asset_paths() -> Vec<String> {
    SOURCE.get().map(|s| s.list()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_join_rejects_traversal_and_absolute_paths() {
        let dir = Path::new("/srv/dist");
        assert!(safe_join(dir, "assets/app.js").is_some());
        assert!(safe_join(dir, "../secret").is_none());
        assert!(safe_join(dir, "a/../../secret").is_none());
        assert!(safe_join(dir, "/etc/passwd").is_none());
    }

    #[test]
    fn dir_assets_read_and_list_files_and_refuse_to_escape() {
        let root = std::env::temp_dir().join(format!("meshfox-dirassets-{}", std::process::id()));
        std::fs::create_dir_all(root.join("assets")).unwrap();
        std::fs::write(root.join("index.html"), "hi").unwrap();
        std::fs::write(root.join("assets/a.js"), "x").unwrap();
        let src = DirAssets::new(&root);
        assert_eq!(src.get("index.html").as_deref(), Some(&b"hi"[..]));
        assert!(src.get("../index.html").is_none());
        let mut paths = src.list();
        paths.sort();
        assert_eq!(paths, ["assets/a.js", "index.html"]);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
