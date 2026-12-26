//! Read-only view of what takes up space.

use crate::{Error, Result};
use serde::Serialize;
use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::fs::Metadata;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, PoisonError};
use ts_rs::TS;
use windows::core::HSTRING;
use windows::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives};

const WORKERS: usize = 6;
const MAX_ENTRIES: usize = 50;
const MAX_FILES: usize = 15;
const DRIVE_FIXED: u32 = 3;
/// Files that exist only in the cloud report a size but take up no space.
const CLOUD_ONLY: u32 = 0x0040_0000 | 0x1000;

#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct Drive {
    pub path: String,
    pub total: u64,
    pub free: u64,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SizedEntry {
    pub path: String,
    pub name: String,
    pub bytes: u64,
    pub is_folder: bool,
}

#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct FolderView {
    pub path: String,
    pub parent: Option<String>,
    pub total: u64,
    /// Largest first. Only the first entries are listed.
    pub entries: Vec<SizedEntry>,
    pub hidden: u32,
    /// Largest files at any depth.
    pub files: Vec<SizedEntry>,
    /// Folders that could not be opened, so their size is not included.
    pub unreadable: u32,
}

pub fn drives() -> Vec<Drive> {
    let mask = unsafe { GetLogicalDrives() };
    let letters = (0..26u8).filter(|i| mask & (1 << i) != 0);
    letters
        .filter_map(|i| {
            let path = format!("{}:\\", (b'A' + i) as char);
            let name = HSTRING::from(&path);
            let (mut total, mut free) = (0, 0);
            unsafe {
                if GetDriveTypeW(&name) != DRIVE_FIXED {
                    return None;
                }
                GetDiskFreeSpaceExW(&name, None, Some(&mut total), Some(&mut free)).ok()?;
            }
            Some(Drive { path, total, free })
        })
        .collect()
}

fn size_on_disk(meta: &Metadata) -> u64 {
    if meta.file_attributes() & CLOUD_ONLY != 0 {
        0
    } else {
        meta.len()
    }
}

#[derive(Default)]
struct Tally {
    bytes: u64,
    unreadable: u32,
    /// Smallest of the largest files on top.
    files: BinaryHeap<Reverse<(u64, PathBuf)>>,
}

impl Tally {
    fn file(&mut self, bytes: u64, path: impl FnOnce() -> PathBuf) {
        self.bytes += bytes;
        let is_larger = self.files.peek().is_none_or(|f| f.0 .0 < bytes);
        if bytes > 0 && (self.files.len() < MAX_FILES || is_larger) {
            self.files.push(Reverse((bytes, path())));
            if self.files.len() > MAX_FILES {
                self.files.pop();
            }
        }
    }

    fn merge(&mut self, other: Self) {
        let bytes = self.bytes + other.bytes;
        for Reverse((size, path)) in other.files {
            self.file(size, || path);
        }
        self.bytes = bytes;
        self.unreadable += other.unreadable;
    }
}

/// Folders still to be read, each with the index of the listed folder it counts towards.
struct Queue {
    folders: Vec<(usize, PathBuf)>,
    /// Workers that may still add folders.
    active: usize,
}

/// Reads folders from the shared queue until none are left. One huge folder is thereby
/// spread over all workers.
fn work(
    queue: &Mutex<Queue>,
    more: &Condvar,
    sizes: &[AtomicU64],
    is_cancelled: &(impl Fn() -> bool + Sync),
) -> Tally {
    let mut tally = Tally::default();
    let mut found = Vec::new();
    loop {
        let (owner, dir) = {
            let mut queue = queue.lock().unwrap_or_else(PoisonError::into_inner);
            loop {
                if is_cancelled() {
                    more.notify_all();
                    return tally;
                }
                if let Some(next) = queue.folders.pop() {
                    queue.active += 1;
                    break next;
                }
                if queue.active == 0 {
                    return tally;
                }
                queue = more.wait(queue).unwrap_or_else(PoisonError::into_inner);
            }
        };
        let before = tally.bytes;
        match std::fs::read_dir(&dir) {
            Ok(entries) => {
                for entry in entries.flatten() {
                    match entry.metadata() {
                        Ok(meta) if meta.is_dir() => found.push((owner, entry.path())),
                        Ok(meta) => tally.file(size_on_disk(&meta), || entry.path()),
                        Err(_) => {}
                    }
                }
            }
            Err(_) => tally.unreadable += 1,
        }
        sizes[owner].fetch_add(tally.bytes - before, Ordering::Relaxed);
        let mut queue = queue.lock().unwrap_or_else(PoisonError::into_inner);
        queue.folders.append(&mut found);
        queue.active -= 1;
        drop(queue);
        more.notify_all();
    }
}

