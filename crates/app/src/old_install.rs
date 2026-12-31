//! The copy of Gho in Program Files that this one took over from.
//!
//! Up to 2.2 the installer put Gho in `C:\Program Files\Gho`, for every account on the PC, so each
//! update needed administrator approval. Now it installs for one user (`tools/installer/gho.iss`). An
//! update can't remove the old copy without that approval, so it is left in place, and Gho offers
//! to remove it: a corner card once, and a row in Settings > About > Updates while it is there.
//!
//! - Only the installer's all-users entry in HKLM counts, which takes an administrator to write:
//!   its uninstaller runs with administrator rights.
//! - Removing the old copy keeps everything the two share (settings, passwords, the search
//!   service): its uninstaller sees this copy and leaves them (`uninstall::other_copies`).
//! - That uninstaller takes the file dialog registration for its own, since every copy uses the
//!   same folder for it, and would undo it together with "Open folders in Gho". The environment
//!   in [`LEAVE_SHELL_ALONE`] keeps it off both. It doesn't get through the approval prompt, so
//!   Gho itself is what gets approved (`gho.exe --remove-old-install`) and starts the uninstaller.
//! - Taskbar and Start pins, the "Start at sign-in" shortcut and the user's own desktop shortcuts
//!   that start the old copy are pointed at this one. "Open folders in Gho" and the file dialog
//!   follow by themselves at every start.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gpui::{App, Global};

use crate::instance::same_file;
use crate::update::Version;

/// The old uninstaller asks nothing and keeps the settings.
const REMOVE_ARGS: [&str; 4] = [
    "/VERYSILENT",
    "/SUPPRESSMSGBOXES",
    "/NORESTART",
    "/KEEPSETTINGS",
];
/// `gho.exe --remove-old-install`: the elevated half of [`remove`].
pub(crate) const ARG: &str = "--remove-old-install";
/// Makes the old uninstaller leave Windows' folder and file dialog settings alone.
const LEAVE_SHELL_ALONE: [&str; 2] = ["GHO_NO_FOLDER_HANDLER", "GHO_NO_FILE_DIALOG"];
/// The first Gho whose uninstaller leaves another copy's things alone and knows
/// [`LEAVE_SHELL_ALONE`]. For older ones nothing is offered.
const FIRST_SAFE: &str = "1.0.0";
/// The uninstaller may still be deleting files when the process that was started ends.
const REMOVE_WAIT: Duration = Duration::from_secs(30);

/// An all-users copy that can go.
#[derive(Clone, Debug, PartialEq, Eq)]
struct OldInstall {
    exe: PathBuf,
    uninstaller: PathBuf,
}

/// Where removing the old copy stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum State {
    /// There is none, or it isn't known yet.
    #[default]
    None,
    Found,
    Removing,
    /// Not removed: approval was declined, or the uninstaller failed.
    Failed,
}

impl Global for State {}

impl State {
    pub(crate) fn get(cx: &App) -> Self {
        cx.try_global::<Self>().copied().unwrap_or_default()
    }

    pub(crate) fn set(self, cx: &mut App) {
        cx.set_global(self);
        cx.refresh_windows();
    }
}

/// The old copy in `dir`, for a Gho running as `me`: its exe and uninstaller are there, it isn't
/// this copy, and its version leaves shared things alone.
fn old_install_in(dir: &Path, version: &str, me: &Path) -> Option<OldInstall> {
    let exe = dir.join("gho.exe");
    let uninstaller = dir.join(crate::update::SETUP_UNINSTALLER);
    let safe = Version::parse(version)? >= Version::parse(FIRST_SAFE)?;
    (safe && dir.is_absolute() && exe.is_file() && uninstaller.is_file() && !same_file(&exe, me))
        .then_some(OldInstall { exe, uninstaller })
}

/// Asks Windows. Background thread.
fn find() -> Option<OldInstall> {
    use windows::Win32::System::Registry::HKEY_LOCAL_MACHINE;
    let read = |value| {
        crate::win::read_reg_string(
            HKEY_LOCAL_MACHINE,
            crate::uninstall::SETUP_UNINSTALL_KEY,
            value,
        )
    };
    old_install_in(
        Path::new(&read("InstallLocation")?),
        &read("DisplayVersion")?,
        &std::env::current_exe().ok()?,
    )
}

/// Looks for an old copy once at startup and points shortcuts to it at this one. Only a copy the
/// installer put here took over from it; a portable one just runs next to it.
pub(crate) fn detect(cx: &mut App) {
    if !crate::update::installed_by_setup() {
        return;
    }
    let (tx, rx) = flume::bounded(1);
    crate::explorer::spawn_thread("old-install", move || {
        let Some(old) = find() else { return };
        if let Ok(me) = std::env::current_exe() {
            for dir in shortcut_folders() {
                repoint_shortcuts(&dir, &old.exe, &me);
            }
        }
        let _ = tx.send(());
    });
    cx.spawn(async move |cx| {
        if rx.recv_async().await.is_ok() {
            cx.update(|cx| State::Found.set(cx));
        }
    })
    .detach();
}

