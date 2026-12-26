//! Apps through the programming interface of Windows Package Manager. Its command line is
//! not used, because the output is meant for people: columns are cut off and translated.

#[rustfmt::skip]
mod bindings;
pub mod list;
pub mod queue;

use bindings::*;
use serde::{Deserialize, Serialize};
use std::time::Duration;
use ts_rs::TS;
use wcc_core::ApiError;
use windows::Win32::Foundation::{APPMODEL_ERROR_NO_PACKAGE, REGDB_E_CLASSNOTREG};
use windows::Win32::System::Com::{CoCreateInstance, CoIncrementMTAUsage, CLSCTX_LOCAL_SERVER};
use windows_core::{Interface, GUID, HRESULT, HSTRING};
use windows_future::{AsyncOperationProgressHandler, AsyncStatus, IAsyncOperationWithProgress};

const MANAGER: GUID = GUID::from_u128(0xC53A4F16_787E_42A4_B304_29EFFB4BF597);
const FIND_OPTIONS: GUID = GUID::from_u128(0x572DED96_9C60_4526_8F92_EE7D91D38C1A);
const COMPOSITE_OPTIONS: GUID = GUID::from_u128(0x526534B8_7E46_47C8_8416_B1685C327D37);
const INSTALL_OPTIONS: GUID = GUID::from_u128(0x1095F097_EB96_453B_B4E6_1613637F3B14);
const MATCH_FILTER: GUID = GUID::from_u128(0xD02C9DAF_99DC_429C_B503_4E504E4AB000);
const MAX_RESULTS: u32 = 30;
const ERROR_CANCELLED: HRESULT = HRESULT(0x8007_04C7_u32 as i32);

