//! Checks an exported site as a browser and a crawler would see it: every
//! local link, resource and fragment resolves, and the sitemap, the pages and
//! their canonical URLs agree.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Component, Path, PathBuf};

use scraper::{Html, Selector};

struct Page {
    ids: HashSet<String>,
    /// `(attribute, address as written)`.
    links: Vec<(&'static str, String)>,
    canonical: Vec<String>,
}

fn selector(css: &str) -> Selector {
    Selector::parse(css).expect("a valid selector")
}

/// The ids Paper's `contents.js` gives headings in the browser, so links to
/// them aren't reported as broken. Keep the two in step.
fn add_script_ids(document: &Html, ids: &mut HashSet<String>) {
    if document
        .select(&selector("script[src$='contents.js']"))
        .next()
        .is_none()
    {
        return;
    }
    let headings = selector(
        ".paper > article .node-body h2, .paper > article .node-body h3, \
         .paper > article .node-body h4, .paper > article .node-body h5, \
         .paper > article .node-body h6",
    );
    for heading in document.select(&headings) {
        if heading.value().id().is_some() {
            continue;
        }
        let text = heading.text().collect::<String>().trim().to_lowercase();
        let mut slug = String::new();
        for c in text.chars() {
            if c.is_alphanumeric() || c == '_' || c == '-' {
                slug.push(c);
            } else if !slug.ends_with('-') {
                slug.push('-');
            }
        }
        let slug = slug.strip_prefix('-').unwrap_or(&slug);
        let slug = slug.strip_suffix('-').unwrap_or(slug);
        let base = format!("heading-{}", if slug.is_empty() { "section" } else { slug });
        let mut id = base.clone();
        let mut suffix = 2;
        while ids.contains(&id) {
            id = format!("{base}-{suffix}");
            suffix += 1;
        }
        ids.insert(id);
    }
}

fn read_page(html: &str) -> Page {
    let document = Html::parse_document(html);
    let mut ids: HashSet<String> = document
        .select(&selector("[id]"))
        .filter_map(|e| e.value().id().map(str::to_string))
        .collect();
    add_script_ids(&document, &mut ids);
    let canonical = document
        .select(&selector("link[rel='canonical']"))
        .filter_map(|e| e.value().attr("href").map(str::to_string))
        .collect();
    let mut links = Vec::new();
    for element in document.select(&selector("[href], [src], [poster]")) {
        if element.value().attr("rel") == Some("canonical") {
            continue;
        }
        for attribute in ["href", "src", "poster"] {
            if let Some(value) = element.value().attr(attribute) {
                links.push((attribute, value.to_string()));
            }
        }
    }
    Page {
        ids,
        links,
        canonical,
    }
}

fn files_under(dir: &Path, found: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            files_under(&path, found);
        } else {
            found.push(path);
        }
    }
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = bytes
            .get(i + 1..i + 3)
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match (bytes[i], hex) {
            (b'%', Some(byte)) => {
                out.push(byte);
                i += 3;
            }
            (byte, _) => {
                out.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Whether `address` names a scheme (`https:`, `data:`, `mailto:`) or a host.
fn is_external(address: &str) -> bool {
    address.starts_with("//")
        || address
            .split(['/', '?', '#'])
            .next()
            .is_some_and(|first| first.contains(':'))
}

/// `address`, found in the file at `from`, as a path inside the site and a
/// fragment. `None` when it points outside the site's root.
fn resolve(from: &str, address: &str) -> Option<(String, Option<String>)> {
    let (rest, fragment) = match address.split_once('#') {
        Some((rest, fragment)) => (rest, Some(percent_decode(fragment))),
        None => (address, None),
    };
    let path = percent_decode(rest.split('?').next().unwrap_or(""));
    if path.is_empty() {
        return Some((from.to_string(), fragment));
    }
    let joined = match path.strip_prefix('/') {
        Some(rooted) => PathBuf::from(rooted),
        None => Path::new(from)
            .parent()
            .unwrap_or(Path::new(""))
            .join(&path),
    };
    let mut parts: Vec<String> = Vec::new();
    for component in joined.components() {
        match component {
            Component::Normal(part) => parts.push(part.to_string_lossy().into_owned()),
            Component::ParentDir => {
                parts.pop()?;
            }
            _ => {}
        }
    }
    Some((parts.join("/"), fragment))
}

/// What is wrong with the link to `address` on `from`, in a site of the files
/// `present`, served at `base`.
fn link_problem(
    from: &str,
    address: &str,
    base: &str,
    present: &BTreeSet<String>,
    pages: &BTreeMap<String, Page>,
) -> Option<String> {
    let local = match address.strip_prefix(base) {
        Some(rest) if rest.is_empty() || rest.starts_with(['/', '#', '?']) => {
            format!("/{}", rest.trim_start_matches('/'))
        }
        _ if is_external(address) => return None,
        _ => address.to_string(),
    };
    let Some((mut target, fragment)) = resolve(from, &local) else {
        return Some(format!("{from}: {address} leaves the site"));
    };
    if !present.contains(&target) {
        let index = if target.is_empty() {
            "index.html".to_string()
        } else {
            format!("{target}/index.html")
        };
        if !present.contains(&index) {
            return Some(format!("{from}: missing {address}"));
        }
        target = index;
    }
    let fragment = fragment.filter(|f| !f.is_empty())?;
    pages
        .get(&target)
        .is_some_and(|p| !p.ids.contains(&fragment))
        .then(|| format!("{from}: no anchor for {address}"))
}

/// Every problem in the site at `root`, served at `base_url`. Links to other
/// hosts are left alone; links to `base_url` itself are checked like relative
/// ones.
pub fn check(root: &Path, base_url: &str) -> Vec<String> {
    let base = base_url.trim_end_matches('/');
    let mut files = Vec::new();
    files_under(root, &mut files);
    let relative = |path: &Path| {
        path.strip_prefix(root)
            .expect("a file under the root")
            .to_string_lossy()
            .into_owned()
    };
    let present: BTreeSet<String> = files.iter().map(|f| relative(f)).collect();
    let pages: BTreeMap<String, Page> = files
        .iter()
        .filter(|f| f.extension().is_some_and(|e| e == "html"))
        .map(|f| {
            let html = std::fs::read_to_string(f).expect("a readable page");
            (relative(f), read_page(&html))
        })
        .collect();

    let mut problems = Vec::new();
    let mut check_link = |from: &str, address: &str| {
        problems.extend(link_problem(from, address, base, &present, &pages));
    };
    for (name, page) in &pages {
        for (_, address) in &page.links {
            check_link(name, address);
        }
    }
    for file in files
        .iter()
        .filter(|f| f.extension().is_some_and(|e| e == "css"))
    {
        let css = std::fs::read_to_string(file).expect("a readable stylesheet");
        for part in css.split("url(").skip(1) {
            let address = part
                .split(')')
                .next()
                .unwrap_or("")
                .trim_matches(['"', '\'', ' ']);
            check_link(&relative(file), address);
        }
    }

    // Lists, not sets: a repeated URL is the defect being looked for.
    let sitemap = std::fs::read_to_string(root.join("sitemap.xml")).unwrap_or_default();
    let listed: Vec<&str> = sitemap
        .split("<loc>")
        .skip(1)
        .filter_map(|rest| rest.split("</loc>").next())
        .collect();
    if listed.is_empty() {
        problems.push("sitemap.xml: missing or empty".to_string());
    }
    let mut seen = BTreeSet::new();
    for url in &listed {
        if !seen.insert(*url) {
            problems.push(format!("sitemap.xml: {url} is listed more than once"));
        }
    }
    let mut canonical = BTreeMap::new();
    for (name, page) in &pages {
        match page.canonical.as_slice() {
            [url] => {
                if let Some(other) = canonical.insert(url.as_str(), name) {
                    problems.push(format!("{name}: same canonical {url} as {other}"));
                }
                if !seen.contains(url.as_str()) {
                    problems.push(format!("{name}: canonical {url} is not in the sitemap"));
                }
            }
            found => problems.push(format!("{name}: {} canonical URLs", found.len())),
        }
    }
    for url in &seen {
        if !canonical.contains_key(url) {
            problems.push(format!("sitemap.xml: {url} is no page's canonical"));
        }
    }
    problems
}

/// Which of `required` (paths from the site's root) the sitemap doesn't list.
pub fn missing_pages(root: &Path, base_url: &str, required: &BTreeSet<String>) -> Vec<String> {
    let base = base_url.trim_end_matches('/');
    let sitemap = std::fs::read_to_string(root.join("sitemap.xml")).expect("a sitemap");
    required
        .iter()
        .filter(|page| !sitemap.contains(&format!("<loc>{base}{page}</loc>")))
        .cloned()
        .collect()
}
