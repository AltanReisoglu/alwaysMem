//! The texts, one file for each event, under names that say nothing about them.

use std::collections::HashSet;
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

pub(crate) struct Contents {
    directory: PathBuf,
}

impl Contents {
    pub fn open(directory: PathBuf) -> io::Result<Contents> {
        folder(&directory)?;
        Ok(Contents { directory })
    }

    /// Saves the bytes for good, and gives the name to find them by.
    pub fn write(&self, month: &str, bytes: &[u8]) -> io::Result<String> {
        let folder_path = self.directory.join(month);
        if folder(&folder_path)? {
            sync_folder(&self.directory)?;
        }
        let name = format!("{month}/{}", random()?);
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(self.directory.join(&name))?;
        file.write_all(bytes)?;
        file.sync_data()?;
        sync_folder(&folder_path)?;
        Ok(name)
    }

    /// `None` if it was erased.
    pub fn read(&self, name: &str) -> io::Result<Option<Vec<u8>>> {
        match fs::read(self.path(name)?) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// Whether it was still there.
    pub fn erase(&self, name: &str) -> io::Result<bool> {
        let path = self.path(name)?;
        match fs::remove_file(&path) {
            Ok(()) => {
                sync_folder(path.parent().unwrap_or(&self.directory))?;
                Ok(true)
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error),
        }
    }

    /// Erases what a crash left behind before its envelope was written.
    pub fn erase_all_but(&self, known: &HashSet<String>) -> io::Result<()> {
        for month in fs::read_dir(&self.directory)? {
            let month = month?;
            if !month.file_type()?.is_dir() {
                continue;
            }
            for file in fs::read_dir(month.path())? {
                let file = file?;
                let name = format!(
                    "{}/{}",
                    month.file_name().to_string_lossy(),
                    file.file_name().to_string_lossy()
                );
                if !known.contains(&name) {
                    fs::remove_file(file.path())?;
                }
            }
        }
        Ok(())
    }

    /// A damaged log must not lead us out of our folder.
    fn path(&self, name: &str) -> io::Result<PathBuf> {
        let fine = |c: char| c.is_ascii_alphanumeric() || c == '-';
        match name.split_once('/') {
            Some((month, file)) if month.chars().all(fine) && file.chars().all(fine) => {
                Ok(self.directory.join(month).join(file))
            }
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{name:?} is no name of a content file"),
            )),
        }
    }
}

/// Makes a folder that only the user can open. Tells whether it is new.
pub(crate) fn folder(path: &Path) -> io::Result<bool> {
    if path.is_dir() {
        return Ok(false);
    }
    DirBuilder::new().recursive(true).mode(0o700).create(path)?;
    Ok(true)
}

/// Makes sure that a file that was just made or removed stays so.
pub(crate) fn sync_folder(path: &Path) -> io::Result<()> {
    File::open(path)?.sync_all()
}

pub(crate) fn random() -> io::Result<String> {
    let mut bytes = [0; 16];
    File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}
