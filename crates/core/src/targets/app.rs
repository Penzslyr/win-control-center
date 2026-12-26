//! Store apps of the current user. Other accounts are never touched.

use crate::model::{AppPackage, State, Value};
use crate::{Error, Result};
use windows::core::HSTRING;
use windows::ApplicationModel::Package;
use windows::Management::Deployment::{DeploymentOptions, DeploymentResult, PackageManager};

/// An empty security ID stands for the current user.
fn installed(family: &str) -> Result<Option<Package>> {
    let packages = PackageManager::new()?
        .FindPackagesByUserSecurityIdPackageFamilyName(&HSTRING::new(), &HSTRING::from(family))?;
    for package in packages {
        if !package.IsFramework()? && !package.IsResourcePackage()? {
            return Ok(Some(package));
        }
    }
    Ok(None)
}

pub fn read(family: &str) -> Result<State> {
    Ok(match installed(family)? {
        Some(package) => State::present(Value::App(AppPackage {
            package: package.Id()?.FullName()?.to_string(),
        })),
        None => State::absent(),
    })
}

pub fn remove(family: &str) -> Result<()> {
    let Some(package) = installed(family)? else {
        return Ok(());
    };
    let name = package.Id()?.FullName()?;
    let result = PackageManager::new()?.RemovePackageAsync(&name)?.get()?;
    check(&result, "Windows could not remove the app")
}

/// Brings an app back from the copy that Windows keeps for preinstalled apps.
pub fn register(family: &str) -> Result<()> {
    let operation = PackageManager::new()?.RegisterPackageByFamilyNameAndOptionalPackagesAsync(
        &HSTRING::from(family),
        None,
        DeploymentOptions::None,
        None,
        None,
    )?;
    let failed = "Windows no longer has a copy of this app. Install it from the Microsoft Store";
    let result = operation
        .get()
        .map_err(|_| Error::Deployment(format!("{failed}.")))?;
    check(&result, failed)
}

fn check(result: &DeploymentResult, message: &str) -> Result<()> {
    let code = result.ExtendedErrorCode()?;
    if code.is_ok() {
        return Ok(());
    }
    let code = code.0;
    Err(Error::Deployment(format!(
        "{message} (error {code:#010X})."
    )))
}
