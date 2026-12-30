//! Versions as SMAPI writes them: like semantic versioning, but the third
//! number is optional.

/// Orders versions, with previews before the release they lead up to.
/// Previews of the same release count as equal.
pub(crate) fn precedence(version: &str) -> Option<([u32; 4], bool)> {
    let version = version.trim().split('+').next()?;
    let (numbers, is_release) = match version.split_once('-') {
        Some((numbers, _)) => (numbers, false),
        None => (version, true),
    };
    let mut parsed = [0; 4];
    for (i, number) in numbers.split('.').enumerate() {
        *parsed.get_mut(i)? = number.parse().ok()?;
    }
    Some((parsed, is_release))
}

/// Whether `offered` should be suggested to someone who has `installed`.
pub(crate) fn is_update(installed: &str, offered: &str) -> bool {
    if installed.trim() == offered.trim() {
        return false;
    }
    match (precedence(installed), precedence(offered)) {
        // Which of two previews is newer isn't known, so trust the offer.
        (Some(a), Some(b)) if a == b => !a.1,
        (Some(a), Some(b)) => a < b,
        _ => true,
    }
}

/// Whether SMAPI's update service understands this version.
pub(crate) fn is_strictly_valid(version: &str) -> bool {
    let version = version.trim();
    let (version, build) = split_tag(version, '+');
    let (numbers, preview) = split_tag(version, '-');
    let numbers: Vec<&str> = numbers.split('.').collect();
    let is_number = |n: &&str| {
        n.bytes().all(|b| b.is_ascii_digit())
            && (*n == "0" || !n.starts_with('0'))
            && n.parse::<i32>().is_ok()
    };
    let is_tag = |tag: &str| {
        tag.split(['.', '-'])
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric()))
    };
    matches!(numbers.len(), 2 | 3)
        && numbers.iter().all(is_number)
        && numbers.iter().any(|n| *n != "0")
        && preview.is_none_or(is_tag)
        && build.is_none_or(is_tag)
}

fn split_tag(version: &str, separator: char) -> (&str, Option<&str>) {
    match version.split_once(separator) {
        Some((version, tag)) => (version, Some(tag)),
        None => (version, None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggests_only_newer_versions() {
        assert!(is_update("1.9", "1.10.0"));
        assert!(is_update("1.0.0-beta.1", "1.0.0"));
        assert!(is_update("1.0.0-beta.1", "1.0.0-beta.2"));
        assert!(!is_update("1.0", "1.0.0"));
        assert!(!is_update("1.0.0-beta.1", "1.0.0-beta.1"));
        assert!(!is_update("2.0", "1.9.9"));
    }

    /// Each of these was tried on the real service.
    #[test]
    fn knows_what_the_update_service_accepts() {
        for version in [
            "1.0",
            " 1.0",
            "1.0.0-beta.1",
            "1.0.0+x",
            "1.0.0-unofficial.2-pathos",
        ] {
            assert!(is_strictly_valid(version), "{version}");
        }
        for version in [
            "",
            "abc",
            "1",
            "v1.0",
            "1.0.0.5",
            "1.02.0",
            "1.0.0-",
            "1.0-a_b",
            "0.0",
            "1.99999999999",
        ] {
            assert!(!is_strictly_valid(version), "{version}");
        }
    }
}
