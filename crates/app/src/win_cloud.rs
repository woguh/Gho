//! Per-item cloud sync state from the Cloud Files API (OneDrive, Dropbox, iCloud and any other
//! provider built on it).
//!
//! - Sync root: `CfGetSyncRootInfoByPath` on the folder, which also finds roots that aren't listed
//!   in the sidebar (a provider that didn't register with `StorageProviderSyncRootManager`).
//!   Only asked where a folder on the way up is marked: see [`marked_above`].
//! - In sync or not: `CfGetPlaceholderInfo` on a handle opened for attributes only, with
//!   `FILE_FLAG_OPEN_REPARSE_POINT`, so the cloud filter never hydrates anything. Only local
//!   placeholders are opened; online-only items are left alone.
//!
//! One `CreateFileW` and one call per item: a 10,000-item OneDrive folder takes a fraction of a
//! second on a background thread, and the explorer caches the result per folder.

use std::path::Path;
use std::sync::Arc;

use windows::Win32::Foundation::{CloseHandle, ERROR_MORE_DATA};
use windows::Win32::Storage::CloudFilters::{
    CF_IN_SYNC_STATE_NOT_IN_SYNC, CF_PLACEHOLDER_BASIC_INFO, CF_PLACEHOLDER_INFO_BASIC,
    CF_SYNC_ROOT_BASIC_INFO, CF_SYNC_ROOT_INFO_BASIC, CfGetPlaceholderInfo,
    CfGetSyncRootInfoByPath,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS, FILE_ATTRIBUTE_RECALL_ON_OPEN,
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FindClose,
    FindFirstFileW, GetFileAttributesW, INVALID_FILE_ATTRIBUTES, OPEN_EXISTING, WIN32_FIND_DATAW,
};
use windows::core::{HSTRING, PCWSTR};

use crate::shell::CloudScan;

/// Most items read per folder; past that the rest show their attribute state only.
const MAX_ITEMS: usize = 20_000;

/// What the cloud filter leaves on a sync root and its placeholders.
const MARKS: u32 = FILE_ATTRIBUTE_REPARSE_POINT.0
    | FILE_ATTRIBUTE_RECALL_ON_OPEN.0
    | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS.0;

/// Whether `dir` or a folder above it may be a sync root. Background thread.
///
/// `CfGetSyncRootInfoByPath` leaves a handle to this process open each time its answer is no
/// (Windows 11 26300), which is nearly every folder. A sync root's own folder is always marked, so
/// without a mark on the way up there is nothing to ask. What can't be read counts as marked.
fn marked_above(dir: &Path) -> bool {
    // The real place: a junction or a `subst` drive can lead into a cloud folder.
    let Ok(real) = std::fs::canonicalize(dir) else {
        return true;
    };
    real.ancestors().any(|folder| {
        let name = HSTRING::from(folder.as_os_str());
        let attributes = if folder.parent().is_none() {
            // A drive's root has no entry to find.
            // SAFETY: `name` is NUL-terminated and outlives the call.
            unsafe { GetFileAttributesW(&name) }
        } else {
            let mut data = WIN32_FIND_DATAW::default();
            // The entry, not a handle: the filter hides its mark from handles.
            // SAFETY: `name` is NUL-terminated, `data` valid; the search is closed at once.
            match unsafe { FindFirstFileW(&name, &raw mut data) } {
                Ok(search) => {
                    // SAFETY: the search handle came from FindFirstFileW above.
                    let _ = unsafe { FindClose(search) };
                    data.dwFileAttributes
                }
                Err(_) => INVALID_FILE_ATTRIBUTES,
            }
        };
        // INVALID_FILE_ATTRIBUTES has every bit set.
        attributes & MARKS != 0
    })
}

/// Whether `dir` is inside a Cloud Files sync root.
pub(crate) fn in_sync_root(dir: &Path) -> bool {
    if !marked_above(dir) {
        return false;
    }
    let wide = HSTRING::from(dir.as_os_str());
    let mut info = CF_SYNC_ROOT_BASIC_INFO::default();
    let size = size_of::<CF_SYNC_ROOT_BASIC_INFO>() as u32;
    // SAFETY: `info` is a valid buffer of `size` bytes for the duration of the call.
    let result = unsafe {
        CfGetSyncRootInfoByPath(
            &wide,
            CF_SYNC_ROOT_INFO_BASIC,
            std::ptr::from_mut(&mut info).cast(),
            size,
            None,
        )
    };
    result.is_ok() || result.is_err_and(|e| e.code() == ERROR_MORE_DATA.to_hresult())
}

/// Whether the placeholder at `path` is marked not in sync. `None` if it can't be opened or isn't
/// a placeholder.
fn not_in_sync(path: &Path, buffer: &mut [u64]) -> Option<bool> {
    let wide = HSTRING::from(path.as_os_str());
    // SAFETY: plain CreateFileW with a NUL-terminated path; the handle is closed below.
    let handle = unsafe {
        CreateFileW(
            PCWSTR(wide.as_ptr()),
            FILE_READ_ATTRIBUTES.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            None,
        )
    }
    .ok()?;
    let len = std::mem::size_of_val(buffer) as u32;
    // SAFETY: `buffer` is u64-aligned (enough for CF_PLACEHOLDER_BASIC_INFO) and `len` bytes long.
    let result = unsafe {
        CfGetPlaceholderInfo(
            handle,
            CF_PLACEHOLDER_INFO_BASIC,
            buffer.as_mut_ptr().cast(),
            len,
            None,
        )
    };
    // SAFETY: the handle came from CreateFileW above.
    let _ = unsafe { CloseHandle(handle) };
    // The fixed part is filled even when the file identity didn't fit.
    if result.is_err_and(|e| e.code() != ERROR_MORE_DATA.to_hresult()) {
        return None;
    }
    // SAFETY: the call succeeded, so the buffer starts with a CF_PLACEHOLDER_BASIC_INFO.
    let info = unsafe { &*buffer.as_ptr().cast::<CF_PLACEHOLDER_BASIC_INFO>() };
    Some(info.InSyncState == CF_IN_SYNC_STATE_NOT_IN_SYNC)
}

