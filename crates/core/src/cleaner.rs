//! Deletes caches and temporary files. This cannot be undone, so the folders are fixed
//! here, and anything recent or in use is left alone.

use crate::model::Scope;
use crate::paths;
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use std::fs::{self, DirEntry, Metadata};
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use ts_rs::TS;
use windows::core::PCWSTR;
use windows::Win32::UI::Shell::*;

const WEEK: Duration = Duration::from_secs(7 * 24 * 60 * 60);
const RECYCLE_BIN: &str = "recycleBin";

/// Base folders. Tests point these at a scratch folder.
pub struct Roots {
    pub local: PathBuf,
    pub roaming: PathBuf,
    pub program_data: PathBuf,
    pub windows: PathBuf,
    is_real: bool,
}

impl Roots {
    pub fn real() -> Result<Self> {
        // Debug builds only: lets tests of the running app leave the real files alone.
        if cfg!(debug_assertions) {
            if let Some(dir) = std::env::var_os("WCC_TEST_ROOTS") {
                return Ok(Self::test(Path::new(&dir)));
            }
        }
        Ok(Self {
            local: paths::known(&FOLDERID_LocalAppData)?,
            roaming: paths::known(&FOLDERID_RoamingAppData)?,
            program_data: paths::known(&FOLDERID_ProgramData)?,
            windows: paths::known(&FOLDERID_Windows)?,
            is_real: true,
        })
    }

    pub fn test(dir: &Path) -> Self {
        Self {
            local: dir.join("Local"),
            roaming: dir.join("Roaming"),
            program_data: dir.join("ProgramData"),
            windows: dir.join("Windows"),
            is_real: false,
        }
    }
}

