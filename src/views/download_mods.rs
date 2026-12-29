use crate::components::{Shell, TitleHeader};
use dioxus::{desktop::window, prelude::*};
use sprout_core::catalog::{self, Listing, Problem};
use std::rc::Rc;

/// Showing thousands of cards at once is slow.
const PAGE_SIZE: usize = 60;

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
        match &*listings.read() {
            None => rsx! {
                div { class: "px-5 pt-2", BackButton {} }
                span { class: "loading loading-spinner loading-lg m-auto" }
            },
            Some(Err(message)) => rsx! {
                div { class: "px-5 pt-2", BackButton {} }
                div {
                    class: "m-auto flex flex-col items-center gap-4",
                    p { class: "text-center text-error", "{message}" }
                    button {
                        class: "btn btn-primary",
                        onclick: move |_| listings.restart(),
                        "Try Again"
                    }
                }
            },
            Some(Ok(listings)) => rsx! {
                Listings { listings: listings.clone() }
            },
        }
    }
}

/// This window covers the one it came from, so it looks like another screen of
/// the same window.
#[component]
fn BackButton() -> Element {
    rsx! {
        button {
            class: "btn btn-quiet",
            onclick: |_| window().close(),
            span { class: "material-symbols-outlined button-icon", "aria-hidden": true, "arrow_back" }
            "Back to My Mods"
        }
    }
}

#[component]
fn Listings(listings: ReadSignal<Rc<[Listing]>>) -> Element {
    let mut search = use_signal(String::new);
    let mut limit = use_signal(|| PAGE_SIZE);

    let matches = use_memo(move || {
        let search = search.read().trim().to_lowercase();
        let listings = listings.read();
        let matches = listings.iter().enumerate().filter(|(_, listing)| {
            listing.name.to_lowercase().contains(&search)
                || listing.author.to_lowercase().contains(&search)
        });
        matches.map(|(i, _)| i).collect::<Vec<_>>()
    });
    let total = matches.read().len();

    rsx! {
        div {
            class: "flex-1 min-h-0 flex flex-col gap-3 px-5 pt-2 pb-5",
            div {
                class: "flex flex-row items-center gap-4",
                BackButton {}
                input {
                    r#type: "search",
                    class: "input flex-1",
                    placeholder: "Search by mod or author",
                    // Setting `value` here would drop letters while typing fast.
                    oninput: move |evt| {
                        search.set(evt.value());
                        limit.set(PAGE_SIZE);
                    },
                }
                p { class: "text-sm text-base-content opacity-60", "{total} mods" }
            }
            div {
                // A new search starts at the top again.
                key: "{search}",
                class: "flex-1 min-h-0 frame overflow-y-auto rounded-box border border-base-content/20 bg-base-300 p-3",
                div {
                    class: "grid grid-cols-[repeat(auto-fill,minmax(17rem,1fr))] gap-3",
                    for i in matches.read().iter().copied().take(limit()) {
                        Card { key: "{i}", listing: listings.read()[i].clone() }
                    }
                }
                if total == 0 {
                    p { class: "p-8 text-center text-base-content opacity-60", "No mods found" }
                }
                if total > limit() {
                    button {
                        class: "btn btn-ghost btn-block mt-3",
                        onclick: move |_| limit += PAGE_SIZE,
                        "Show More"
                    }
                }
            }
        }
    }
}

/// Links open in the default browser.
#[component]
fn Card(listing: Listing) -> Element {
    let page = listing.page();
    let problem = listing.problem().map(|problem| match problem {
        Problem::Broken => ("Broken", "badge-error"),
        Problem::UnofficialUpdate => ("Unofficial fix", "badge-warning"),
        Problem::Replaced => ("Replaced", "badge-warning"),
        Problem::Abandoned => ("Abandoned", "badge-error"),
        Problem::Obsolete => ("Not needed", "badge-warning"),
    });
    // Names and notes can be too long for the card.
    let title = match listing.note() {
        Some(note) => format!("{}\n{note}", listing.name),
        None => listing.name.clone(),
    };

    let body = rsx! {
        div {
            class: "card-body justify-between min-w-0",
            div {
                h2 {
                    class: "font-semibold text-base leading-snug line-clamp-2",
                    "{listing.main_name()}"
                }
                p { class: "text-xs text-base-content/60 truncate", "{listing.author}" }
            }
            div {
                class: "flex flex-row items-center justify-between gap-2 text-xs",
                if let Some(page) = &page {
                    span { class: "text-base-content/80 group-hover:underline", "{page.site} ↗" }
                } else {
                    span { class: "text-base-content/60", "No page" }
                }
                if let Some((label, color)) = problem {
                    span { class: "badge badge-sm font-semibold {color}", "{label}" }
                }
            }
        }
    };
    let class = "group card card-sm card-border bg-base-100 text-base-content h-32 min-w-0";

    match page {
        Some(page) => rsx! {
            a {
                class: "{class} transition-colors hover:border-primary focus-visible:border-primary",
                href: page.url,
                title,
                {body}
            }
        },
        None => rsx! {
            div { class, title, {body} }
        },
    }
}

async fn fetch_listings() -> Result<Rc<[Listing]>, String> {
    let text = catalog::download().await.map_err(|e| e.to_string())?;
    // Parsing is slow enough to freeze the window.
    tokio::task::spawn_blocking(move || catalog::parse(&text))
        .await
        .map_err(|e| e.to_string())?
        .map(Rc::from)
        .map_err(|e| e.to_string())
}