/// See [`crate::shell::Shell::cloud_scan`].
pub(crate) fn scan(dir: &Path, items: &[Arc<str>]) -> CloudScan {
    if !in_sync_root(dir) {
        return CloudScan::default();
    }
    // Room for the fixed part and the largest file identity (4 KB).
    let mut buffer = vec![0_u64; 4096 / 8 + 8];
    let syncing = items
        .iter()
        .take(MAX_ITEMS)
        .filter(|name| not_in_sync(&dir.join(&***name), &mut buffer) == Some(true))
        .cloned()
        .collect();
    CloudScan {
        sync_root: true,
        syncing,
        not_synced: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A plain temp folder is no sync root and nothing in it is read as syncing.
    #[test]
    fn temp_folders_are_not_cloud() {
        let dir = std::env::temp_dir().join(format!("gho-cloud-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.txt"), b"a").unwrap();
        assert!(!in_sync_root(&dir));
        let mut buffer = vec![0_u64; 520];
        assert_eq!(not_in_sync(&dir.join("a.txt"), &mut buffer), None);
        assert_eq!(scan(&dir, &[Arc::from("a.txt")]), CloudScan::default());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An ordinary folder is settled without asking the cloud filter, which would leave a handle
    /// open each time.
    #[test]
    fn ordinary_folders_are_not_asked_about() {
        assert!(!marked_above(&std::env::temp_dir()));
        assert!(!marked_above(Path::new(r"C:\")));
        // Can't be read: Windows decides, as it did for every folder.
        assert!(marked_above(Path::new(r"C:\gho-no-such-folder")));
    }

    /// Makes a real sync root in the temp folder, so run it by hand and alone:
    /// `cargo test -p arke-app a_real_sync_root -- --ignored`.
    #[test]
    #[ignore = "registers a sync root with Windows for a moment and counts this process's handles"]
    fn a_real_sync_root_is_found_and_no_handles_pile_up() {
        use windows::Win32::Storage::CloudFilters::{
            CF_REGISTER_FLAG_NONE, CF_SYNC_POLICIES, CF_SYNC_REGISTRATION, CfRegisterSyncRoot,
            CfUnregisterSyncRoot,
        };
        use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessHandleCount};

        fn handles_left_by(what: impl Fn()) -> i64 {
            let count = || {
                let mut n = 0;
                // SAFETY: a pseudo handle that needs no closing and a valid out pointer.
                unsafe { GetProcessHandleCount(GetCurrentProcess(), &raw mut n) }.unwrap();
                i64::from(n)
            };
            what();
            let before = count();
            for _ in 0..50 {
                what();
            }
            count() - before
        }

        let base = std::env::temp_dir().join(format!("gho-cloud-root-{}", std::process::id()));
        let root = base.join("cloud");
        let deep = root.join("sub").join("deep");
        let plain = base.join("plain");
        let junction = base.join("junction");
        std::fs::create_dir_all(&deep).unwrap();
        std::fs::create_dir_all(&plain).unwrap();
        std::fs::write(root.join("a.txt"), b"a").unwrap();
        let made = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .args([&junction, &deep])
            .output()
            .unwrap();
        assert!(made.status.success());

        let path = HSTRING::from(root.as_os_str());
        let (name, version) = (HSTRING::from("GhoTest"), HSTRING::from("1"));
        let identity = [1_u8; 8];
        let registration = CF_SYNC_REGISTRATION {
            StructSize: size_of::<CF_SYNC_REGISTRATION>() as u32,
            ProviderName: PCWSTR(name.as_ptr()),
            ProviderVersion: PCWSTR(version.as_ptr()),
            SyncRootIdentity: identity.as_ptr().cast(),
            SyncRootIdentityLength: 8,
            ..Default::default()
        };
        let policies = CF_SYNC_POLICIES {
            StructSize: size_of::<CF_SYNC_POLICIES>() as u32,
            ..Default::default()
        };
        // SAFETY: every pointer in both structures outlives the call.
        unsafe {
            CfRegisterSyncRoot(
                &path,
                &raw const registration,
                &raw const policies,
                CF_REGISTER_FLAG_NONE,
            )
        }
        .unwrap();
        let found = [&root, &deep, &junction, &plain].map(|dir| in_sync_root(dir));
        let left = [&root, &deep, &junction, &plain]
            .map(|dir| handles_left_by(|| drop(scan(dir, &[Arc::from("a.txt")]))));
        // SAFETY: undoes the registration above.
        unsafe { CfUnregisterSyncRoot(&path) }.unwrap();
        let _ = std::fs::remove_dir(&junction);
        std::fs::remove_dir_all(&base).unwrap();
        assert_eq!(found, [true, true, true, false]);
        assert_eq!(left, [0; 4]);
    }
}
