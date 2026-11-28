//! XML: a bounded reader, a deterministic writer, and typed attribute access.

pub(crate) mod attrs;
pub(crate) mod reader;
pub(crate) mod writer;

pub use reader::Limits;
