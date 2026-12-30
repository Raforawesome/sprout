//! `nxm://` links that the system hands to Sprout.
//!
//! macOS delivers them to the app that's already running. Other systems start
//! Sprout again for each one, which then passes it on.

use dioxus::desktop::tao::event::Event;
use sprout_core::{
    DataDir,
    handoff::{Startup, hand_off},
};
use std::{collections::VecDeque, sync::Mutex};
use tokio::sync::Notify;

/// A link can arrive before there's a screen to handle it, so they wait here.
static WAITING: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());
static ARRIVED: Notify = Notify::const_new();

/// Collects links from the events of the whole app.
pub fn collect<T>(event: &Event<T>) {
    if let Event::Opened { urls } = event {
        urls.iter().for_each(|url| add(url.to_string()));
    }
}

/// Takes care of the links that Sprout was started with. Returns whether it
/// should open, or whether another one has taken them.
pub fn should_open(args: impl IntoIterator<Item = String>) -> bool {
    if cfg!(target_os = "macos") {
        return true;
    }
    let links: Vec<_> = args.into_iter().filter(|arg| is_link(arg)).collect();
    let startup = DataDir::open_default().and_then(|data| hand_off(&data, links.clone(), add));
    match startup {
        Ok(startup) => startup == Startup::Open,
        Err(_) => {
            // This can still install them itself.
            links.into_iter().for_each(add);
            true
        }
    }
}

fn is_link(arg: &str) -> bool {
    let scheme = arg.split_once(':').map(|(scheme, _)| scheme);
    scheme.is_some_and(|scheme| scheme.eq_ignore_ascii_case("nxm"))
}

fn add(link: String) {
    WAITING.lock().unwrap().push_back(link);
    ARRIVED.notify_one();
}

/// Waits for the next link.
pub(crate) async fn next() -> String {
    loop {
        if let Some(link) = WAITING.lock().unwrap().pop_front() {
            return link;
        }
        ARRIVED.notified().await;
    }
}
