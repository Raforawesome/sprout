//! Downloads started by the "Mod Manager Download" button on Nexus Mods.

use crate::{DataDir, Error, Result, Update, error::IoContext, version::precedence};
use reqwest::{Client, Response, StatusCode, Url, header::HeaderMap};
use serde::{Deserialize, de::DeserializeOwned};
use std::{
    fmt,
    fs::{self, File},
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
    time::Duration,
};
use tempfile::TempDir;

/// Where users create the key that [`ApiKey`] holds.
pub const API_KEYS_PAGE: &str = "https://www.nexusmods.com/settings/api-keys";

const SITE: &str = "https://www.nexusmods.com";
const API: &str = "https://api.nexusmods.com";
const GAME: &str = "stardewvalley";

/// The page that lists a mod's files, if the update is on Nexus Mods.
pub fn files_page(update: &Update) -> Option<String> {
    let id = mod_id(update)?;
    Some(format!("{SITE}/{GAME}/mods/{id}?tab=files"))
}

/// The number of the mod on Nexus Mods, if the update is from there.
pub fn mod_id(update: &Update) -> Option<u64> {
    let url = Url::parse(&update.url).ok()?;
    let host = url.host_str()?;
    if !matches!(host, "www.nexusmods.com" | "nexusmods.com") {
        return None;
    }
    let path: Vec<_> = url.path().trim_matches('/').split('/').collect();
    match path[..] {
        [GAME, "mods", id] => id.parse().ok(),
        _ => None,
    }
}

/// A file listed on a mod's page.
#[derive(Debug, Deserialize)]
struct ListedFile {
    file_id: u64,
    file_name: String,
    version: Option<String>,
    category_name: Option<String>,
}

/// The file that an update is about, or `None` if that isn't certain. Only
/// main files are complete: "update" files are patches for an older version.
fn pick_file<'a>(files: &'a [ListedFile], version: &str) -> Option<&'a ListedFile> {
    let has_version = |file: &&ListedFile| {
        let offered = file.version.as_deref().unwrap_or_default();
        offered.trim() == version.trim()
            || precedence(version).is_some_and(|v| v.1 && precedence(offered) == Some(v))
    };
    let mut matching = files.iter().filter(has_version).filter(|file| {
        let category = file.category_name.as_deref().unwrap_or_default();
        category.eq_ignore_ascii_case("main")
    });
    let file = matching.next()?;
    let is_only_one = matching.next().is_none();
    (is_only_one && is_zip(&file.file_name)).then_some(file)
}

fn is_zip(name: &str) -> bool {
    Path::new(name)
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("zip"))
}

/// What the website sends when the button is pressed, such as
/// `nxm://stardewvalley/mods/1915/files/123?key=abc&expires=456`.
#[derive(Clone, PartialEq, Eq)]
pub struct DownloadLink {
    mod_id: u64,
    file_id: u64,
    /// The key and expiry time that let free accounts download this file.
    permission: Option<(String, u64)>,
}

impl DownloadLink {
    pub fn parse(link: &str) -> Result<Self> {
        let url = Url::parse(link).map_err(|_| Error::NexusLink)?;
        if url.scheme() != "nxm" {
            return Err(Error::NexusLink);
        }
        if !url.host_str().unwrap_or("").eq_ignore_ascii_case(GAME) {
            return Err(Error::NexusOtherGame);
        }

        let path: Vec<_> = url.path().trim_matches('/').split('/').collect();
        let ["mods", mod_id, "files", file_id] = path[..] else {
            return Err(Error::NexusLink);
        };
        let number = |text: &str| text.parse::<u64>().map_err(|_| Error::NexusLink);
        let query = |name| {
            let mut pairs = url.query_pairs();
            Some(pairs.find(|(key, _)| key == name)?.1.into_owned())
        };
        let permission = match (query("key"), query("expires")) {
            (Some(key), Some(expires)) => Some((key, number(&expires)?)),
            _ => None,
        };
        Ok(Self {
            mod_id: number(mod_id)?,
            file_id: number(file_id)?,
            permission,
        })
    }
}

impl DownloadLink {
    pub fn mod_id(&self) -> u64 {
        self.mod_id
    }

    /// Pressing the button again gives a link with another key.
    pub fn is_same_file(&self, other: &Self) -> bool {
        (self.mod_id, self.file_id) == (other.mod_id, other.file_id)
    }
}

/// Leaves out the key.
impl fmt::Debug for DownloadLink {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "DownloadLink({}/{})", self.mod_id, self.file_id)
    }
}

/// A user's own Nexus Mods key. Treat it like a password.
#[derive(Clone, PartialEq, Eq)]
pub struct ApiKey(String);

