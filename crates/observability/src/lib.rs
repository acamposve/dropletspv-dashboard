//! Structured logging and centralized secret redaction.
//!
//! The application configures logging once through [`init_logging`]. Other
//! crates may use [`redact`] for normalized error messages, but never configure
//! their own subscriber.

mod logging;
mod redaction;
mod writer;

pub use logging::init_logging;
pub use redaction::redact;
pub use writer::RedactingWriter;
