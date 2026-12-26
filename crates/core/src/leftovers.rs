//! Folders that a removed program may have left behind. This is only a guess, so anything
//! that could belong to an installed program is left out, and removal uses the Recycle Bin.

use crate::cleaner::{measure, running, Roots};
use crate::{Error, Result};
use serde::Serialize;
use std::collections::HashSet;
use std::fs;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use time::format_description::well_known::Rfc3339;
use time::OffsetDateTime;
use ts_rs::TS;
use windows::core::{HSTRING, PCWSTR};
use windows::Management::Deployment::PackageManager;
use windows::Win32::UI::Shell::*;
use winreg::enums::{
    HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_32KEY, KEY_WOW64_64KEY,
};
use winreg::RegKey;

const UNUSED: Duration = Duration::from_secs(180 * 24 * 60 * 60);
/// Belong to Windows, drivers, or tools that never register as installed.
const KNOWN: &[&str] = &[
    "amd",
    "ati",
    "cache",
    "comms",
    "connecteddevicesplatform",
    "crashdumps",
    "d3dscache",
    "elevateddiagnostics",
    "fontconfig",
    "git",
    "gobuild",
    "history",
    "intel",
    "microsoft",
    "microsofthelp",
    "nodegyp",
    "npm",
    "npmcache",
    "nuget",
    "nvidia",
    "nvidiacorporation",
    "packagecache",
    "packages",
    "peerdistrepub",
    "pip",
    "placeholdertilelogofolder",
    "pnpm",
    "programs",
    "publishers",
    "python",
    "softwarelicensing",
    "temp",
    "temporaryinternetfiles",
    "tilelogo",
    "uv",
    "virtualstore",
    "windows",
    "yarn",
];

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Leftover {
    pub path: String,
    pub name: String,
    pub bytes: u64,
    pub last_changed: String,
}

fn normalize(text: &str) -> String {
    let letters = text.chars().filter(|c| c.is_alphanumeric());
    letters.flat_map(char::to_lowercase).collect()
}

/// Names of everything that is installed or running, in as many spellings as Windows has.
fn installed() -> HashSet<String> {
    let mut names: Vec<String> = running();
    let uninstall = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall";
    for (hive, view) in [
        (HKEY_LOCAL_MACHINE, KEY_WOW64_64KEY),
        (HKEY_LOCAL_MACHINE, KEY_WOW64_32KEY),
        (HKEY_CURRENT_USER, KEY_WOW64_64KEY),
    ] {
        let Ok(list) = RegKey::predef(hive).open_subkey_with_flags(uninstall, KEY_READ | view)
        else {
            continue;
        };
        for id in list.enum_keys().flatten() {
            if let Ok(app) = list.open_subkey(&id) {
                for value in ["DisplayName", "Publisher"] {
                    names.extend(app.get_value::<String, _>(value));
                }
                if let Ok(path) = app.get_value::<String, _>("InstallLocation") {
                    names.extend(path.split('\\').skip(1).map(str::to_owned));
                }
            }
            names.push(id);
        }
    }
    let packages =
        PackageManager::new().and_then(|m| m.FindPackagesByUserSecurityId(&HSTRING::new()));
    for package in packages.into_iter().flatten() {
        if let Ok(name) = package.Id().and_then(|id| id.Name()) {
            names.push(name.to_string());
        }
    }
    let folders = [
        (&FOLDERID_ProgramFilesX64, 1),
        (&FOLDERID_ProgramFilesX86, 1),
        (&FOLDERID_UserProgramFiles, 1),
        (&FOLDERID_ProgramData, 1),
        (&FOLDERID_Programs, 3),
        (&FOLDERID_CommonPrograms, 3),
        (&FOLDERID_Desktop, 1),
        (&FOLDERID_PublicDesktop, 1),
    ];
    for (id, depth) in folders {
        if let Ok(folder) = crate::paths::known(id) {
            file_names(&folder, depth, &mut names);
        }
    }
    names
        .iter()
        .map(|n| normalize(n))
        .filter(|n| n.len() >= 3)
        .collect()
}

