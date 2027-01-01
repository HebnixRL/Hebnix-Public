//! Shared description of the one-time Steam setup the "Launch without EAC"
//! tickbox needs for a non-Steam shortcut.

/// A hint shown next to the tickbox: the instructions plus the values the
/// user has to put into the shortcut's Steam Properties.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoEacSetup {
    pub message: &'static str,
    pub fields: Vec<(String, String)>,
}
