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
pub mod theme;
pub mod tree;
pub mod typing;
pub mod update;
pub mod view;

use app::{App, Page};

/// The app, ready to run in a window or headless.
pub fn program(init: fn() -> App) -> rune::App<App> {
    let spec = rune::AppSpec::<App> {
        min_size: Some((380.0, 420.0)),
        fonts: view::FONTS,
        families: ("Geist", "Geist Mono"),
        poll: Some(app::poll),
        setup: Some(|s, waker| s.pictures = rune::ImageCache::new(waker)),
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
            });
            let handle = handle.clone();
            update::start(move |news| handle.update(|s, _| s.updated(news)));
        })
}
