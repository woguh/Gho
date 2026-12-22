//! "Pick files with Gho": other programs' "Open" window is Gho's (`choose.rs`).
//!
//! While the setting is on, Windows' class for that window points at `gho_dialog.dll` for this user
//! (`HKCU\Software\Classes\CLSID\…`, nothing for other users or programs run as administrator, which
//! ignore it). The library is part of `gho.exe` and is written to `%LOCALAPPDATA%\Gho\dialog`, under
//! a name with its hash: programs that have it loaded keep the file in use, so a new version goes
//! next to the old one. `gho_dialog.txt` there says which `gho.exe` to start.
//!
//! The library shows Windows' own window whenever that `gho.exe` is missing, so nothing breaks when
//! Gho is deleted by hand.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use arke_core::folder_handler::{Error, RegValue, Registry};
use gpui::{App, Entity};
use sha2::{Digest as _, Sha256};

use crate::settings::SettingsStore;

/// `build.rs` compiles it from `dialog/gho_dialog.rs`.
const LIBRARY: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/gho_dialog.dll"));
const CLASS: &str = r"Software\Classes\CLSID\{DC1C5A9C-E88A-4dde-A5A1-60F82A20AEF7}";
const SERVER: &str =
    r"Software\Classes\CLSID\{DC1C5A9C-E88A-4dde-A5A1-60F82A20AEF7}\InprocServer32";
/// Keeps what another program had registered, to put back.
const PREVIOUS: &str = "GhoPrevious";
const THREADING: &str = "ThreadingModel";
const HOME: &str = "gho_dialog.txt";

pub(crate) struct Registration {
    registry: Arc<dyn Registry>,
    /// Where this copy of Gho keeps the library. A registration elsewhere is another copy's.
    dir: PathBuf,
    exe: PathBuf,
}

impl Registration {
    /// `None` when the folders are unknown, or when a live check keeps Windows as it is.
    pub(crate) fn real() -> Option<Self> {
        if ["GHO_NO_FILE_DIALOG", "GHO_TAKEOVER_TEST_ROOT"]
            .iter()
            .any(|name| std::env::var_os(name).is_some())
        {
            return None;
        }
        let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from)?;
        Some(Self {
            registry: Arc::new(crate::win_registry::UserRegistry),
            dir: local.join(r"Gho\dialog"),
            exe: std::env::current_exe().ok()?,
        })
    }

    fn registered(&self) -> Result<Option<String>, Error> {
        Ok(self.registry.read(SERVER, "")?.and_then(|v| v.as_sz()))
    }

    /// Whether the class points at this copy's library.
    pub(crate) fn ours(&self) -> bool {
        matches!(self.registered(), Ok(Some(path)) if self.is_ours(&path))
    }

    fn is_ours(&self, library: &str) -> bool {
        let parent = Path::new(library)
            .parent()
            .map(|p| p.as_os_str().to_ascii_lowercase());
        parent == Some(self.dir.as_os_str().to_ascii_lowercase())
    }

    /// Writes the library and points Windows at it. Repeating it repairs what changed.
    fn enable(&self) -> Result<(), Error> {
        let file = |e: std::io::Error| Error::Backup(format!("{}: {e}", self.dir.display()));
        let hash = Sha256::digest(LIBRARY);
        let name = format!(
            "gho_dialog-{:02x}{:02x}{:02x}{:02x}.dll",
            hash[0], hash[1], hash[2], hash[3]
        );
        let library = self.dir.join(&name);
        std::fs::create_dir_all(&self.dir).map_err(file)?;
        if std::fs::read(&library).map_or(true, |bytes| bytes != LIBRARY) {
            std::fs::write(&library, LIBRARY).map_err(file)?;
        }
        std::fs::write(self.dir.join(HOME), self.home()).map_err(file)?;
        let path = library.to_string_lossy().into_owned();
        let before = self.registered()?;
        if before.as_deref() != Some(&*path) {
            if let Some(before) = before.filter(|b| !self.is_ours(b)) {
                self.registry
                    .write(SERVER, PREVIOUS, &RegValue::sz(&before))?;
            }
            // Threading first: from the moment the path is there, programs use it.
            self.registry
                .write(SERVER, THREADING, &RegValue::sz("Apartment"))?;
            self.registry.write(SERVER, "", &RegValue::sz(&path))?;
            log::info!("file dialog: registered {path}");
        }
        self.sweep(Some(&name));
        Ok(())
    }

    /// Which Gho to start, with the folders its settings are in.
    fn home(&self) -> String {
        let mut text = format!("exe={}\n", self.exe.display());
        for name in ["APPDATA", "LOCALAPPDATA"] {
            if let Ok(value) = std::env::var(name) {
                text.push_str(&format!("{name}={value}\n"));
            }
        }
        text
    }

    /// Windows' own window again (or whatever was registered before).
    pub(crate) fn disable(&self) -> Result<(), Error> {
        if !self.ours() {
            return Ok(());
        }
        let previous = self
            .registry
            .read(SERVER, PREVIOUS)?
            .and_then(|v| v.as_sz())
            // A library that is gone would leave programs without any window.
            .filter(|path| Path::new(path).is_file());
        if let Some(previous) = previous {
            self.registry.write(SERVER, "", &RegValue::sz(&previous))?;
        } else {
            self.registry.delete_value(SERVER, "")?;
            self.registry.delete_value(SERVER, THREADING)?;
        }
        self.registry.delete_value(SERVER, PREVIOUS)?;
        if self.registry.delete_key_if_empty(SERVER)? {
            self.registry.delete_key_if_empty(CLASS)?;
        }
        log::info!("file dialog: Windows' own again");
        self.sweep(None);
        Ok(())
    }

    /// Deletes the libraries but `keep`; one a program still has loaded stays until next time.
    fn sweep(&self, keep: Option<&str>) {
        let Ok(files) = std::fs::read_dir(&self.dir) else {
            return;
        };
        for file in files.flatten() {
            let name = file.file_name();
            let name = name.to_string_lossy();
            if name.starts_with("gho_dialog-") && Some(&*name) != keep {
                let _ = std::fs::remove_file(file.path());
            }
        }
    }

    fn sync(&self, wanted: bool) {
        let done = if wanted {
            self.enable()
        } else {
            self.disable()
        };
        if let Err(err) = done {
            log::warn!("file dialog: {err}");
        }
    }
}

