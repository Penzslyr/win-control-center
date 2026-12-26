//! Safety Engine: every change to Windows state goes through this crate.

pub mod catalog;
pub mod cleaner;
pub mod drives;
pub mod error;
pub mod gaming;
pub mod hardware;
pub mod identity;
pub mod leftovers;
pub mod model;
pub mod network;
pub mod paths;
pub mod pause;
pub mod ping;
pub mod power;
pub mod profile;
pub mod rescue;
pub mod safety;
pub mod settings;
pub mod startup;
pub mod storage;
pub mod system;
pub mod targets;
pub mod updates;

pub use error::{ApiError, Error, Result};