type Result<T> = std::result::Result<T, ApiError>;

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct App {
    pub id: String,
    pub name: String,
    pub installed: Option<String>,
    /// Newest version in the winget source, if the app is listed there.
    pub available: Option<String>,
    pub can_update: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum AppAction {
    Install,
    Update,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum AppStep {
    Waiting,
    Downloading,
    Installing,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, TS)]
#[ts(export)]
pub struct AppProgress {
    pub step: AppStep,
    /// Whole percent of the download.
    pub percent: u8,
}

fn failed(e: windows_core::Error) -> ApiError {
    if e.code() == REGDB_E_CLASSNOTREG {
        let message = "Windows Package Manager is not available. Install or update \"App Installer\" from the Microsoft Store.";
        return ApiError::new("wingetMissing", message);
    }
    // What Windows answers if it cannot find the description of the interface.
    if e.code() == APPMODEL_ERROR_NO_PACKAGE.to_hresult() {
        let message = "Microsoft.Management.Deployment.winmd is missing beside this app. Copy or install the app again.";
        return ApiError::new("wingetMissing", message);
    }
    ApiError::new(
        "winget",
        format!(
            "Windows Package Manager reported a problem: {}",
            e.message()
        ),
    )
}

fn other(message: impl Into<String>) -> ApiError {
    ApiError::new("winget", message)
}

fn create<T: Interface>(class: GUID) -> windows_core::Result<T> {
    unsafe { CoCreateInstance(&class, None, CLSCTX_LOCAL_SERVER) }
}

/// Opens the winget source together with the list of installed apps.
fn connect(behavior: CompositeSearchBehavior) -> Result<(PackageManager, PackageCatalog)> {
    let open = || {
        // Keeps COM available on whichever thread runs the command.
        unsafe { CoIncrementMTAUsage()? };
        let manager: PackageManager = create(MANAGER)?;
        let source =
            manager.GetPredefinedPackageCatalog(PredefinedPackageCatalog::OpenWindowsCatalog)?;
        let options: CreateCompositePackageCatalogOptions = create(COMPOSITE_OPTIONS)?;
        options.Catalogs()?.Append(&source)?;
        options.SetCompositeSearchBehavior(behavior)?;
        let result = manager.CreateCompositePackageCatalog(&options)?.Connect()?;
        Ok((manager, result))
    };
    let (manager, result) = open().map_err(failed)?;
    if result.Status().map_err(failed)? != ConnectResultStatus::Ok {
        return Err(other(
            "The list of apps could not be loaded. Check your internet connection.",
        ));
    }
    Ok((manager, result.PackageCatalog().map_err(failed)?))
}

fn find(catalog: &PackageCatalog, options: &FindPackagesOptions) -> Result<Vec<CatalogPackage>> {
    let result = catalog.FindPackages(options).map_err(failed)?;
    if result.Status().map_err(failed)? != FindPackagesResultStatus::Ok {
        return Err(other("Windows Package Manager could not search its list."));
    }
    let matches = result.Matches().map_err(failed)?;
    // Read by index: the winget process does not offer its lists as iterators.
    let size = matches.Size().map_err(failed)?;
    let packages = (0..size).map(|i| matches.GetAt(i)?.CatalogPackage());
    packages
        .collect::<windows_core::Result<_>>()
        .map_err(failed)
}

fn filter(
    field: PackageMatchField,
    option: PackageFieldMatchOption,
    value: &str,
) -> windows_core::Result<PackageMatchFilter> {
    let filter: PackageMatchFilter = create(MATCH_FILTER)?;
    filter.SetField(field)?;
    filter.SetOption(option)?;
    filter.SetValue(&HSTRING::from(value))?;
    Ok(filter)
}

fn describe(package: &CatalogPackage) -> windows_core::Result<App> {
    let version = |info: windows_core::Result<PackageVersionInfo>| {
        // A missing version is reported as an empty object.
        let text = info.ok()?.Version().ok()?.to_string();
        (!text.is_empty()).then_some(text)
    };
    Ok(App {
        id: package.Id()?.to_string(),
        name: package.Name()?.to_string(),
        installed: version(package.InstalledVersion()),
        available: version(package.DefaultInstallVersion()),
        can_update: package.IsUpdateAvailable()?,
    })
}

fn describe_all(packages: &[CatalogPackage]) -> Result<Vec<App>> {
    let mut apps = packages
        .iter()
        .map(describe)
        .collect::<windows_core::Result<Vec<_>>>()
        .map_err(failed)?;
    apps.sort_by_key(|a| a.name.to_lowercase());
    Ok(apps)
}

/// Every installed app, with the newest version where winget knows it.
pub fn installed() -> Result<Vec<App>> {
    let (_manager, catalog) = connect(CompositeSearchBehavior::LocalCatalogs)?;
    let options: FindPackagesOptions = create(FIND_OPTIONS).map_err(failed)?;
    describe_all(&find(&catalog, &options)?)
}

/// Apps in the winget source that match a name, best matches first.
pub fn search(text: &str) -> Result<Vec<App>> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(Vec::new());
    }
    let (_manager, catalog) = connect(CompositeSearchBehavior::RemotePackagesFromAllCatalogs)?;
    let options = || {
        let options: FindPackagesOptions = create(FIND_OPTIONS)?;
        let everywhere = PackageMatchField::CatalogDefault;
        let contains = PackageFieldMatchOption::ContainsCaseInsensitive;
        options
            .Selectors()?
            .Append(&filter(everywhere, contains, text)?)?;
        options.SetResultLimit(MAX_RESULTS)?;
        Ok(options)
    };
    let packages = find(&catalog, &options().map_err(failed)?)?;
    let apps = packages.iter().map(describe);
    apps.collect::<windows_core::Result<_>>().map_err(failed)
}

/// Installs or updates one app and waits for it. Returns whether a restart is needed.
/// The installer itself asks for administrator approval if it needs any.
pub fn run(
    id: &str,
    action: AppAction,
    on_progress: impl Fn(AppProgress) + Send + 'static,
    is_cancelled: impl Fn() -> bool,
) -> Result<bool> {
    let (manager, catalog) = connect(match action {
        AppAction::Update => CompositeSearchBehavior::LocalCatalogs,
        AppAction::Install => CompositeSearchBehavior::RemotePackagesFromAllCatalogs,
    })?;
    let options = || {
        let options: FindPackagesOptions = create(FIND_OPTIONS)?;
        let exact = PackageFieldMatchOption::EqualsCaseInsensitive;
        options
            .Filters()?
            .Append(&filter(PackageMatchField::Id, exact, id)?)?;
        Ok(options)
    };
    let packages = find(&catalog, &options().map_err(failed)?)?;
    // One app can be installed twice, for example for one user and for all users.
    let wanted = |p: &&CatalogPackage| p.IsUpdateAvailable().unwrap_or(false);
    let Some(package) = packages.iter().find(wanted).or(packages.first()) else {
        return Err(other(format!("{id} was not found in the winget source.")));
    };
    let start = || {
        let options: InstallOptions = create(INSTALL_OPTIONS)?;
        // The user agreed to the terms in the app before this was called.
        options.SetAcceptPackageAgreements(true)?;
        let operation = match action {
            AppAction::Install => manager.InstallPackageAsync(package, &options)?,
            AppAction::Update => manager.UpgradePackageAsync(package, &options)?,
        };
        operation.SetProgress(&AsyncOperationProgressHandler::new(move |_, progress| {
            on_progress(summarize(&progress));
            Ok(())
        }))?;
        Ok(operation)
    };
    let result = wait(&start().map_err(failed)?, is_cancelled)?;
    outcome(&result)
}

