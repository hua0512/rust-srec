use crate::{Error, Result};

/// A header that may have been readable only up to some element.
///
/// Encoders write damaged headers whose first part is fine, and a stream can
/// deliver a header in pieces. The parsers return this once the elements that
/// identify the stream are read, so that a caller can still use them.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub struct Partial<T> {
    /// What could be read. Elements after the error are absent, zero or false.
    pub value: T,
    /// Why reading stopped, or `None` when the header is complete.
    pub error: Option<Error>,
}

impl<T> Partial<T> {
    /// Fills the rest of `value` with `read_rest`, which may fail part way.
    #[inline]
    pub fn read(mut value: T, read_rest: impl FnOnce(&mut T) -> Result<()>) -> Self {
        let error = read_rest(&mut value).err();
        Self { value, error }
    }

    /// The same with another value made from this one.
    #[inline]
    pub fn map<U>(self, make: impl FnOnce(T) -> U) -> Partial<U> {
        Partial {
            value: make(self.value),
            error: self.error,
        }
    }

    /// The header if it is complete, or else the error.
    #[inline]
    pub fn complete(self) -> Result<T> {
        match self.error {
            None => Ok(self.value),
            Some(error) => Err(error),
        }
    }
}