fn entry(path: &Path, bytes: u64, is_folder: bool) -> SizedEntry {
    SizedEntry {
        path: path.display().to_string(),
        name: path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy()
            .into_owned(),
        bytes,
        is_folder,
    }
}

/// Measures everything inside a folder, without following links. Returns `None` when
/// cancelled.
pub fn analyze(
    folder: &Path,
    is_cancelled: impl Fn() -> bool + Sync,
) -> Result<Option<FolderView>> {
    if !folder.is_absolute() {
        return Err(Error::Invalid("the folder path is not complete".into()));
    }
    let name = folder.display().to_string();
    let list = std::fs::read_dir(folder).map_err(|e| Error::io("open", &name, e))?;
    let mut folders = Vec::new();
    let mut entries = Vec::new();
    let mut total = Tally::default();
    for item in list.flatten() {
        match item.metadata() {
            Ok(meta) if meta.is_dir() => folders.push(item.path()),
            Ok(meta) => {
                let bytes = size_on_disk(&meta);
                total.file(bytes, || item.path());
                entries.push(entry(&item.path(), bytes, false));
            }
            Err(_) => {}
        }
    }

    let counted: Vec<AtomicU64> = folders.iter().map(|_| AtomicU64::new(0)).collect();
    let queue = Mutex::new(Queue {
        folders: folders.iter().cloned().enumerate().collect(),
        active: 0,
    });
    let more = Condvar::new();
    std::thread::scope(|s| {
        let start = || s.spawn(|| work(&queue, &more, &counted, &is_cancelled));
        let workers: Vec<_> = (0..WORKERS).map(|_| start()).collect();
        for tally in workers.into_iter().filter_map(|w| w.join().ok()) {
            total.merge(tally);
        }
    });
    if is_cancelled() {
        return Ok(None);
    }
    for (path, bytes) in folders.iter().zip(counted) {
        entries.push(entry(path, bytes.into_inner(), true));
    }
    entries.sort_by_key(|e| Reverse(e.bytes));
    let hidden = entries.len().saturating_sub(MAX_ENTRIES) as u32;
    entries.truncate(MAX_ENTRIES);
    let mut files: Vec<_> = total
        .files
        .into_iter()
        .map(|Reverse((bytes, path))| entry(&path, bytes, false))
        .collect();
    files.sort_by_key(|e| Reverse(e.bytes));
    Ok(Some(FolderView {
        path: name,
        parent: folder.parent().map(|p| p.display().to_string()),
        total: total.bytes,
        entries,
        hidden,
        files,
        unreadable: total.unreadable,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adds_up_folders_and_finds_large_files() {
        let dir = tempfile::tempdir().unwrap();
        for (path, size) in [("a/x.bin", 300), ("a/b/y.bin", 500), ("c/z.bin", 100)] {
            let path = dir.path().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, vec![0; size]).unwrap();
        }
        std::fs::write(dir.path().join("top.bin"), vec![0; 200]).unwrap();
        let view = analyze(dir.path(), || false).unwrap().unwrap();
        assert_eq!((view.total, view.unreadable), (1100, 0));
        let names = |list: &[SizedEntry]| -> Vec<(String, u64)> {
            list.iter().map(|e| (e.name.clone(), e.bytes)).collect()
        };
        let own = |n: &str, b| (n.to_owned(), b);
        assert_eq!(
            names(&view.entries),
            [own("a", 800), own("top.bin", 200), own("c", 100)]
        );
        assert_eq!(
            names(&view.files)[..2],
            [own("y.bin", 500), own("x.bin", 300)]
        );
        assert!(analyze(dir.path(), || true).unwrap().is_none());
        assert!(analyze(Path::new("relative"), || false).is_err());
    }

    #[test]
    fn lists_the_system_drive() {
        let list = drives();
        assert!(list.iter().any(|d| d.path == "C:\\" && d.free < d.total));
    }
}
