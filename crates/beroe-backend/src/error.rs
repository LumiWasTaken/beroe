use std::fmt;

pub type BackendResult<T> = Result<T, BackendError>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BackendError {
    LibraryUnavailable {
        library: String,
        reason: String,
    },
    NotInitialized {
        subsystem: &'static str,
    },
    InvalidParameter {
        detail: String,
    },
    NativeCallFailed {
        operation: &'static str,
        code: Option<i32>,
        message: String,
    },
    Io {
        message: String,
    },
    Unsupported {
        feature: &'static str,
    },
}

impl fmt::Display for BackendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::LibraryUnavailable { library, reason } => {
                write!(f, "native library '{library}' unavailable: {reason}")
            }
            Self::NotInitialized { subsystem } => {
                write!(f, "{subsystem} is not initialized")
            }
            Self::InvalidParameter { detail } => write!(f, "invalid parameter: {detail}"),
            Self::NativeCallFailed {
                operation,
                code: Some(code),
                message,
            } => write!(f, "{operation} failed (code {code}): {message}"),
            Self::NativeCallFailed {
                operation,
                code: None,
                message,
            } => write!(f, "{operation} failed: {message}"),
            Self::Io { message } => write!(f, "I/O error: {message}"),
            Self::Unsupported { feature } => {
                write!(f, "unsupported: {feature}")
            }
        }
    }
}

impl std::error::Error for BackendError {}
