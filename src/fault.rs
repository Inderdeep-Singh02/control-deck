//! Why something did not happen.

#[derive(Debug, Clone, PartialEq)]
pub enum Fault {
    /// Something the person holding the phone should read.
    Say(String),
    /// Something for the log.
    Other(String),
}

pub type Done<T = ()> = Result<T, Fault>;

pub fn say<T>(text: impl Into<String>) -> Done<T> {
    Err(Fault::Say(text.into()))
}
