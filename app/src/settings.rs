//! What this device calls itself, and where its library is.

use pinax_protocol::LibraryStore;
use serde::{Deserialize, Serialize};
use std::fs;
use std::hash::{BuildHasher, RandomState};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    /// Names this device in the event logs. Each device writes only its own log, so two that share
    /// a library must never have the same name.
    pub host: String,
    /// The library's folder; `library` in the app's own data when not given.
    library: Option<PathBuf>,
    /// The folder of an OKF wiki, if there is one.
    wiki: Option<PathBuf>,
}

impl Settings {
    /// Reads the settings, or writes the first ones on a new device.
    pub fn read(path: &Path) -> Result<Self, String> {
        let problem = |err: &dyn std::fmt::Display| format!("{}: {err}", path.display());
        match fs::read(path) {
            Ok(raw) => serde_json::from_slice(&raw).map_err(|err| problem(&err)),
            Err(err) if err.kind() == ErrorKind::NotFound => {
                let settings = Self {
                    host: new_host(),
                    library: None,
                    wiki: None,
                };
                if let Some(dir) = path.parent() {
                    fs::create_dir_all(dir).map_err(|err| problem(&err))?;
                }
                let raw = serde_json::to_vec_pretty(&settings).map_err(|err| problem(&err))?;
                fs::write(path, raw).map_err(|err| problem(&err))?;
                Ok(settings)
            }
            Err(err) => Err(problem(&err)),
        }
    }

    /// The library to open. A folder that was chosen has to be there, or a disk that is not
    /// connected would look like a library that lost its books.
    pub fn store(&self, data_dir: &Path) -> Result<LibraryStore, String> {
        for dir in [&self.library, &self.wiki].into_iter().flatten() {
            if !dir.is_dir() {
                return Err(format!("{} is not a folder", dir.display()));
            }
        }
        let library = self.library.clone().unwrap_or_else(|| data_dir.join("library"));
        Ok(LibraryStore::new(library, self.wiki.clone(), self.host.clone()))
    }
}

/// Such as `android-5f0c21d9`.
fn new_host() -> String {
    let random = RandomState::new().hash_one(std::process::id()) as u32;
    format!("{}-{random:08x}", std::env::consts::OS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_device_keeps_its_name_and_a_missing_library_is_not_an_empty_one() {
        let dir = std::env::temp_dir().join(format!("pinax-settings-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("settings.json");

        let first = Settings::read(&path).unwrap();
        assert_eq!(Settings::read(&path).unwrap(), first);
        assert!(first.store(&dir).unwrap().load_placed().unwrap().works.is_empty());

        let gone = dir.join("gone");
        let moved = Settings { library: Some(gone.clone()), ..first };
        fs::write(&path, serde_json::to_vec(&moved).unwrap()).unwrap();
        let problem = Settings::read(&path).unwrap().store(&dir).unwrap_err();
        assert!(problem.contains("gone"), "{problem}");
        fs::create_dir(&gone).unwrap();
        assert!(moved.store(&dir).is_ok());

        fs::write(&path, r#"{ "host": "desk", "libary": "/books" }"#).unwrap();
        assert!(Settings::read(&path).unwrap_err().contains("libary"));
        let _ = fs::remove_dir_all(&dir);
    }
}
