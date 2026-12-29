use std::fmt;

#[derive(Debug)]
pub enum DiskError {
    NotFound,
    AlreadyExists,
    NotADirectory,
    NoSpace,
    TooManyOpenFiles,
    PermissionDenied,
    BadFd,
    IsADirectory,
    InvalidArg,
    Io(std::io::Error),
}

impl fmt::Display for DiskError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DiskError::NotFound => write!(f, "entry not found"),
            DiskError::AlreadyExists => write!(f, "entry already exists"),
            DiskError::NotADirectory => write!(f, "not a directory"),
            DiskError::NoSpace => write!(f, "no space left"),
            DiskError::TooManyOpenFiles => write!(f, "too many open files"),
            DiskError::PermissionDenied => write!(f, "permission denied"),
            DiskError::BadFd => write!(f, "bad file descriptor"),
            DiskError::IsADirectory => write!(f, "is a directory"),
            DiskError::InvalidArg => write!(f, "invalid arguments"),
            DiskError::Io(e) => write!(f, "io error: {e}"),
        }
    }
}

impl std::error::Error for DiskError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            DiskError::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<std::io::Error> for DiskError {
    fn from(e: std::io::Error) -> DiskError {
        DiskError::Io(e)
    }
}
