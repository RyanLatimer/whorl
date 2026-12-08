#![forbid(unsafe_code)]
// No console window behind it on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;

use rune::prefs::Prefs;
use whorl::app::App;

fn main() {
    rune::set_app_id("whorl");
    whorl::program(|| {
        let prefs = match std::env::var_os("WHORL_PREFS") {
            Some(path) => Prefs::at(PathBuf::from(path)),
            None => Prefs::open("whorl"),
        };
        let file = rune::extra_args().iter().find(|a| !a.starts_with('-')).map(PathBuf::from);
        App::launch(prefs, file)
    })
    .run();
}