/// Everything directly inside `folders` is deleted, entry by entry.
struct Category {
    id: &'static str,
    scope: Scope,
    folders: Vec<PathBuf>,
    /// Entries with anything newer than this inside are kept.
    min_age: Duration,
    /// The program that owns the cache. It must not be running.
    owner: Option<&'static str>,
    suggested: bool,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct CleanItem {
    pub id: String,
    pub scope: Scope,
    /// `None` if only an administrator can look inside.
    pub bytes: Option<u64>,
    pub files: u32,
    /// Closing this program first is necessary.
    pub blocked: bool,
    pub suggested: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CleanReport {
    pub freed: u64,
    pub files: u32,
    /// Entries that were in use or could not be deleted.
    pub skipped: u32,
}

const CHROMIUM_CACHES: [&str; 5] = [
    "Cache",
    "Code Cache",
    "GPUCache",
    "DawnGraphiteCache",
    "DawnWebGPUCache",
];

/// Cache folders of all profiles. Cookies, history and passwords live elsewhere.
fn chromium(data: &[PathBuf]) -> Vec<PathBuf> {
    let mut folders = Vec::new();
    for dir in data {
        for profile in subfolders(dir).into_iter().chain([dir.clone()]) {
            folders.extend(CHROMIUM_CACHES.map(|c| profile.join(c)));
        }
    }
    folders
}

fn subfolders(dir: &Path) -> Vec<PathBuf> {
    let entries = fs::read_dir(dir).into_iter().flatten().flatten();
    entries
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.path())
        .collect()
}

fn categories(roots: &Roots) -> Vec<Category> {
    let Roots {
        local,
        roaming,
        program_data,
        windows,
        ..
    } = roots;
    let item = |id, scope, folders| Category {
        id,
        scope,
        folders,
        min_age: Duration::ZERO,
        owner: None,
        suggested: true,
    };
    let browser = |id, owner, folders| Category {
        owner: Some(owner),
        suggested: false,
        ..item(id, Scope::User, folders)
    };
    let opera = |name: &str| {
        let folder = Path::new("Opera Software").join(name);
        chromium(&[local.join(&folder), roaming.join(&folder)])
    };
    let firefox = subfolders(&local.join(r"Mozilla\Firefox\Profiles"))
        .into_iter()
        .flat_map(|p| [p.join("cache2"), p.join("startupCache")])
        .collect();
    let wer = program_data.join(r"Microsoft\Windows\WER");
    vec![
        Category {
            min_age: WEEK,
            ..item("userTemp", Scope::User, vec![local.join("Temp")])
        },
        item(
            "shaderCache",
            Scope::User,
            [
                "D3DSCache",
                r"AMD\DxCache",
                r"AMD\DxcCache",
                r"AMD\VkCache",
                r"AMD\GLCache",
                r"NVIDIA\DXCache",
                r"NVIDIA\GLCache",
                r"Intel\ShaderCache",
            ]
            .map(|c| local.join(c))
            .to_vec(),
        ),
        item("crashDumps", Scope::User, vec![local.join("CrashDumps")]),
        browser(
            "chrome",
            "chrome.exe",
            chromium(&[local.join(r"Google\Chrome\User Data")]),
        ),
        browser(
            "edge",
            "msedge.exe",
            chromium(&[local.join(r"Microsoft\Edge\User Data")]),
        ),
        browser(
            "brave",
            "brave.exe",
            chromium(&[local.join(r"BraveSoftware\Brave-Browser\User Data")]),
        ),
        browser(
            "vivaldi",
            "vivaldi.exe",
            chromium(&[local.join(r"Vivaldi\User Data")]),
        ),
        browser("opera", "opera.exe", opera("Opera Stable")),
        browser("operaGx", "opera.exe", opera("Opera GX Stable")),
        browser("firefox", "firefox.exe", firefox),
        Category {
            suggested: false,
            ..item(RECYCLE_BIN, Scope::User, Vec::new())
        },
        Category {
            min_age: WEEK,
            ..item("windowsTemp", Scope::Machine, vec![windows.join("Temp")])
        },
        Category {
            min_age: WEEK,
            ..item(
                "windowsUpdate",
                Scope::Machine,
                vec![windows.join(r"SoftwareDistribution\Download")],
            )
        },
        item(
            "errorReports",
            Scope::Machine,
            vec![wer.join("ReportArchive"), wer.join("ReportQueue")],
        ),
        Category {
            suggested: false,
            ..item("minidumps", Scope::Machine, vec![windows.join("Minidump")])
        },
    ]
}

/// Sizes of what `clean` would delete now. Categories without anything are left out.
pub fn scan(roots: &Roots) -> Vec<CleanItem> {
    let running = running();
    let categories = categories(roots);
    let items: Vec<_> = std::thread::scope(|s| {
        let tasks: Vec<_> = categories
            .iter()
            .map(|c| s.spawn(|| scan_one(roots, c, &running)))
            .collect();
        tasks.into_iter().filter_map(|t| t.join().ok()).collect()
    });
    items.into_iter().flatten().collect()
}

fn scan_one(roots: &Roots, category: &Category, running: &[String]) -> Option<CleanItem> {
    let mut item = CleanItem {
        id: category.id.to_owned(),
        scope: category.scope,
        bytes: Some(0),
        files: 0,
        blocked: is_blocked(category, running),
        suggested: category.suggested,
    };
    if category.id == RECYCLE_BIN {
        let (bytes, files) = recycle_bin(roots)?;
        item.bytes = Some(bytes);
        item.files = files;
        return (files > 0).then_some(item);
    }
    for folder in &category.folders {
        match entries(folder) {
            Ok(entries) => {
                for entry in entries {
                    if let Some(found) = old_enough(&entry, category.min_age) {
                        item.bytes = item.bytes.map(|b| b + found.bytes);
                        item.files += found.files;
                    }
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => item.bytes = None,
            Err(_) => {}
        }
    }
    (item.files > 0 || item.bytes.is_none()).then_some(item)
}

/// Deletes the given categories. Unknown IDs and those of another scope are refused
/// before anything is deleted.
pub fn clean(roots: &Roots, scope: Scope, ids: &[String]) -> Result<CleanReport> {
    let all = categories(roots);
    let mut chosen = Vec::new();
    for id in ids {
        let known = all.iter().find(|c| c.id == *id && c.scope == scope);
        chosen.push(known.ok_or_else(|| Error::UnknownTweak(id.clone()))?);
    }
    let running = running();
    let mut report = CleanReport::default();
    for category in chosen {
        if is_blocked(category, &running) {
            report.skipped += 1;
            continue;
        }
        if category.id == RECYCLE_BIN {
            let (bytes, files) = recycle_bin(roots).unwrap_or_default();
            unsafe {
                SHEmptyRecycleBinW(
                    None,
                    PCWSTR::null(),
                    SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND,
                )?;
            }
            report.freed += bytes;
            report.files += files;
            continue;
        }
        for folder in &category.folders {
            for entry in entries(folder).into_iter().flatten() {
                let Some(found) = old_enough(&entry, category.min_age) else {
                    continue;
                };
                if delete(&entry.path()) {
                    report.freed += found.bytes;
                    report.files += found.files;
                } else {
                    report.skipped += 1;
                }
            }
        }
    }
    Ok(report)
}

/// Lists a folder, unless it is a link: that could lead an elevated process elsewhere.
fn entries(folder: &Path) -> std::io::Result<Vec<DirEntry>> {
    if fs::symlink_metadata(folder)?.file_type().is_symlink() {
        return Ok(Vec::new());
    }
    Ok(fs::read_dir(folder)?.flatten().collect())
}

/// Whether a program has a file in here open, or runs from it. Nothing is modified: the
/// files are only opened for exclusive use, which Windows refuses if they are in use.
fn in_use(path: &Path) -> bool {
    const SHARING_VIOLATION: i32 = 32;
    const LOCK_VIOLATION: i32 = 33;
    let mut pending = vec![path.to_owned()];
    while let Some(path) = pending.pop() {
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.is_dir() {
            let entries = fs::read_dir(&path).into_iter().flatten().flatten();
            pending.extend(entries.map(|e| e.path()));
        } else if meta.is_file() {
            let attempt = fs::OpenOptions::new().write(true).share_mode(0).open(&path);
            let code = attempt.err().and_then(|e| e.raw_os_error());
            if matches!(code, Some(SHARING_VIOLATION | LOCK_VIOLATION)) {
                return true;
            }
        }
    }
    false
}

/// Deletes an entry completely or leaves it as it is. Renaming it first covers folders
/// that a program works in without having a file open.
fn delete(path: &Path) -> bool {
    if in_use(path) {
        return false;
    }
    let Some(name) = path.file_name() else {
        return false;
    };
    let mut marked = name.to_owned();
    marked.push(format!(".{}.removing", uuid::Uuid::new_v4().simple()));
    let marked = path.with_file_name(marked);
    if fs::rename(path, &marked).is_err() {
        return false;
    }
    // Neither call follows links; a link itself is removed, not what it points to.
    let is_dir = fs::symlink_metadata(&marked).is_ok_and(|m| m.is_dir());
    if is_dir {
        fs::remove_dir_all(&marked).is_ok()
    } else {
        fs::remove_file(&marked)
            .or_else(|_| fs::remove_dir(&marked))
            .is_ok()
    }
}

#[derive(Default)]
pub(crate) struct Measured {
    pub bytes: u64,
    pub files: u32,
    pub newest: Option<SystemTime>,
    pub unreadable: bool,
}

impl Measured {
    fn see(&mut self, meta: &Metadata) {
        // Unpacked files can carry an old date, but they were still created recently.
        for time in [meta.modified(), meta.created()].into_iter().flatten() {
            self.newest = self.newest.max(Some(time));
        }
    }
}

/// Adds up a file or a folder without following links.
pub(crate) fn measure(path: &Path, meta: &Metadata) -> Measured {
    let mut total = Measured::default();
    total.see(meta);
    if !meta.is_dir() {
        total.bytes = meta.len();
        total.files = 1;
        return total;
    }
    let mut pending = vec![path.to_owned()];
    while let Some(dir) = pending.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            total.unreadable = true;
            continue;
        };
        for entry in entries.flatten() {
            let Ok(meta) = entry.metadata() else {
                total.unreadable = true;
                continue;
            };
            total.see(&meta);
            if meta.is_dir() {
                pending.push(entry.path());
            } else {
                total.bytes += meta.len();
                total.files += 1;
            }
        }
    }
    total
}

/// Size of an entry that may be deleted, or `None` if it is too new or partly unreadable.
fn old_enough(entry: &DirEntry, min_age: Duration) -> Option<Measured> {
    let found = measure(&entry.path(), &entry.metadata().ok()?);
    let is_old = min_age.is_zero()
        || found.newest.is_some_and(|t| {
            SystemTime::now()
                .duration_since(t)
                .is_ok_and(|age| age > min_age)
        });
    (is_old && !found.unreadable).then_some(found)
}

fn is_blocked(category: &Category, running: &[String]) -> bool {
    category
        .owner
        .is_some_and(|o| running.iter().any(|r| r.eq_ignore_ascii_case(o)))
}

fn recycle_bin(roots: &Roots) -> Option<(u64, u32)> {
    if !roots.is_real {
        return None;
    }
    let mut info = SHQUERYRBINFO {
        cbSize: size_of::<SHQUERYRBINFO>() as u32,
        ..Default::default()
    };
    unsafe { SHQueryRecycleBinW(PCWSTR::null(), &mut info) }.ok()?;
    Some((info.i64Size as u64, info.i64NumItems as u32))
}

/// File names of all running programs.
pub(crate) fn running() -> Vec<String> {
    let all = crate::system::processes().into_iter();
    all.map(|(_, name)| name).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(path: PathBuf, size: usize, days: u64) -> PathBuf {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, vec![0; size]).unwrap();
        age(&path, days);
        path
    }

