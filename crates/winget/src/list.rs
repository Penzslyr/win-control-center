//! App lists in the file format of `winget export`, so that either tool can read them.

use serde::{Deserialize, Serialize};
use ts_rs::TS;
use wcc_core::ApiError;

const SOURCE: &str = "winget";

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct File {
    #[serde(rename = "$schema", default)]
    schema: String,
    #[serde(default)]
    creation_date: String,
    sources: Vec<Source>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Source {
    packages: Vec<Package>,
    source_details: Details,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Package {
    package_identifier: String,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Details {
    name: String,
    #[serde(default)]
    identifier: String,
    #[serde(default)]
    argument: String,
    #[serde(default)]
    r#type: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct AppList {
    pub ids: Vec<String>,
    /// Apps from other sources, such as the Microsoft Store.
    pub other: u32,
}

pub fn write(ids: Vec<String>) -> Result<String, ApiError> {
    let now = time::OffsetDateTime::now_utc();
    let file = File {
        schema: "https://aka.ms/winget-packages.schema.2.0.json".into(),
        creation_date: now
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap_or_default(),
        sources: vec![Source {
            packages: ids
                .into_iter()
                .map(|package_identifier| Package { package_identifier })
                .collect(),
            source_details: Details {
                name: SOURCE.into(),
                identifier: "Microsoft.Winget.Source_8wekyb3d8bbwe".into(),
                argument: "https://cdn.winget.microsoft.com/cache".into(),
                r#type: "Microsoft.PreIndexed.Package".into(),
            },
        }],
    };
    serde_json::to_string_pretty(&file).map_err(|e| ApiError::new("winget", e.to_string()))
}

pub fn read(text: &str) -> Result<AppList, ApiError> {
    let file: File = serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|e| {
        let message = format!("This is not a list of apps from winget ({e}).");
        ApiError::new("winget", message)
    })?;
    let mut list = AppList::default();
    for source in file.sources {
        if source.source_details.name != SOURCE {
            list.other += source.packages.len() as u32;
            continue;
        }
        for package in source.packages {
            if !list.ids.contains(&package.package_identifier) {
                list.ids.push(package.package_identifier);
            }
        }
    }
    Ok(list)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_written_list_can_be_read_again() {
        let ids = vec!["Mozilla.Firefox".to_owned(), "7zip.7zip".to_owned()];
        let list = read(&write(ids.clone()).unwrap()).unwrap();
        assert_eq!(list, AppList { ids, other: 0 });
    }

    #[test]
    fn reads_files_made_by_winget() {
        let text = "\u{feff}".to_owned()
            + r#"{"$schema":"https://aka.ms/winget-packages.schema.2.0.json","CreationDate":"2026-01-01T00:00:00.000-00:00","Sources":[
            {"Packages":[{"PackageIdentifier":"A.A","Version":"1"},{"PackageIdentifier":"A.A"}],"SourceDetails":{"Argument":"x","Identifier":"y","Name":"winget","Type":"z"}},
            {"Packages":[{"PackageIdentifier":"9NBLGGH4NNS1"}],"SourceDetails":{"Argument":"x","Identifier":"y","Name":"msstore","Type":"z"}}],"WinGetVersion":"1.9"}"#;
        let list = read(&text).unwrap();
        assert_eq!((list.ids, list.other), (vec!["A.A".to_owned()], 1));
        assert!(read("{}").is_err() && read("no").is_err());
    }
}