/// Keeps the registration in step with the setting, on a thread of its own; only the latest wish
/// counts. A start with the setting on repairs it (a moved exe, a new version of the library).
pub(crate) fn follow_setting(
    store: &Entity<SettingsStore>,
    registration: Registration,
    cx: &mut App,
) {
    let (tx, rx) = flume::unbounded::<bool>();
    crate::explorer::spawn_thread("file-dialog", move || {
        while let Ok(wanted) = rx.recv() {
            registration.sync(rx.try_iter().last().unwrap_or(wanted));
        }
    });
    let mut applied = None;
    let mut follow = move |store: &SettingsStore| {
        // Before settings load the values are defaults.
        let wanted = store.settings.pick_files_in_gho;
        if store.loaded && applied.replace(wanted) != Some(wanted) {
            let _ = tx.send(wanted);
        }
    };
    follow(store.read(cx));
    cx.observe(store, move |store, cx| follow(store.read(cx)))
        .detach();
}

#[cfg(test)]
mod tests {
    use super::*;
    use arke_core::folder_handler::MemoryRegistry;

    fn registration(name: &str) -> (Arc<MemoryRegistry>, Registration) {
        let registry = Arc::new(MemoryRegistry::default());
        let dir = std::env::temp_dir().join(format!("gho-dialog-{name}-{}", std::process::id()));
        let registration = Registration {
            registry: Arc::clone(&registry) as Arc<dyn Registry>,
            dir,
            exe: PathBuf::from(r"C:\Apps\Gho\gho.exe"),
        };
        (registry, registration)
    }

    #[test]
    fn on_registers_the_library_and_off_leaves_nothing() {
        let (registry, dialog) = registration("plain");
        dialog.enable().unwrap();
        assert!(dialog.ours());
        let path = registry.text(SERVER, "").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), LIBRARY);
        assert_eq!(
            registry.text(SERVER, THREADING).as_deref(),
            Some("Apartment")
        );
        let home = std::fs::read_to_string(dialog.dir.join(HOME)).unwrap();
        assert!(home.starts_with("exe=C:\\Apps\\Gho\\gho.exe\n"), "{home}");

        // An older library goes, and a repeat changes nothing.
        std::fs::write(dialog.dir.join("gho_dialog-00000000.dll"), "old").unwrap();
        let writes = registry.writes();
        dialog.enable().unwrap();
        assert_eq!(registry.writes(), writes);
        assert!(!dialog.dir.join("gho_dialog-00000000.dll").exists());

        dialog.disable().unwrap();
        assert!(
            registry
                .snapshot()
                .iter()
                .all(|(key, name, _)| name == "<key>" && !key.contains("dc1c5a9c")),
            "{:?}",
            registry.snapshot()
        );
        assert!(!Path::new(&path).exists());
        std::fs::remove_dir_all(&dialog.dir).unwrap();
    }

    #[test]
    fn another_programs_window_comes_back_and_another_copy_is_left_alone() {
        let (registry, dialog) = registration("other");
        let theirs = std::env::current_exe()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        registry.put(SERVER, "", &theirs);
        dialog.disable().unwrap();
        assert_eq!(
            registry.text(SERVER, "").as_deref(),
            Some(&*theirs),
            "not ours to remove"
        );
        dialog.enable().unwrap();
        assert!(dialog.ours());
        dialog.disable().unwrap();
        assert_eq!(registry.text(SERVER, "").as_deref(), Some(&*theirs));
        assert_eq!(registry.text(SERVER, PREVIOUS), None);
        std::fs::remove_dir_all(&dialog.dir).unwrap();
    }
}