fn summarize(progress: &InstallProgress) -> AppProgress {
    AppProgress {
        step: match progress.State {
            PackageInstallProgressState::Queued => AppStep::Waiting,
            PackageInstallProgressState::Downloading => AppStep::Downloading,
            _ => AppStep::Installing,
        },
        percent: (progress.DownloadProgress.clamp(0.0, 1.0) * 100.0) as u8,
    }
}

fn wait(
    operation: &IAsyncOperationWithProgress<InstallResult, InstallProgress>,
    is_cancelled: impl Fn() -> bool,
) -> Result<InstallResult> {
    let mut was_cancelled = false;
    while operation.Status().map_err(failed)? == AsyncStatus::Started {
        if !was_cancelled && is_cancelled() {
            was_cancelled = true;
            operation.Cancel().map_err(failed)?;
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    if operation.Status().map_err(failed)? == AsyncStatus::Canceled {
        return Err(ApiError::new("cancelled", "Cancelled."));
    }
    operation.GetResults().map_err(failed)
}

fn outcome(result: &InstallResult) -> Result<bool> {
    let status = result.Status().map_err(failed)?;
    if status == InstallResultStatus::Ok {
        return result.RebootRequired().map_err(failed);
    }
    let code = result.ExtendedErrorCode().unwrap_or(HRESULT(0));
    let installer = result.InstallerErrorCode().unwrap_or(0);
    Err(explain(status, code, installer))
}

fn explain(status: InstallResultStatus, code: HRESULT, installer: u32) -> ApiError {
    const DECLINED: u32 = 1223;
    if code == ERROR_CANCELLED || installer == DECLINED {
        return ApiError::new("uacDeclined", "Administrator approval was declined.");
    }
    let what = match status {
        InstallResultStatus::BlockedByPolicy => "A policy on this PC blocks this.",
        InstallResultStatus::DownloadError => "The download failed.",
        InstallResultStatus::InstallError => "The installer reported an error.",
        InstallResultStatus::NoApplicableInstallers => "There is no installer for this PC.",
        InstallResultStatus::NoApplicableUpgrade => {
            "The new version uses another kind of installer. Update it from within the app or from its website."
        }
        _ => "Windows Package Manager could not finish.",
    };
    let detail = if installer != 0 {
        format!(" (installer code {installer})")
    } else if code.is_err() {
        format!(" (0x{:08X})", code.0)
    } else {
        String::new()
    };
    other(format!("{what}{detail}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explains_why_an_install_failed() {
        let declined = explain(InstallResultStatus::InstallError, ERROR_CANCELLED, 0);
        assert_eq!(declined.code, "uacDeclined");
        let failed = explain(InstallResultStatus::InstallError, HRESULT(0), 1603);
        assert!(failed.message.ends_with("(installer code 1603)"));
        let offline = explain(
            InstallResultStatus::DownloadError,
            HRESULT(0x8007_2EE7_u32 as i32),
            0,
        );
        assert_eq!(offline.message, "The download failed. (0x80072EE7)");
    }

    #[test]
    fn progress_stays_within_bounds() {
        let at = |state, download| {
            summarize(&InstallProgress {
                State: state,
                BytesDownloaded: 0,
                BytesRequired: 0,
                DownloadProgress: download,
                InstallationProgress: 0.0,
            })
        };
        let half = at(PackageInstallProgressState::Downloading, 0.5);
        assert_eq!((half.step, half.percent), (AppStep::Downloading, 50));
        let odd = at(PackageInstallProgressState::PostInstall, f64::NAN);
        assert_eq!((odd.step, odd.percent), (AppStep::Installing, 0));
    }
}
