//! Whorl: a journal that shows which thought led to which.
#![forbid(unsafe_code)]

pub mod app;
pub mod export;
pub mod format;
pub mod history;
pub mod icons;
pub mod journal;
pub mod layout;
pub mod map;
pub mod map_view;
pub mod picture;
pub mod pdf;
pub mod search;
pub mod task;
pub mod seal;
pub mod stats;
pub mod sync;
pub mod theme;
pub mod tree;
pub mod typing;
pub mod update;
pub mod vfs;
pub mod view;
pub mod web;

use app::{App, Page};

/// The browser's way in: the same app, over the same-origin server.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen::prelude::wasm_bindgen(start))]
pub fn start() {
    #[cfg(target_arch = "wasm32")]
    web::run();
}

/// The app, ready to run in a window or headless.
pub fn program(init: fn() -> App) -> rune::App<App> {
    let spec = rune::AppSpec::<App> {
        min_size: Some((380.0, 420.0)),
        fonts: view::FONTS,
        families: ("Geist", "Geist Mono"),
        setup: Some(app::setup),
        poll: Some(app::poll),
        ..rune::AppSpec::new("Whorl", (1360.0, 860.0), init, view::view)
    };
    rune::set_app_icon(include_bytes!("../assets/icon-256.png").to_vec()).ok();
    #[cfg(windows)]
    rune::set_app_icon_resource(1);
    let app = rune::App::new(spec);
    // The window's own buttons sit level with the ones in the bar.
    let app = if cfg!(target_os = "macos") { app.titlebar(rune::Titlebar::new(view::BAR_H)) } else { app };
    // Text as heavy as it is on a Mac. Anywhere else it would be drawn thinner, which is hard to
    // read in white on black.
    let app = app.font_smoothing(rune::FontSmoothing::On);
    let handle = app.handle();
    app.color_scheme(rune::ColorScheme::System)
        .on_key_capture(app::shortcut)
        .on_focus(app::window_focus)
        .on_close_request(app::close_request)
        .on_open_files(|s, files, tx| {
            if let Some(path) = files.first() {
                s.go(Page::File(path.clone()), tx);
            }
        })
        .on_ready(move |_| {
            handle.update(|s, tx| {
                s.start_noise(tx);
                s.arrive(tx);
                s.sync_soon(tx);
            });
            let tell_updates = handle.clone();
            update::start(move |news| tell_updates.update(move |s, _| s.updated(news)));
            let tell_sync = handle.clone();
            crate::sync::start(move |done| tell_sync.update(move |s, tx| s.sync_done(tx, done)));
            let tell_server = handle.clone();
            crate::sync::start_server(move |done| tell_server.update(move |s, _| s.server_done(done)));
        })
}