/// Removes the old copy (Windows asks for approval).
pub(crate) fn remove(cx: &mut App) {
    if !matches!(State::get(cx), State::Found | State::Failed) {
        return;
    }
    State::Removing.set(cx);
    let (tx, rx) = flume::bounded(1);
    crate::explorer::spawn_thread("old-install-remove", move || {
        let ran = std::env::current_exe()
            .map_err(|err| err.to_string())
            .and_then(|me| crate::win::run_elevated(&me, ARG).map_err(|err| err.to_string()));
        if ran != Ok(0) {
            log::info!("old install: not removed: {ran:?}");
        }
        // Whatever was reported, it is done when the old copy is gone.
        let _ = tx.send(if find().is_none() { State::None } else { State::Failed });
    });
    cx.spawn(async move |cx| {
        if let Ok(state) = rx.recv_async().await {
            cx.update(|cx| state.set(cx));
        }
    })
    .detach();
}

/// [`ARG`]: runs the old copy's uninstaller and waits until it is done. Runs elevated, so it takes
/// nothing from the command line: the uninstaller is the one registered in HKLM.
pub(crate) fn run_cli() -> std::process::ExitCode {
    let Some(old) = find() else {
        return std::process::ExitCode::SUCCESS;
    };
    let ran = std::process::Command::new(&old.uninstaller)
        .args(REMOVE_ARGS)
        .envs(LEAVE_SHELL_ALONE.map(|name| (name, "1")))
        .status();
    if ran.is_ok_and(|status| status.success()) && wait_until_gone(&old.exe) {
        std::process::ExitCode::SUCCESS
    } else {
        std::process::ExitCode::FAILURE
    }
}

fn wait_until_gone(exe: &Path) -> bool {
    let deadline = Instant::now() + REMOVE_WAIT;
    while exe.exists() {
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    true
}

/// Where this user's own shortcuts to Gho can be: pinned to the taskbar or Start, started at
/// sign-in, and on the desktop.
fn shortcut_folders() -> Vec<PathBuf> {
    const PINNED: &str = r"Microsoft\Internet Explorer\Quick Launch\User Pinned";
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .iter()
        .flat_map(|appdata| {
            [
                appdata.join(PINNED).join("TaskBar"),
                appdata.join(PINNED).join("StartMenu"),
                appdata.join(r"Microsoft\Windows\Start Menu\Programs\Startup"),
            ]
        })
        .chain(crate::win::desktop_folder())
        .collect()
}

/// Points the shortcuts in `dir` that start `old` at `new`; everything else about them stays.
fn repoint_shortcuts(dir: &Path, old: &Path, new: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for link in entries.flatten().map(|e| e.path()) {
        let is_link = link
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("lnk"));
        if !is_link
            || !crate::win::read_shortcut(&link).is_some_and(|(target, _)| same_file(&target, old))
        {
            continue;
        }
        match crate::win::retarget_shortcut(&link, new) {
            Ok(()) => crate::win_fast_recycle::send(
                windows::Win32::UI::Shell::SHCNE_UPDATEITEM,
                &link,
            ),
            Err(err) => log::warn!("old install: a shortcut still starts the old copy: {err}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let dir = crate::win::long_temp_dir()
                .join(format!("gho-old-install-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn install(dir: &Path) {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join("gho.exe"), b"old").unwrap();
        std::fs::write(dir.join("unins000.exe"), b"old").unwrap();
    }

    #[test]
    fn only_another_complete_and_safe_copy_counts() {
        let tmp = TempDir::new("copies");
        let old = tmp.0.join("Program Files").join("Gho");
        let me = tmp.0.join("Programs").join("Gho").join("gho.exe");
        assert_eq!(old_install_in(&old, "2.2.0", &me), None, "nothing there");
        install(&old);
        install(me.parent().unwrap());
        let found = old_install_in(&old, "2.2.0", &me).unwrap();
        assert_eq!(found.exe, old.join("gho.exe"));
        assert_eq!(found.uninstaller, old.join("unins000.exe"));
        assert_eq!(
            old_install_in(&old, "0.8.18", &me),
            None,
            "its uninstaller would take the shared settings along"
        );
        assert_eq!(old_install_in(&old, "2.2.0", &found.exe), None, "itself");
        std::fs::remove_file(old.join("unins000.exe")).unwrap();
        assert_eq!(old_install_in(&old, "2.2.0", &me), None, "no uninstaller");
    }

    #[test]
    fn shortcuts_to_the_old_copy_start_this_one() {
        let tmp = TempDir::new("links");
        let dir = &tmp.0;
        let (old, new, other) = (
            dir.join(r"old\gho.exe"),
            dir.join(r"new\gho.exe"),
            dir.join(r"other\app.exe"),
        );
        for exe in [&old, &new, &other] {
            std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
            std::fs::write(exe, b"x").unwrap();
        }
        let pins = dir.join("pins");
        std::fs::create_dir_all(&pins).unwrap();
        crate::win::write_shortcut(&pins.join("Gho.lnk"), &old, "").unwrap();
        crate::win::write_shortcut(&pins.join("App.lnk"), &other, "").unwrap();
        repoint_shortcuts(&pins, &old, &new);
        let target = |name: &str| crate::win::read_shortcut(&pins.join(name)).unwrap().0;
        assert!(same_file(&target("Gho.lnk"), &new));
        assert!(same_file(&target("App.lnk"), &other));
    }
}
