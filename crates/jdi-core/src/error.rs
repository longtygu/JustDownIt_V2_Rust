use thiserror::Error;

pub type Result<T> = std::result::Result<T, CoreError>;

#[derive(Debug, Error)]
pub enum CoreError {
    #[error("invalid argument: {0}")]
    InvalidArgument(String),

    #[error("invalid enum discriminant {value} for {enum_name}")]
    InvalidEnumDiscriminant { enum_name: &'static str, value: i32 },

    #[error("not found: {0}")]
    NotFound(String),

    #[error("remote resource changed: {0}")]
    RemoteResourceChanged(String),

    #[error("insufficient disk space: required {required} bytes, available {available} bytes")]
    InsufficientDiskSpace { required: u64, available: u64 },

    #[error("http error (status {status:?}): {message}")]
    Http {
        status: Option<u16>,
        message: String,
    },

    #[error("storage error: {0}")]
    Storage(String),

    #[error("security error: {0}")]
    Security(String),

    #[error("io error: {0}")]
    Io(#[from] std::io::Error),

    #[error("serialization error: {0}")]
    Serialization(#[from] serde_json::Error),

    #[error("canceled")]
    Canceled,

    #[error("platform error: {0}")]
    Platform(String),

    #[error("internal error: {0}")]
    Internal(String),
}
