// Without this, Windows opens a console beside the app.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    pinax_app::run();
}
