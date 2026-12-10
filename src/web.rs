//! The browser itself: where the page was served from, the settings the app keeps between
//! visits in `localStorage`, the vault kept in IndexedDB (see below), and saving a file by
//! download. On desktop none of this is used: the vault is a folder there, and prefs are a file.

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

/// Runs the app in the browser. The kept vault is restored first, so edits that
/// never reached the server are still here, and the app opens on it at once —
/// sync then runs in the background. The one wait: a known vault (a token in
/// prefs, and its server and name kept from the last visit) with no lock file
/// here at all fetches the server's first, so a sealed vault doesn't open as
/// an empty plain one while its pages are still on the server.
#[cfg(target_arch = "wasm32")]
pub fn run() {
    wasm_bindgen_futures::spawn_local(async move {
        let folder = std::path::PathBuf::from("vault");
        load_vault().await;
        restore_state(&folder);
        let state = crate::sync::SyncState::load(&folder);
        let token: String = rune::prefs::Prefs::open("whorl").get("sync_token").unwrap_or_default();
        if state.configured() && !token.trim().is_empty() {
            let lock_path = folder.join(crate::seal::LOCK_FILE);
            if crate::vfs::read(&lock_path).is_err() {
                let url = crate::sync::url_for(&state, "file/.whorl-lock");
                if let Ok((200, bytes)) = crate::sync::http("GET", &url, &token, None, None).await {
                    let _ = crate::vfs::write(&lock_path, bytes);
                }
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
    // The vault kept in IndexedDB may already hold a newer `.whorl-sync`.
    if crate::vfs::exists(&folder.join(crate::sync::STATE_FILE)) {
        return;
    }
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

// ---- the vault in IndexedDB ----
//
// The in-memory vault (vfs.rs) is kept in IndexedDB beside it, one record per
// file or folder, so a reload finds edits that never reached the server.
// Writes queue in order and go one at a time; reads happen once, at startup.

#[cfg(not(target_arch = "wasm32"))]
pub fn load_vault() {}

#[cfg(not(target_arch = "wasm32"))]
pub fn persist_file(_path: &str, _bytes: &[u8], _modified: std::time::SystemTime) {}

#[cfg(not(target_arch = "wasm32"))]
pub fn persist_dir(_path: &str) {}

#[cfg(not(target_arch = "wasm32"))]
pub fn persist_delete(_path: &str) {}

#[cfg(target_arch = "wasm32")]
#[derive(Clone)]
struct Record {
    bytes: Vec<u8>,
    dir: bool,
    modified: std::time::SystemTime,
}

#[cfg(target_arch = "wasm32")]
thread_local! {
    static QUEUE: std::cell::RefCell<std::collections::VecDeque<(String, Option<Record>)>> =
        const { std::cell::RefCell::new(std::collections::VecDeque::new()) };
    static PUMPING: std::cell::RefCell<bool> = const { std::cell::RefCell::new(false) };
    static DB: std::cell::RefCell<Option<web_sys::IdbDatabase>> = const { std::cell::RefCell::new(None) };
}

#[cfg(target_arch = "wasm32")]
pub fn persist_file(path: &str, bytes: &[u8], modified: std::time::SystemTime) {
    enqueue(path, Some(Record { bytes: bytes.to_vec(), dir: false, modified }));
}

#[cfg(target_arch = "wasm32")]
pub fn persist_dir(path: &str) {
    enqueue(path, Some(Record { bytes: vec![], dir: true, modified: std::time::SystemTime::UNIX_EPOCH }));
}

#[cfg(target_arch = "wasm32")]
pub fn persist_delete(path: &str) {
    enqueue(path, None);
}

#[cfg(target_arch = "wasm32")]
fn enqueue(path: &str, record: Option<Record>) {
    QUEUE.with(|queue| {
        let mut queue = queue.borrow_mut();
        if let Some(slot) = queue.iter_mut().rev().find(|(p, _)| p == path) {
            slot.1 = record;
        } else {
            queue.push_back((path.to_owned(), record));
        }
    });
    pump();
}

#[cfg(target_arch = "wasm32")]
fn pump() {
    if PUMPING.with(|pumping| *pumping.borrow()) {
        return;
    }
    PUMPING.with(|pumping| *pumping.borrow_mut() = true);
    wasm_bindgen_futures::spawn_local(async {
        loop {
            // One transaction for everything queued: a burst of writes (a
            // save, a sync) is one IndexedDB round trip, not one per file.
            let batch: Vec<(String, Option<Record>)> = QUEUE.with(|queue| {
                let mut queue = queue.borrow_mut();
                let n = queue.len().min(64);
                queue.drain(..n).collect()
            });
            if batch.is_empty() {
                break;
            }
            let Some(db) = database().await else {
                QUEUE.with(|queue| queue.borrow_mut().clear());
                break;
            };
            apply_batch(&db, &batch).await;
        }
        PUMPING.with(|pumping| *pumping.borrow_mut() = false);
    });
}

#[cfg(target_arch = "wasm32")]
async fn database() -> Option<web_sys::IdbDatabase> {
    if let Some(db) = DB.with(|db| db.borrow().clone()) {
        return Some(db);
    }
    let db = open_database().await?;
    DB.with(|cached| *cached.borrow_mut() = Some(db.clone()));
    Some(db)
}

#[cfg(target_arch = "wasm32")]
async fn open_database() -> Option<web_sys::IdbDatabase> {
    use wasm_bindgen::JsCast;
    let factory = web_sys::window()?.indexed_db().ok()??;
    let request = factory.open_with_u32("whorl-vault", 1).ok()?;
    {
        let upgrade = request.clone();
        let callback = wasm_bindgen::closure::Closure::once(move || {
            if let Ok(result) = upgrade.result()
                && let Ok(db) = result.dyn_into::<web_sys::IdbDatabase>()
            {
                let params = web_sys::IdbObjectStoreParameters::new();
                params.set_key_path_opt_str(Some("path"));
                let _ = db.create_object_store_with_optional_parameters("files", &params);
            }
        });
        request.set_onupgradeneeded(Some(callback.as_ref().unchecked_ref::<js_sys::Function>()));
        callback.forget();
    }
    await_request(&request).await?.dyn_into::<web_sys::IdbDatabase>().ok()
}

/// The request's result when it succeeds (an IndexedDB request has no promise
/// of its own, so one is made for it).
#[cfg(target_arch = "wasm32")]
async fn await_request(request: &web_sys::IdbRequest) -> Option<wasm_bindgen::JsValue> {
    use wasm_bindgen::JsCast;
    let promise = js_sys::Promise::new(&mut |resolve, reject| {
        let succeeded = request.clone();
        let on_success = wasm_bindgen::closure::Closure::once(move || {
            let _ = resolve.call1(&wasm_bindgen::JsValue::NULL, &succeeded.result().unwrap_or_default());
        });
        request.set_onsuccess(Some(on_success.as_ref().unchecked_ref::<js_sys::Function>()));
        on_success.forget();
        let on_error = wasm_bindgen::closure::Closure::once(move || {
            let _ = reject.call1(&wasm_bindgen::JsValue::NULL, &wasm_bindgen::JsValue::from_str("an IndexedDB request failed"));
        });
        request.set_onerror(Some(on_error.as_ref().unchecked_ref::<js_sys::Function>()));
        on_error.forget();
    });
    wasm_bindgen_futures::JsFuture::from(promise).await.ok()
}

#[cfg(target_arch = "wasm32")]
async fn apply_batch(db: &web_sys::IdbDatabase, batch: &[(String, Option<Record>)]) {
    let Ok(tx) = db.transaction_with_str_and_mode("files", web_sys::IdbTransactionMode::Readwrite) else { return };
    let Ok(store) = tx.object_store("files") else { return };
    for (path, record) in batch {
        match record {
            None => {
                let _ = store.delete(&wasm_bindgen::JsValue::from_str(path));
            }
            Some(record) => {
                let value = js_sys::Object::new();
                let set = |key: &str, item: wasm_bindgen::JsValue| {
                    let _ = js_sys::Reflect::set(&value, &wasm_bindgen::JsValue::from_str(key), &item);
                };
                let span = record.modified.duration_since(std::time::SystemTime::UNIX_EPOCH).unwrap_or_default();
                set("path", wasm_bindgen::JsValue::from_str(path));
                set("dir", wasm_bindgen::JsValue::from_bool(record.dir));
                set("t", wasm_bindgen::JsValue::from_f64(span.as_secs() as f64));
                set("n", wasm_bindgen::JsValue::from_f64(span.subsec_nanos() as f64));
                set("bytes", wasm_bindgen::JsValue::from(js_sys::Uint8Array::from(record.bytes.as_slice())));
                let _ = store.put(&value.into());
            }
        }
    }
    // Wait for the transaction, not each request, to finish.
    await_transaction(&tx).await;
}

/// Resolves when an IndexedDB transaction completes (or errors).
#[cfg(target_arch = "wasm32")]
async fn await_transaction(tx: &web_sys::IdbTransaction) {
    use wasm_bindgen::JsCast;
    let promise = js_sys::Promise::new(&mut |resolve, reject| {
        let done = wasm_bindgen::closure::Closure::once(move || {
            let _ = resolve.call1(&wasm_bindgen::JsValue::NULL, &wasm_bindgen::JsValue::NULL);
        });
        tx.set_oncomplete(Some(done.as_ref().unchecked_ref::<js_sys::Function>()));
        done.forget();
        let failed = wasm_bindgen::closure::Closure::once(move || {
            let _ = reject.call1(&wasm_bindgen::JsValue::NULL, &wasm_bindgen::JsValue::from_str("an IndexedDB transaction failed"));
        });
        tx.set_onerror(Some(failed.as_ref().unchecked_ref::<js_sys::Function>()));
        failed.forget();
    });
    let _ = wasm_bindgen_futures::JsFuture::from(promise).await;
}

/// Restores the kept vault into memory. Nothing is written yet at startup, so
/// this replaces whatever (nothing) is there.
#[cfg(target_arch = "wasm32")]
pub async fn load_vault() {
    use wasm_bindgen::JsCast;
    let Some(db) = database().await else { return };
    let Ok(tx) = db.transaction_with_str("files") else { return };
    let Ok(store) = tx.object_store("files") else { return };
    let Ok(request) = store.get_all() else { return };
    let Some(value) = await_request(&request).await else { return };
    let Ok(array) = value.dyn_into::<js_sys::Array>() else { return };
    let mut stored = vec![];
    for item in array.iter() {
        let get = |key: &str| js_sys::Reflect::get(&item, &wasm_bindgen::JsValue::from_str(key)).unwrap_or_default();
        let Some(path) = get("path").as_string() else { continue };
        let dir = get("dir").as_bool().unwrap_or(false);
        let secs = get("t").as_f64().unwrap_or(0.0).max(0.0) as u64;
        let nanos = get("n").as_f64().unwrap_or(0.0).max(0.0) as u32;
        let modified = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::new(secs, nanos);
        let bytes = if dir { None } else { Some(js_sys::Uint8Array::new(&get("bytes")).to_vec()) };
        stored.push(crate::vfs::Stored { path, bytes, modified });
    }
    if !stored.is_empty() {
        crate::vfs::restore(&stored);
    }
}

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