impl ApiKey {
    pub fn new(key: &str) -> Self {
        Self(key.trim().to_string())
    }

    pub fn load(data: &DataDir) -> Result<Option<Self>> {
        let path = data.nexus_key_file();
        match fs::read_to_string(&path) {
            Ok(key) => Ok(Some(Self::new(&key))),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e).context("read", path),
        }
    }

    /// Kept apart from the settings, in a file only this user can read.
    pub fn save(&self, data: &DataDir) -> Result<()> {
        let path = data.nexus_key_file();
        let folder = path.parent().unwrap_or(Path::new("."));
        // Temporary files are private, and stay so when they're renamed.
        let mut file = tempfile::NamedTempFile::new_in(folder).context("write to", folder)?;
        file.write_all(self.0.as_bytes())
            .context("write to", &path)?;
        file.persist(&path)
            .map_err(|e| e.error)
            .context("write to", path)?;
        Ok(())
    }

    pub fn forget(data: &DataDir) -> Result<()> {
        let path = data.nexus_key_file();
        match fs::remove_file(&path) {
            Err(e) if e.kind() != ErrorKind::NotFound => Err(e).context("delete", path),
            _ => Ok(()),
        }
    }
}

impl fmt::Debug for ApiKey {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("ApiKey(..)")
    }
}

/// A finished download, deleted when this is dropped.
#[derive(Debug)]
pub struct Download {
    _folder: TempDir,
    path: PathBuf,
}

impl Download {
    pub fn path(&self) -> &Path {
        &self.path
    }
}

/// The Nexus Mods API, used on behalf of one user.
pub struct Nexus {
    api: String,
    key: ApiKey,
    client: Client,
}

impl Nexus {
    pub fn new(key: ApiKey) -> Result<Self> {
        // For trying downloads against a fake server.
        #[cfg(debug_assertions)]
        if let Ok(api) = std::env::var("SPROUT_NEXUS_API") {
            return Self::with_api(api, key);
        }
        Self::with_api(API.to_string(), key)
    }

    fn with_api(api: String, key: ApiKey) -> Result<Self> {
        let mut headers = HeaderMap::new();
        // Nexus asks every application to identify itself with these.
        headers.insert("Application-Name", "Sprout".parse().unwrap());
        headers.insert(
            "Application-Version",
            env!("CARGO_PKG_VERSION").parse().unwrap(),
        );
        let client = Client::builder()
            .user_agent(concat!("Sprout/", env!("CARGO_PKG_VERSION")))
            .default_headers(headers)
            .connect_timeout(Duration::from_secs(15))
            .read_timeout(Duration::from_secs(60))
            .build()
            .map_err(network)?;
        Ok(Self { api, key, client })
    }

    /// The name of the account the key belongs to.
    pub async fn user_name(&self) -> Result<String> {
        #[derive(Deserialize)]
        struct User {
            name: String,
        }
        let user: User = self.get("/v1/users/validate.json", &[]).await?;
        Ok(user.name)
    }

    /// The page with the download button for exactly this update, or the list
    /// of files if it isn't clear which one it is.
    pub async fn download_page(&self, update: &Update) -> Result<String> {
        #[derive(Deserialize)]
        struct Files {
            files: Vec<ListedFile>,
        }
        let id = mod_id(update).ok_or(Error::NexusLink)?;
        let path = format!("/v1/games/{GAME}/mods/{id}/files.json");
        let Files { files } = self.get(&path, &[]).await?;
        let page = format!("{SITE}/{GAME}/mods/{id}?tab=files");
        Ok(match pick_file(&files, &update.version) {
            // The last part makes the site show the button for mod managers.
            Some(file) => format!("{page}&file_id={}&nmm=1", file.file_id),
            None => page,
        })
    }

    /// Downloads a file that [`crate::ModLibrary::import_zip`] can install.
    pub async fn download(&self, link: &DownloadLink) -> Result<Download> {
        #[derive(Deserialize)]
        struct FileInfo {
            file_name: String,
        }
        #[derive(Deserialize)]
        struct Mirror {
            #[serde(rename = "URI")]
            uri: String,
        }

        let file = format!(
            "/v1/games/{GAME}/mods/{}/files/{}",
            link.mod_id, link.file_id
        );
        let info: FileInfo = self.get(&format!("{file}.json"), &[]).await?;
        // Only the last part, so that the name can't point to another folder.
        let name = Path::new(&info.file_name)
            .file_name()
            .ok_or(Error::NexusAnswer)?;
        let name = name.display().to_string();
        if !is_zip(&name) {
            return Err(Error::NotAZip(name));
        }

        let query = match &link.permission {
            Some((key, expires)) => vec![("key", key.clone()), ("expires", expires.to_string())],
            None => vec![],
        };
        let mirrors: Vec<Mirror> = self
            .get(&format!("{file}/download_link.json"), &query)
            .await?;
        // The one the user prefers comes first.
        let mirror = mirrors.first().ok_or(Error::NexusAnswer)?;

        // This is another server, so it doesn't get the user's key.
        let response = self.client.get(&mirror.uri).send().await.map_err(network)?;
        let response = response.error_for_status().map_err(network)?;
        let folder = tempfile::tempdir().context("write to", std::env::temp_dir())?;
        let path = folder.path().join(name);
        write_body(response, &path).await?;
        Ok(Download {
            _folder: folder,
            path,
        })
    }