fn file_names(folder: &Path, depth: u32, names: &mut Vec<String>) {
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        names.extend(path.file_stem().map(|n| n.to_string_lossy().into_owned()));
        if depth > 1 && entry.file_type().is_ok_and(|t| t.is_dir()) {
            file_names(&path, depth - 1, names);
        }
    }
}

/// Errs on the side of "still installed": any overlap between the names is enough.
fn is_known(folder: &str, installed: &HashSet<String>) -> bool {
    let name = normalize(folder);
    name.len() < 3
        || KNOWN.contains(&name.as_str())
        || installed
            .iter()
            .any(|i| i.contains(&name) || name.contains(i.as_str()))
}

pub fn find(roots: &Roots) -> Vec<Leftover> {
    find_among(roots, &installed())
}

fn find_among(roots: &Roots, installed: &HashSet<String>) -> Vec<Leftover> {
    let mut found = Vec::new();
    for root in [&roots.local, &roots.roaming] {
        for entry in fs::read_dir(root).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let Ok(meta) = entry.metadata() else { continue };
            if !meta.is_dir() || is_known(&name, installed) {
                continue;
            }
            let path = entry.path();
            let size = measure(&path, &meta);
            let Some(newest) = size.newest else { continue };
            let is_unused = SystemTime::now()
                .duration_since(newest)
                .is_ok_and(|a| a > UNUSED);
            if size.files == 0 || size.unreadable || !is_unused {
                continue;
            }
            found.push(Leftover {
                path: path.display().to_string(),
                name,
                bytes: size.bytes,
                last_changed: OffsetDateTime::from(newest)
                    .format(&Rfc3339)
                    .unwrap_or_default(),
            });
        }
    }
    found.sort_by_key(|l| std::cmp::Reverse(l.bytes));
    found
}

/// Moves folders to the Recycle Bin. Only paths that `find` still reports are accepted.
pub fn recycle(roots: &Roots, paths: &[String]) -> Result<()> {
    let found = find(roots);
    for path in paths {
        if !found.iter().any(|l| l.path == *path) {
            return Err(Error::UnknownTweak(path.clone()));
        }
    }
    move_to_bin(&paths.iter().map(PathBuf::from).collect::<Vec<_>>())
}

fn move_to_bin(paths: &[PathBuf]) -> Result<()> {
    if paths.is_empty() {
        return Ok(());
    }
    let mut list: Vec<u16> = Vec::new();
    for path in paths {
        list.extend(path.as_os_str().encode_wide().chain([0]));
    }
    list.push(0);
    // Windows asks first if something does not fit into the Recycle Bin.
    let flags = FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_WANTNUKEWARNING;
    let mut operation = SHFILEOPSTRUCTW {
        wFunc: FO_DELETE,
        pFrom: PCWSTR(list.as_ptr()),
        fFlags: flags.0 as u16,
        ..Default::default()
    };
    let code = unsafe { SHFileOperationW(&mut operation) };
    let left = paths.iter().filter(|p| p.exists()).count();
    if code != 0 || left > 0 {
        return Err(Error::Invalid(format!(
            "{left} of {} folders could not be moved to the Recycle Bin, probably because they are in use",
            paths.len()
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_names_generously() {
        let installed: HashSet<String> = [
            "Mozilla Firefox (x64 en-US)",
            "Notepad++",
            "Valve Corporation",
        ]
        .map(normalize)
        .into();
        for name in [
            "Mozilla",
            "Notepad++",
            "firefox",
            "Microsoft",
            "npm-cache",
            "AB",
        ] {
            assert!(is_known(name, &installed), "{name}");
        }
        assert!(!is_known("OldGame Studio", &installed));
    }

    #[test]
    fn recent_folders_are_not_suggested() {
        let dir = tempfile::tempdir().unwrap();
        let roots = Roots::test(dir.path());
        fs::create_dir_all(roots.local.join("OldGame Studio")).unwrap();
        fs::write(roots.local.join(r"OldGame Studio\save.dat"), "x").unwrap();
        assert!(find_among(&roots, &HashSet::new()).is_empty());
        let made_up = [roots.local.join("OldGame Studio").display().to_string()];
        assert!(recycle(&roots, &made_up).is_err());
        assert!(roots.local.join("OldGame Studio").exists());
    }
}
