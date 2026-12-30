//! `nxm://` links that the system hands to Sprout.
//!
//! Only macOS delivers them to the app that's already running.

use dioxus::desktop::tao::event::Event;
use std::{collections::VecDeque, sync::Mutex};
use tokio::sync::Notify;

/// A link can arrive before there's a screen to handle it, so they wait here.
static WAITING: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());
static ARRIVED: Notify = Notify::const_new();

/// Collects links from the events of the whole app.
pub fn collect<T>(event: &Event<T>) {
    if let Event::Opened { urls } = event {
        let mut waiting = WAITING.lock().unwrap();
        waiting.extend(urls.iter().map(|url| url.to_string()));
        ARRIVED.notify_one();
    }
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
