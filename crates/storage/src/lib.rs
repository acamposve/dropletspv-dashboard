//! Local SQLite persistence for dropletspv-dashboard.
//!
//! The [`SqliteStorage`] adapter implements the domain [`Storage`] port. Cache
//! and history data are stored locally; tokens are never accepted by this crate.
//!
//! [`Storage`]: dropletspv_domain::Storage

mod config_codec;
mod migrations;
mod sqlite;

pub use sqlite::SqliteStorage;
