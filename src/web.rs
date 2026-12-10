//! The browser itself: where the page was served from, the settings the app keeps between
//! visits in `localStorage`, and saving a file by download. On desktop none of this is used:
//! the vault is a folder there, and prefs are a file.

use std::path::Path;

/// The app, as the browser opens it: its prefs (in `localStorage` on the web), and the one
/// in-memory vault that sync fills and empties.
#[cfg(target_arch = "wasm32")]
pub fn init() -> crate::app::App {
    use rune::prefs::Prefs;
    App::launch(Prefs::open("whorl"), None)
}

#[cfg(not(target_arch = "wasm32"))]
pub fn init() -> crate::app::App {
    use rune::prefs::Prefs;
    App::launch(Prefs::memory(), None)
}

use crate::app::App;

/// Runs the app in the browser. If this vault is known (a token in prefs, and its server and
/// name kept from the last visit), its lock file is fetched first: a sealed vault must open
/// locked, not as an empty plain one while its pages are still on the server.
#[cfg(target_arch = "wasm32")]
pub fn run() {
    wasm_bindgen_futures::spawn_local(async move {
        let folder = std::path::PathBuf::from("vault");
        restore_state(&folder);
        let state = crate::sync::SyncState::load(&folder);
        let token: String = rune::prefs::Prefs::open("whorl").get("sync_token").unwrap_or_default();
        if state.configured() && !token.trim().is_empty() {
            let url = crate::sync::url_for(&state, "file/.whorl-lock");
            if let Ok((200, bytes)) = crate::sync::http("GET", &url, &token, None, None).await {
                let _ = crate::vfs::write(folder.join(crate::seal::LOCK_FILE), bytes);
            }
        }
        rune::set_app_id("whorl");
        crate::program(init).run();
    });
}

#[cfg(not(target_arch = "wasm32"))]
pub fn run() {}

/// The origin this page came from. The web app talks to its own server, so this is where sync
/// goes unless someone writes another server in the settings.
#[cfg(target_arch = "wasm32")]
pub fn origin() -> String {
    web_sys::window()
        .and_then(|w| w.location().origin().ok())
        .filter(|o| !o.is_empty() && o != "null")
        .unwrap_or_default()
}

#[cfg(not(target_arch = "wasm32"))]
pub fn origin() -> String {
    String::new()
}

#[cfg(target_arch = "wasm32")]
fn storage() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok().flatten()
}

/// Puts the vault's `.whorl-sync` (server, vault name, rev and base) back where sync left it,
/// so a reload picks up where the last visit stopped. Without it the vault is still whole:
/// sync reads everything from the server again.
#[cfg(target_arch = "wasm32")]
pub fn restore_state(folder: &Path) {
    let Some(text) = storage().and_then(|s| s.get_item("whorl.sync-state").ok().flatten()) else { return };
    let _ = crate::vfs::write(&folder.join(crate::sync::STATE_FILE), text);
}

#[cfg(not(target_arch = "wasm32"))]
pub fn restore_state(_folder: &Path) {}

/// Keeps the vault's `.whorl-sync` in `localStorage` beside the token (which prefs already
/// keeps there), next to where it was saved in the vault.
#[cfg(target_arch = "wasm32")]
pub fn remember_state(folder: &Path) {
    if let Ok(text) = crate::vfs::read_to_string(&folder.join(crate::sync::STATE_FILE))
        && let Some(s) = storage()
    {
        let _ = s.set_item("whorl.sync-state", &text);
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub fn remember_state(_folder: &Path) {}

/// Offers `bytes` to the browser as a file called `name` to save.
#[cfg(target_arch = "wasm32")]
pub fn download(name: &str, bytes: &[u8]) {
    use wasm_bindgen::JsCast;
    let Some(window) = web_sys::window() else { return };
    let Ok(blob) = web_sys::Blob::new_with_u8_array_sequence(&js_sys::Array::of1(&js_sys::Uint8Array::from(bytes).buffer())) else { return };
    let Ok(url) = web_sys::Url::create_object_url_with_blob(&blob) else { return };
    let _ = (|| -> Result<(), wasm_bindgen::JsValue> {
        let document = window.document().ok_or_else(|| wasm_bindgen::JsValue::from_str("no document"))?;
        let anchor = document.create_element("a")?.dyn_into::<web_sys::HtmlAnchorElement>()?;
        anchor.set_href(&url);
        anchor.set_download(name);
        document.body().ok_or_else(|| wasm_bindgen::JsValue::from_str("no body"))?.append_child(&anchor)?;
        anchor.click();
        anchor.remove();
        Ok(())
    })();
    let _ = web_sys::Url::revoke_object_url(&url);
}

#[cfg(not(target_arch = "wasm32"))]
pub fn download(_name: &str, _bytes: &[u8]) {}