    /// Sets both the created and the modified date, also of folders.
    fn age(path: &Path, days: u64) {
        use std::os::windows::fs::FileTimesExt;
        const FOLDER_ACCESS: u32 = 0x0200_0000;
        let then = SystemTime::now() - Duration::from_secs(days * 24 * 60 * 60);
        let file = fs::OpenOptions::new()
            .write(true)
            .custom_flags(FOLDER_ACCESS)
            .open(path)
            .unwrap();
        let times = fs::FileTimes::new().set_modified(then).set_created(then);
        file.set_times(times).unwrap();
    }

    fn run(roots: &Roots, id: &str) -> CleanReport {
        clean(roots, Scope::User, &[id.to_owned()]).unwrap()
    }

    #[test]
    fn keeps_recent_and_open_temporary_files() {
        let dir = tempfile::tempdir().unwrap();
        let roots = Roots::test(dir.path());
        let temp = roots.local.join("Temp");
        let old = put(temp.join("old.tmp"), 10, 8);
        let new = put(temp.join("new.tmp"), 10, 1);
        // One recent file keeps the whole folder, because a program may still need it.
        let mixed = put(temp.join(r"mixed\old.txt"), 10, 30);
        put(temp.join(r"mixed\new.txt"), 10, 0);
        let gone = put(temp.join(r"gone\deep\old.txt"), 10, 30);
        for d in ["gone\\deep", "gone"] {
            age(&temp.join(d), 30);
        }
        let used = put(temp.join(r"used\open.txt"), 10, 30);
        age(&temp.join("used"), 30);
        let handle = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&used)
            .unwrap();

