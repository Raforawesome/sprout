//! Importing mods from zip files and exporting them again.

use crate::{
    Error, ModId, ModLibrary, Result,
    error::IoContext,
    fs_util::{is_taken, staging_dir},
    library::{Location, is_manifest, scan_root},
};
use std::{
    collections::BTreeSet,
    fs::{self, File},
    io::{self, BufReader, BufWriter, Write},
    path::{Path, PathBuf},
};
use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};

impl ModLibrary {
    /// Installs every mod in a zip, or none of them if anything goes wrong.
    /// Existing mods are never overwritten.
    pub fn import_zip(&self, zip_path: &Path) -> Result<()> {
        let zip_error = |source| Error::Zip {
            path: zip_path.to_path_buf(),
            source,
        };
        let file = File::open(zip_path).context("open", zip_path)?;
        let mut archive = ZipArchive::new(BufReader::new(file)).map_err(zip_error)?;

        // Staging on the same drive means installing is only a rename.
        let staging = staging_dir(&self.mods_dir)?;
        let contents = staging.path().join("contents");
        fs::create_dir(&contents).context("create", &contents)?;
        archive.extract(&contents).map_err(zip_error)?;

        let folders = installable_folders(&contents, zip_path)?;
        if folders.is_empty() {
            return Err(Error::NoModsInArchive(zip_path.to_path_buf()));
        }
        for (_, name) in &folders {
            let roots = [&self.mods_dir, &self.disabled_dir];
            if roots.iter().any(|root| is_taken(&root.join(name))) {
                return Err(Error::AlreadyInstalled(name.display().to_string()));
            }
        }

        let mut installed: Vec<(&Path, PathBuf)> = Vec::new();
        for (from, name) in &folders {
            let to = self.mods_dir.join(name);
            if let Err(e) = fs::rename(from, &to) {
                for (from, to) in installed {
                    let _ = fs::rename(to, from);
                }
                return Err(e).context("install", to);
            }
            installed.push((from, to));
        }
        Ok(())
    }

    /// Writes mods to a zip that [`Self::import_zip`] can read. An existing
    /// file is only replaced once the new one is complete.
    pub fn export_zip(&self, ids: &[ModId], zip_path: &Path) -> Result<()> {
        let zip_error = |source| Error::Zip {
            path: zip_path.to_path_buf(),
            source,
        };
        let folder = match zip_path.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => parent,
            _ => Path::new("."),
        };
        let builder = tempfile::Builder::new();
        #[cfg(unix)]
        let builder = {
            // Temporary files are private by default, but this one is kept.
            use std::os::unix::fs::PermissionsExt;
            let mut builder = builder;
            builder.permissions(fs::Permissions::from_mode(0o666));
            builder
        };
        let mut output = builder.tempfile_in(folder).context("write to", folder)?;

        let mut writer = ZipWriter::new(BufWriter::new(output.as_file_mut()));
        for id in ids {
            add_dir(
                &mut writer,
                &self.path_of(id),
                id.relative_path(),
                &zip_error,
            )?;
        }
        let mut buffer = writer.finish().map_err(zip_error)?;
        buffer.flush().context("write to", zip_path)?;
        drop(buffer);
        output
            .persist(zip_path)
            .map_err(|e| e.error)
            .context("write to", zip_path)?;
        Ok(())
    }
}

/// Top-level folders that contain mods, with the names to install them under.
fn installable_folders(contents: &Path, zip_path: &Path) -> Result<Vec<(PathBuf, PathBuf)>> {
    for entry in fs::read_dir(contents).context("read", contents)? {
        // The zip is a single mod without a folder of its own.
        if is_manifest(&entry.context("read", contents)?.path()) {
            let stem = zip_path.file_stem().unwrap_or_default().to_string_lossy();
            let name = match stem.trim_start_matches('.') {
                "" => "Imported mod",
                name => name,
            };
            return Ok(vec![(contents.to_path_buf(), name.into())]);
        }
    }
    let names: BTreeSet<PathBuf> = scan_root(contents, Location::Enabled)?
        .mods
        .iter()
        .filter_map(|m| m.id.relative_path().iter().next().map(PathBuf::from))
        .collect();
    Ok(names
        .into_iter()
        .map(|name| (contents.join(&name), name))
        .collect())
}

fn add_dir<W: Write + io::Seek>(
    writer: &mut ZipWriter<W>,
    dir: &Path,
    name: &Path,
    zip_error: &impl Fn(zip::result::ZipError) -> Error,
) -> Result<()> {
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    writer
        .add_directory_from_path(name, options)
        .map_err(zip_error)?;
    for entry in fs::read_dir(dir).context("read", dir)? {
        let entry = entry.context("read", dir)?;
        let (path, name) = (entry.path(), name.join(entry.file_name()));
        if path.is_dir() {
            add_dir(writer, &path, &name, zip_error)?;
        } else {
            let mut file = File::open(&path).context("open", &path)?;
            let size = file.metadata().context("read", &path)?.len();
            let options = options.large_file(size >= u64::from(u32::MAX));
            writer
                .start_file_from_path(&name, options)
                .map_err(zip_error)?;
            io::copy(&mut file, writer).context("export", &path)?;
        }
    }
    Ok(())
}
