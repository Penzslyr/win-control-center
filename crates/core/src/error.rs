use serde::{Deserialize, Serialize};
use ts_rs::TS;

pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Windows denied access to {0}. It may be protected by the system.")]
    AccessDenied(String),
    #[error("Unknown item: {0}")]
    UnknownTweak(String),
    #[error("{0} is not supported on this version of Windows.")]
    Unsupported(String),
    #[error("No change record with ID {0} was found.")]
    UnknownJournal(uuid::Uuid),
    #[error("Invalid data: {0}")]
    Invalid(String),
    #[error("Could not {action}: {source}")]
    Io {
        action: String,
        source: std::io::Error,
    },
    #[error("Administrator approval was declined. Nothing was changed.")]
    Declined,
    #[error("{0}")]
    Deployment(String),
    #[error("{0}")]
    Unavailable(String),
    #[error("Windows error: {0}")]
    Windows(#[from] windows::core::Error),
}

impl Error {
    /// Wraps an I/O error, turning "access denied" into its own case.
    pub fn io(action: impl Into<String>, subject: &str, source: std::io::Error) -> Self {
        if source.kind() == std::io::ErrorKind::PermissionDenied {
            return Self::AccessDenied(subject.to_owned());
        }
        Self::Io {
            action: format!("{} {subject}", action.into()),
            source,
        }
    }

    pub fn code(&self) -> &'static str {
        match self {
            Self::AccessDenied(_) => "accessDenied",
            Self::UnknownTweak(_) => "unknownTweak",
            Self::Unsupported(_) => "unsupported",
            Self::UnknownJournal(_) => "unknownJournal",
            Self::Invalid(_) => "invalid",
            Self::Io { .. } => "io",
            Self::Declined => "uacDeclined",
            Self::Deployment(_) => "deployment",
            Self::Unavailable(_) => "unavailable",
            Self::Windows(_) => "windows",
        }
    }
}

/// Error shape shared by the helper protocol and the UI.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ApiError {
    pub code: String,
    pub message: String,
}

impl ApiError {
    pub fn new(code: &str, message: impl Into<String>) -> Self {
        Self {
            code: code.to_owned(),
            message: message.into(),
        }
    }
}

impl From<Error> for ApiError {
    fn from(error: Error) -> Self {
        Self::new(error.code(), error.to_string())
    }
}
