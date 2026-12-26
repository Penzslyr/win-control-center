//! Reads and writes the parts of Windows that tweaks can change.

mod app;
pub(crate) mod registry;
pub(crate) mod service;
pub(crate) mod task;

use crate::model::{PlanState, State, Target, Value};
use crate::power;
use crate::{Error, Result};

/// Access to system state. Tests replace this with an in-memory version.
pub trait Backend {
    fn read(&self, target: &Target) -> Result<State>;
    /// Returns an optional note for the user when the change took effect only partly.
    fn write(&self, target: &Target, state: &State) -> Result<Option<String>>;
    /// Topmost registry key that writing to this target would create.
    fn missing_key(&self, target: &Target) -> Result<Option<String>>;
    /// Removes keys that we created, as long as they are empty.
    fn remove_created_key(&self, target: &Target, top: &str) -> Result<()>;
}

pub struct Windows;

impl Backend for Windows {
    fn read(&self, target: &Target) -> Result<State> {
        match target {
            Target::Registry {
                hive,
                key,
                name,
                view,
            } => registry::read(*hive, *view, key, name),
            Target::Service { name } => service::read(name),
            Target::Task { path } => task::read(path),
            Target::App { family } => app::read(family),
            Target::PowerPlan => {
                let scheme = power::active()?;
                Ok(State::present(Value::PowerPlan(PlanState {
                    scheme,
                    name: power::name(scheme),
                })))
            }
        }
    }

    fn write(&self, target: &Target, state: &State) -> Result<Option<String>> {
        match (target, &state.value) {
            (
                Target::Registry {
                    hive,
                    key,
                    name,
                    view,
                },
                None,
            ) => registry::delete(*hive, *view, key, name).map(|_| None),
            (
                Target::Registry {
                    hive,
                    key,
                    name,
                    view,
                },
                Some(Value::Registry(data)),
            ) => registry::write(*hive, *view, key, name, data).map(|_| None),
            (Target::Service { name }, Some(Value::Service(state))) => service::write(name, state),
            (Target::Task { path }, None) => task::delete(path).map(|_| None),
            (Target::Task { path }, Some(Value::Task(state))) => {
                task::write(path, state).map(|_| None)
            }
            (Target::PowerPlan, Some(Value::PowerPlan(plan))) => {
                power::activate(plan.scheme).map(|_| None)
            }
            (Target::App { family }, None) => app::remove(family).map(|_| None),
            (Target::App { family }, Some(Value::App(_))) => app::register(family).map(|_| None),
            _ => Err(Error::Invalid("value does not fit its target".into())),
        }
    }

    fn missing_key(&self, target: &Target) -> Result<Option<String>> {
        match target {
            Target::Registry {
                hive, key, view, ..
            } => registry::missing_key(*hive, *view, key),
            _ => Ok(None),
        }
    }

    fn remove_created_key(&self, target: &Target, top: &str) -> Result<()> {
        match target {
            Target::Registry {
                hive, key, view, ..
            } => registry::remove_empty(*hive, *view, key, top),
            _ => Ok(()),
        }
    }
}
