//! What the profile mappings ([`super::flex`], [`super::erasure`]) share. They return documents;
//! the envelope around them is the event catalogue's ([`crate::events`]).

use std::fmt;

/// Why a message or document does not map: the field and what is wrong with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    /// The field, such as `isps[2].power`, `dataschema` or `data`.
    pub field: String,
    /// What is wrong, as a sentence.
    pub message: String,
}

impl Error {
    pub(crate) fn new(field: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            field: field.into(),
            message: message.into(),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.field, self.message)
    }
}

impl std::error::Error for Error {}

pub(crate) type Result<T> = std::result::Result<T, Error>;
