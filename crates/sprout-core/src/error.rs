use std::{io, path::PathBuf};

pub type Result<T> = std::result::Result<T, Error>;

/// Messages are written to be shown to the user as they are.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Couldn't {action} {}: {source}", path.display())]
    Io {
        action: &'static str,
        path: PathBuf,
        source: io::Error,
    },
    #[error("Couldn't find Stardew Valley in {}", .0.display())]
    GameNotFound(PathBuf),
    #[error("SMAPI isn't installed, so mods wouldn't load. Press Install SMAPI first")]
    SmapiMissing,
    #[error("Couldn't download SMAPI: {0}")]
    SmapiDownload(reqwest::Error),
    #[error("Couldn't find a SMAPI installer that Sprout can use. Get it from https://smapi.io")]
    SmapiRelease,
    #[error("The SMAPI download didn't match its checksum, so it wasn't installed. Try again")]
    SmapiChecksum,
    #[error("SMAPI {0} is already the newest version")]
    SmapiUpToDate(String),
    #[error(
        "SMAPI wasn't installed completely: {0}. Try again, or use the \
         installer from https://smapi.io"
    )]
    SmapiInstall(String),
    #[error("Close Stardew Valley first, then try again")]
    GameRunning,
    #[error("The game folder has no \"{0}\". Update or repair the game, then try again")]
    GameIncomplete(&'static str),
    #[error("Couldn't find your user data folder")]
    NoDataDir,
    #[error("{} already exists, so nothing was changed", .0.display())]
    AlreadyExists(PathBuf),
    #[error(
        "There's already another mod in a folder named \"{0}\". Delete it first to install this one"
    )]
    AlreadyInstalled(String),
    #[error(
        "\"{0}\" is installed more than once. Delete the copies you don't need, then try again"
    )]
    SeveralInstalled(String),
    #[error("That zip has several versions of \"{0}\". Install the one you want by hand")]
    SeveralInArchive(String),
    #[error("{} doesn't contain any SMAPI mods", .0.display())]
    NoModsInArchive(PathBuf),
    #[error("Zip error in {}: {source}", path.display())]
    Zip {
        path: PathBuf,
        source: zip::result::ZipError,
    },
    #[error("Couldn't move {} to the trash: {source}", path.display())]
    Trash { path: PathBuf, source: trash::Error },
    #[error("invalid manifest: {0}")]
    Manifest(#[from] json5::Error),
    #[error("Couldn't read the settings in {}: {source}", path.display())]
    Settings {
        path: PathBuf,
        source: serde_json::Error,
    },
    #[error("There's already a profile named \"{0}\". Pick another name")]
    ProfileName(String),
    #[error("There's no profile named \"{0}\" anymore")]
    ProfileMissing(String),
    #[error("Sprout can't read that save")]
    SaveUnreadable,
    #[error("The game changed that save while it was being backed up. Try again")]
    SaveChanging,
    #[error("That backup is incomplete, so nothing was changed")]
    BackupIncomplete,
    #[error("Couldn't download the mod list: {0}")]
    Network(#[from] reqwest::Error),
    #[error("Couldn't check for updates: {0}")]
    Updates(reqwest::Error),
    #[error("Couldn't understand the mod list: {0}")]
    Catalog(json5::Error),
    #[error("Couldn't reach Nexus Mods: {0}")]
    Nexus(reqwest::Error),
    #[error("Couldn't understand the answer from Nexus Mods")]
    NexusAnswer,
    #[error("Nexus Mods didn't accept your API key. Check it in Settings")]
    NexusKey,
    #[error("Add your Nexus Mods API key in Settings, then press the download button again")]
    NexusKeyMissing,
    #[error("Sprout can only install single mods from Nexus Mods, not this kind of link")]
    NexusLink,
    #[error("That Nexus Mods download is for another game")]
    NexusOtherGame,
    #[error(
        "Nexus Mods refused the download. The link may have expired or be for \
         another account. Press the download button on the mod's page again"
    )]
    NexusRefused,
    #[error("Couldn't make Sprout open the links from Nexus Mods: {0}")]
    LinkHandler(String),
    #[error("That file is no longer on Nexus Mods")]
    NexusNotFound,
    #[error("You've reached the Nexus Mods request limit. Try again in an hour")]
    NexusLimit,
    #[error("Sprout can only install zip files, and \"{0}\" isn't one. Install it by hand")]
    NotAZip(String),
}

/// Attaches what was being done, and to which path, to an [`io::Error`].
pub(crate) trait IoContext<T> {
    fn context(self, action: &'static str, path: impl Into<PathBuf>) -> Result<T>;
}

impl<T> IoContext<T> for io::Result<T> {
    fn context(self, action: &'static str, path: impl Into<PathBuf>) -> Result<T> {
        self.map_err(|source| Error::Io {
            action,
            path: path.into(),
            source,
        })
    }
}
