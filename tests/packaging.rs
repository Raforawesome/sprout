/// The Dioxus CLI copies this file as it is, so it has to be kept up to date.
#[test]
fn info_plist_has_the_current_version() {
    let plist = include_str!("../packaging/Info.plist");
    let version = concat!("<string>", env!("CARGO_PKG_VERSION"), "</string>");
    for key in ["CFBundleShortVersionString", "CFBundleVersion"] {
        let (_, value) = plist.split_once(&format!("<key>{key}</key>")).unwrap();
        assert!(value.trim_start().starts_with(version), "{key}");
    }
}