    async fn get<T: DeserializeOwned>(&self, path: &str, query: &[(&str, String)]) -> Result<T> {
        let response = self
            .client
            .get(format!("{}{path}", self.api))
            .header("apikey", &self.key.0)
            .query(query)
            .send()
            .await
            .map_err(|e| {
                // Such as a key with characters that can't be sent.
                if e.is_builder() {
                    Error::NexusKey
                } else {
                    network(e)
                }
            })?;
        match response.status() {
            StatusCode::UNAUTHORIZED => return Err(Error::NexusKey),
            StatusCode::BAD_REQUEST | StatusCode::FORBIDDEN | StatusCode::GONE => {
                return Err(Error::NexusRefused);
            }
            StatusCode::NOT_FOUND => return Err(Error::NexusNotFound),
            StatusCode::TOO_MANY_REQUESTS => return Err(Error::NexusLimit),
            _ => {}
        }
        let response = response.error_for_status().map_err(network)?;
        let body = response.bytes().await.map_err(network)?;
        serde_json::from_slice(&body).map_err(|_| Error::NexusAnswer)
    }
}

async fn write_body(mut response: Response, path: &Path) -> Result<()> {
    let mut file = File::create(path).context("create", path)?;
    while let Some(chunk) = response.chunk().await.map_err(network)? {
        file.write_all(&chunk).context("write to", path)?;
    }
    Ok(())
}

