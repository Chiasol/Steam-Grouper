//! Steam 分组工具核心库（Rust 重写版）。

pub mod app;
pub mod appnames;
pub mod apply;
pub mod backups;
pub mod collection;
pub mod config;
pub mod config_io;
pub mod error;
pub mod family;
pub mod jobs;
pub mod llm;
pub mod metadata;
pub mod naming;
pub mod net;
pub mod ops;
pub mod overview;
pub mod paths;
pub mod planner;
pub mod prompts;
pub mod regroup;
pub mod scan;
pub mod security;
pub mod state;
pub mod steam;
pub mod steam_write;
pub mod store;
pub mod suggest;
pub mod undo;
pub mod util;

pub use error::SgError;