        let found = scan(&roots);
        let item = found.iter().find(|i| i.id == "userTemp").unwrap();
        assert_eq!((item.bytes, item.files), (Some(30), 3));

        let report = run(&roots, "userTemp");
        assert_eq!((report.freed, report.files, report.skipped), (20, 2, 1));
        assert!(!old.exists() && !gone.exists() && !temp.join("gone").exists());
        assert!(new.exists() && mixed.exists() && used.exists());
        drop(handle);
        assert_eq!(run(&roots, "userTemp").files, 1);
    }

    #[test]
    fn keeps_folders_that_a_program_runs_from() {
        let dir = tempfile::tempdir().unwrap();
        let roots = Roots::test(dir.path());
        let folder = roots.local.join(r"Temp\app");
        let data = put(folder.join("data.txt"), 10, 30);
        let exe = folder.join("tool.exe");
        fs::copy(r"C:\Windows\System32\PING.EXE", &exe).unwrap();
        age(&exe, 30);
        age(&folder, 30);
        let mut tool = std::process::Command::new(&exe)
            .args(["-n", "30", "127.0.0.1"])
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let report = run(&roots, "userTemp");
        assert_eq!((report.files, report.skipped), (0, 1));
        assert!(data.exists() && exe.exists());
        tool.kill().unwrap();
        tool.wait().unwrap();
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(run(&roots, "userTemp").files, 2);
    }

    #[test]
    fn never_follows_links() {
        let dir = tempfile::tempdir().unwrap();
        let roots = Roots::test(dir.path());
        let precious = put(dir.path().join(r"precious\file.txt"), 10, 30);
        let cache = roots.local.join("D3DSCache");
        put(cache.join(r"a\real.bin"), 5, 0);
        let link = |at: &Path| {
            let made = std::process::Command::new("cmd")
                .args(["/d", "/c", "mklink", "/J"])
                .args([at, precious.parent().unwrap()])
                .output()
                .unwrap();
            assert!(made.status.success());
        };
        link(&cache.join("direct"));
        link(&cache.join(r"a\nested"));
        // The cache folder itself being a link must not work either.
        fs::create_dir_all(roots.local.join("AMD")).unwrap();
        link(&roots.local.join(r"AMD\DxCache"));

        run(&roots, "shaderCache");
        assert!(precious.exists());
        assert_eq!(fs::read_dir(&cache).unwrap().count(), 0);
    }

    #[test]
    fn browser_data_other_than_caches_stays() {
        let dir = tempfile::tempdir().unwrap();
        let roots = Roots::test(dir.path());
        let profile = roots.local.join(r"Vivaldi\User Data\Default");
        let cookies = put(profile.join(r"Network\Cookies"), 10, 0);
        let history = put(profile.join("History"), 10, 0);
        let cached = put(profile.join(r"Cache\Cache_Data\f_0001"), 10, 0);
        assert_eq!(run(&roots, "vivaldi").files, 1);
        assert!(cookies.exists() && history.exists() && !cached.exists());
    }

    #[test]
    fn refuses_unknown_and_foreign_categories() {
        let dir = tempfile::tempdir().unwrap();
        let roots = Roots::test(dir.path());
        let old = put(roots.local.join(r"Temp\old.tmp"), 1, 30);
        for id in ["windowsTemp", r"C:\"] {
            let ids = ["userTemp".to_owned(), id.to_owned()];
            assert!(clean(&roots, Scope::User, &ids).is_err());
        }
        assert!(old.exists());
    }

    #[test]
    fn sees_running_programs() {
        let own = std::env::current_exe().unwrap();
        let own = own.file_name().unwrap().to_string_lossy().into_owned();
        assert!(running().contains(&own));
    }
}
