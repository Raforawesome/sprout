//! Sprout's user interface. The mod management itself is in `sprout-core`.

pub mod components;
mod downloads;
pub mod links;
mod state;
mod util;
pub mod views;

pub use state::AppState;

use dioxus::desktop::{Config, LogicalSize, WindowBuilder, tao::window::Theme};

pub fn launch_config() -> Config {
    let window = WindowBuilder::new()
        .with_theme(Some(Theme::Dark))
        .with_title("Sprout")
        .with_inner_size(LogicalSize::new(1000, 685));

    #[cfg(target_os = "macos")]
    let window = {
        use dioxus::desktop::tao::platform::macos::WindowBuilderExtMacOS;
        window
            .with_fullsize_content_view(true)
            .with_title_hidden(true)
            .with_titlebar_transparent(true)
    };
    #[cfg(not(target_os = "macos"))]
    let window = window.with_decorations(false).with_resizable(false);

    Config::new()
        .with_background_color((34, 47, 62, 1))
        .with_disable_context_menu(true)
        .with_window(window)
}
