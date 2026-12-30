//! Small helpers shared by the screens.

use std::{path::Path, time::SystemTime};

pub fn ago(time: SystemTime) -> String {
    let minutes = time.elapsed().unwrap_or_default().as_secs() / 60;
    let days = minutes / 1440;
    let (count, unit) = match (minutes, days) {
        (0, _) => return "just now".to_string(),
        (1..60, _) => (minutes, "minute"),
        (60..1440, _) => (minutes / 60, "hour"),
        (_, ..14) => (days, "day"),
        (_, 14..60) => (days / 7, "week"),
        (_, 60..730) => (days / 30, "month"),
        _ => (days / 365, "year"),
    };
    format!("{} ago", counted(count, unit))
}

/// Such as "1 day" or "2 days".
pub fn counted(count: u64, unit: &str) -> String {
    let plural = if count == 1 { "" } else { "s" };
    format!("{count} {unit}{plural}")
}

/// Opens a file or folder in the app that the user has for it.
pub fn open_file(path: &Path) -> std::io::Result<()> {
    let program = match std::env::consts::OS {
        "macos" => "open",
        "windows" => "explorer",
        _ => "xdg-open",
    };
    let mut child = std::process::Command::new(program).arg(path).spawn()?;
    // Finished processes linger on Unix until something waits for them.
    std::thread::spawn(move || child.wait());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn rounds_down_how_long_ago_it_was() {
        let ago = |seconds| ago(SystemTime::now() - Duration::from_secs(seconds));
        const DAY: u64 = 24 * 3600;
        assert_eq!(ago(59), "just now");
        assert_eq!(ago(60), "1 minute ago");
        assert_eq!(ago(3 * 3600 - 1), "2 hours ago");
        assert_eq!(ago(2 * DAY + 3600), "2 days ago");
        assert_eq!(ago(20 * DAY), "2 weeks ago");
        assert_eq!(ago(100 * DAY), "3 months ago");
        assert_eq!(ago(800 * DAY), "2 years ago");
    }
}
