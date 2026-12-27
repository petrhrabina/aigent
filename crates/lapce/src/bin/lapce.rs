#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use lapce::app;

pub fn main() {
    app::launch();
}
