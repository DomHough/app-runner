//! Platform-independent core of App Runner: data model, profiles,
//! launch command building, config storage and process management.
//! Kept free of any UI dependency so it can be unit-tested on its own.

pub mod config;
pub mod docker;
pub mod git;
pub mod host;
pub mod job;
pub mod launch;
pub mod model;
pub mod portmap;
pub mod ports;
pub mod shell;
pub mod process;
pub mod profiles;