/// Addresses can contain a download key, so errors don't show them.
fn network(error: reqwest::Error) -> Error {
    Error::Nexus(error.without_url())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_server;
    use std::sync::{Arc, Mutex};

    const LINK: &str = "nxm://stardewvalley/mods/1915/files/42?key=a%2Bb&expires=99&user_id=7";

    fn serve(
        answer: impl Fn(&str, &str) -> (u16, String) + Send + 'static,
    ) -> (Nexus, Arc<Mutex<Vec<String>>>) {
        let (address, requests) = test_server::serve(answer);
        let nexus = Nexus::with_api(address, ApiKey::new(" secret\n")).unwrap();
        (nexus, requests)
    }

    fn file_server(file_name: &'static str) -> (Nexus, Arc<Mutex<Vec<String>>>) {
        serve(move |address, path| match path {
            "/v1/games/stardewvalley/mods/1915/files/42.json" => {
                (200, format!(r#"{{"file_name": "{file_name}"}}"#))
            }
            "/v1/games/stardewvalley/mods/1915/files/42/download_link.json?key=a%2Bb&expires=99" => {
                (200, format!(r#"[{{"URI": "{address}/cdn"}}]"#))
            }
            "/cdn" => (200, "contents".to_string()),
            _ => (404, String::new()),
        })
    }

    #[test]
    fn parses_links() {
        let link = DownloadLink::parse(LINK).unwrap();
        assert_eq!((link.mod_id, link.file_id), (1915, 42));
        assert_eq!(link.permission, Some(("a+b".to_string(), 99)));
        assert!(!format!("{link:?}").contains("a+b"));

        let premium = DownloadLink::parse("nxm://StardewValley/mods/1/files/2").unwrap();
        assert_eq!(premium.permission, None);

        let error = |link| DownloadLink::parse(link).unwrap_err();
        assert!(matches!(
            error("nxm://skyrim/mods/1/files/2"),
            Error::NexusOtherGame
        ));
        for link in [
            "https://stardewvalley/mods/1/files/2",
            "nxm://stardewvalley/collections/abc/revisions/2",
            "nxm://stardewvalley/mods/../files/2",
            "nxm://stardewvalley/mods/1/files/2?key=a&expires=soon",
            "nxm",
        ] {
            assert!(matches!(error(link), Error::NexusLink), "{link}");
        }
    }

    #[tokio::test]
    async fn downloads_without_leaking_the_key() {
        let (nexus, requests) = file_server("../../Automate 2.0.zip");
        let link = DownloadLink::parse(LINK).unwrap();

        let download = nexus.download(&link).await.unwrap();
        let path = download.path().to_path_buf();
        assert_eq!(path.file_name().unwrap(), "Automate 2.0.zip");
        assert_eq!(fs::read_to_string(&path).unwrap(), "contents");
        drop(download);
        assert!(!path.exists());

        let requests = requests.lock().unwrap();
        assert_eq!(requests.len(), 3);
        assert!(requests[0].contains("apikey: secret"));
        assert!(requests[0].contains("application-name: sprout"));
        assert!(requests[1].contains("apikey: secret"));
        assert!(!requests[2].contains("secret"));
    }

    #[tokio::test]
    async fn refuses_other_archives_before_downloading() {
        let (nexus, requests) = file_server("Mod.7z");
        let link = DownloadLink::parse(LINK).unwrap();
        let error = nexus.download(&link).await.unwrap_err();
        assert!(matches!(error, Error::NotAZip(name) if name == "Mod.7z"));
        assert_eq!(requests.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn explains_failures() {
        for (status, expected) in [
            (401, "Settings"),
            (403, "expired"),
            (410, "expired"),
            (404, "no longer"),
            (429, "limit"),
            (500, "500"),
            (200, "understand"),
        ] {
            let (nexus, _) = serve(move |_, _| (status, "<html>".to_string()));
            let message = nexus.user_name().await.unwrap_err().to_string();
            assert!(message.contains(expected), "{status}: {message}");
            assert!(!message.contains("127.0.0.1"), "{message}");
        }
        let (nexus, _) = serve(|_, _| (200, r#"{"name": "Robin"}"#.to_string()));
        assert_eq!(nexus.user_name().await.unwrap(), "Robin");
    }

    #[test]
    fn keeps_the_key_private() {
        let tmp = tempfile::tempdir().unwrap();
        let data = DataDir::open(tmp.path()).unwrap();
        assert_eq!(ApiKey::load(&data).unwrap(), None);

        let key = ApiKey::new("secret");
        key.save(&data).unwrap();
        assert_eq!(ApiKey::load(&data).unwrap(), Some(key.clone()));
        assert!(!format!("{key:?}").contains("secret"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(data.nexus_key_file())
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }

        ApiKey::forget(&data).unwrap();
        ApiKey::forget(&data).unwrap();
        assert_eq!(ApiKey::load(&data).unwrap(), None);
    }

    fn update(url: &str, version: &str) -> Update {
        Update {
            version: version.into(),
            url: url.into(),
        }
    }

    #[test]
    fn finds_the_files_of_nexus_mods_only() {
        let page = |url| files_page(&update(url, "1.0"));
        assert_eq!(
            page("https://www.nexusmods.com/stardewvalley/mods/541").as_deref(),
            Some("https://www.nexusmods.com/stardewvalley/mods/541?tab=files")
        );
        for other in [
            "https://github.com/a/b/releases",
            "https://www.nexusmods.com/skyrim/mods/541",
            "https://nexusmods.com.example.com/stardewvalley/mods/541",
            "https://www.nexusmods.com/stardewvalley/mods/x",
        ] {
            assert_eq!(page(other), None, "{other}");
        }
    }

    #[tokio::test]
    async fn links_to_a_file_only_if_it_is_certain() {
        let file = |id: u64, name: &str, version: &str, category: &str| {
            format!(
                r#"{{"file_id": {id}, "file_name": "{name}", "version": "{version}", "category_name": {category}}}"#
            )
        };
        let old = file(1, "a.zip", "1.0", r#""OLD_VERSION""#);
        let main = file(2, "a.zip", "2.0", r#""MAIN""#);
        let patch = file(3, "b.zip", "2.0", r#""UPDATE""#);
        let archived = file(4, "c.zip", "2.0", "null");
        let variant = file(5, "d.zip", "2.0.0", r#""MAIN""#);
        let rar = file(6, "a.rar", "2.0", r#""MAIN""#);
        let list = "https://www.nexusmods.com/stardewvalley/mods/9?tab=files";
        let exact = format!("{list}&file_id=2&nmm=1");
        for (files, expected) in [
            (vec![&old, &main, &patch, &archived], exact.as_str()),
            (vec![&main, &variant], list),
            (vec![&old, &patch], list),
            (vec![&rar], list),
            (vec![], list),
        ] {
            let files: Vec<_> = files.into_iter().map(String::as_str).collect();
            let body = format!(r#"{{"files": [{}], "file_updates": []}}"#, files.join(","));
            let (nexus, _) = serve(move |_, path| match path {
                "/v1/games/stardewvalley/mods/9/files.json" => (200, body.clone()),
                _ => (404, String::new()),
            });
            let update = update("https://www.nexusmods.com/stardewvalley/mods/9", "2.0.0");
            assert_eq!(nexus.download_page(&update).await.unwrap(), expected);
        }
    }
}
