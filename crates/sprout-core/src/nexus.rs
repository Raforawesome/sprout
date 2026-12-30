//! Downloads started by the "Mod Manager Download" button on Nexus Mods.

use crate::{DataDir, Error, Result, error::IoContext};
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

const API: &str = "https://api.nexusmods.com";
const GAME: &str = "stardewvalley";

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
        let is_zip = Path::new(name)
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("zip"));
        if !is_zip {
            return Err(Error::NotAZip(name.display().to_string()));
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
    use std::{
        io::{BufRead, BufReader},
        net::TcpListener,
        sync::{Arc, Mutex},
        thread,
    };

    const LINK: &str = "nxm://stardewvalley/mods/1915/files/42?key=a%2Bb&expires=99&user_id=7";

    /// Answers requests with `answer(path)`, and records what was asked.
    fn serve(
        answer: impl Fn(&str, &str) -> (u16, String) + Send + 'static,
    ) -> (Nexus, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let nexus = Nexus::with_api(address.clone(), ApiKey::new(" secret\n")).unwrap();

        let log = requests.clone();
        thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let lines = BufReader::new(&stream).lines().map(|line| line.unwrap());
                let request: Vec<_> = lines.take_while(|line| !line.is_empty()).collect();
                let path = request[0].split(' ').nth(1).unwrap();
                let (status, body) = answer(&address, path);
                log.lock().unwrap().push(request.join("\n").to_lowercase());
                write!(
                    stream,
                    "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            }
        });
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
}
