//! The `meshfox` binary. All of the CLI lives in `meshfox-app`; this crate
//! only supplies the built web UI (`meshfox-webui`), so that rebuilding after
//! a frontend-only change doesn't recompile the rest — see `Cargo.toml`.

// Same macOS ld64 `__eh_frame` warning silenced in `meshfox-app` (it fires on
// the final link, which is this crate's).
#![allow(linker_messages)]

/// The UI baked into this binary.
struct Embedded;

impl meshfox_app::AssetSource for Embedded {
    fn get(&self, path: &str) -> Option<std::borrow::Cow<'static, [u8]>> {
        meshfox_webui::get(path)
    }

    fn list(&self) -> Vec<String> {
        meshfox_webui::list()
    }
}

fn main() {
    meshfox_app::run_with_assets(Box::new(Embedded));
}
