use crate::components::{Shell, TitleHeader};
use dioxus::prelude::*;
use sprout_core::catalog::{self, Listing};

/// Opens in its own window, so it's a root component.
#[component]
pub fn DownloadWindow() -> Element {
    rsx! {
        Shell { DownloadScreen {} }
    }
}

#[component]
fn DownloadScreen() -> Element {
    let mut listings = use_resource(fetch_listings);

    rsx! {
        TitleHeader { sub_title: "Download Mods" }
        div {
            class: "flex flex-row flex-wrap overflow-y-auto justify-center gap-4",
            match &*listings.read() {
                None => rsx! {
                    span { class: "loading loading-spinner loading-lg" }
                },
                Some(Err(message)) => rsx! {
                    p { class: "w-full text-center text-error", "{message}" }
                    button {
                        class: "btn btn-primary",
                        onclick: move |_| listings.restart(),
                        "Try Again"
                    }
                },
                Some(Ok(listings)) => rsx! {
                    for listing in listings {
                        div {
                            class: "card w-75 hover:w-77 h-30 hover:h-32 bg-neutral hover:bg-primary text-neutral-content \
                                hover:text-primary-content duration-300 transition-all overflow-y-hidden hover:overflow-y-auto",
                            div {
                                class: "card-body",
                                h2 { class: "card-title text-neutral-content", "{listing.name}" }
                                p { class: "text-neutral-content", "{listing.author}" }
                            }
                        }
                    }
                },
            }
        }
    }
}

async fn fetch_listings() -> Result<Vec<Listing>, String> {
    let text = catalog::download().await.map_err(|e| e.to_string())?;
    // Parsing is slow enough to freeze the window.
    tokio::task::spawn_blocking(move || catalog::parse(&text))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}
