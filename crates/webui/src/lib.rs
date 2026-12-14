//! The built web UI (`web/dist`), embedded into the binary at compile time.
//!
//! Its own crate, depended on only by the `meshfox` binary crate, so that
//! changing the frontend recompiles just this and relinks — the server and
//! CLI crates never see the assets, they are handed them at startup (see
//! `meshfox_server::WebAssets`).

use rust_embed::RustEmbed;
use std::borrow::Cow;

#[derive(RustEmbed)]
#[folder = "../../web/dist"]
struct Dist;

/// The bytes of the embedded asset at `path` (relative, no leading slash).
pub fn get(path: &str) -> Option<Cow<'static, [u8]>> {
    Dist::get(path).map(|f| f.data)
}

/// Every embedded asset's path.
pub fn list() -> Vec<String> {
    Dist::iter().map(|p| p.into_owned()).collect()
}
