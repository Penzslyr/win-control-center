use crate::model::{Baseline, ChangeSet, SCHEMA_VERSION};
use crate::{Error, Result};
use serde::{de::DeserializeOwned, Serialize};
use std::fs;
use std::io::{ErrorKind::NotFound, Write};
use std::path::{Path, PathBuf};
use uuid::Uuid;

/// Journal and baseline files for one scope.
pub struct Store {
    dir: PathBuf,
}

/// Replaces a file in one step, so a crash leaves either the old or the new version.
pub fn write_json(path: &Path, value: &impl Serialize) -> Result<()> {
    let label = path.display().to_string();
    let fail = |e| Error::io("save", &label, e);
    let bytes = serde_json::to_vec_pretty(value).map_err(|e| Error::Invalid(e.to_string()))?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(fail)?;
    }
    let temp = path.with_extension("tmp");
    let mut file = fs::File::create(&temp).map_err(fail)?;
    file.write_all(&bytes).map_err(fail)?;
    file.sync_all().map_err(fail)?;
    drop(file);
    fs::rename(&temp, path).map_err(fail)
}

pub(crate) fn read_json<T: DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    let label = path.display().to_string();
    let bytes = match fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == NotFound => return Ok(None),
        Err(e) => return Err(Error::io("read", &label, e)),
    };
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|e| Error::Invalid(format!("{label}: {e}")))
}

fn check_version(found: u32) -> Result<()> {
    if found == SCHEMA_VERSION {
        return Ok(());
    }
    Err(Error::Invalid(format!(
        "this record uses format {found}, but this version of the app supports {SCHEMA_VERSION}"
    )))
}

impl Store {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    fn journal_path(&self, id: Uuid) -> PathBuf {
        self.dir.join("journal").join(format!("{id}.json"))
    }

    fn baseline_path(&self) -> PathBuf {
        self.dir.join("baseline.json")
    }

    pub fn save(&self, change: &ChangeSet) -> Result<()> {
        write_json(&self.journal_path(change.id), change)
    }

    pub fn load(&self, id: Uuid) -> Result<ChangeSet> {
        let change: ChangeSet =
            read_json(&self.journal_path(id))?.ok_or(Error::UnknownJournal(id))?;
        check_version(change.schema_version)?;
        Ok(change)
    }

    /// All records, oldest first, plus a message for each file that cannot be read.
    pub fn list(&self) -> Result<(Vec<ChangeSet>, Vec<String>)> {
        let dir = self.dir.join("journal");
        let entries = match fs::read_dir(&dir) {
            Ok(e) => e,
            Err(e) if e.kind() == NotFound => return Ok(Default::default()),
            Err(e) => return Err(Error::io("read", &dir.display().to_string(), e)),
        };
        let (mut changes, mut unreadable) = (Vec::new(), Vec::new());
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().is_none_or(|e| e != "json") {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            let id = path.file_stem().and_then(|s| s.to_str()?.parse().ok());
            match id {
                Some(id) => match self.load(id) {
                    Ok(change) => changes.push(change),
                    Err(e) => unreadable.push(format!("{name}: {e}")),
                },
                None => unreadable.push(format!("{name}: unexpected file name")),
            }
        }
        // Version 7 IDs start with a timestamp, so they sort by creation time.
        changes.sort_by_key(|c| c.id);
        Ok((changes, unreadable))
    }

    pub fn baseline(&self) -> Result<Baseline> {
        let baseline: Baseline = read_json(&self.baseline_path())?.unwrap_or_default();
        check_version(baseline.schema_version)?;
        Ok(baseline)
    }

    pub fn save_baseline(&self, baseline: &Baseline) -> Result<()> {
        write_json(&self.baseline_path(), baseline)
    }
}
