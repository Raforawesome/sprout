#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
//! <h1>Sprout</h1>
//! <h5>A Stardew Valley Mod Manager</h5>
//! <hr>
//! Sprout is a simple SMAPI mod manager for Stardew Valley.
//! It scans the filesystem directly and has no database or cache.

use dioxus::{logger::tracing::Level, prelude::*};
use sprout::{
    components::Shell,
    views::{ImportScreen, IndexScreen, ModScreen},
};

#[derive(Routable, PartialEq, Clone)]
#[allow(clippy::enum_variant_names)]
enum Routes {
    #[route("/")]
    IndexScreen {},
    #[route("/import")]
    ImportScreen {},
    #[route("/mods")]
    ModScreen {},
}

#[component]
fn App() -> Element {
    rsx! {
        Shell { Router::<Routes> {} }
    }
}

fn main() {
    dioxus::logger::init(Level::INFO).expect("Failed to initialize logger");
    if !sprout::links::should_open(std::env::args().skip(1)) {
        return;
    }
    LaunchBuilder::desktop()
        .with_cfg(
            sprout::launch_config()
                .with_custom_event_handler(|event, _| sprout::links::collect(event)),
        )
        .launch(App);
}
