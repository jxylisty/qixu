//! Shared Windows system-integration primitives for Qixu.
//!
//! This crate intentionally has zero dependency on Tauri, WebView2, React, or SQLite
//! so that both `qixu-launcher.exe` and `qixu-recovery.exe` remain small, standalone,
//! and resilient even if the main desktop application cannot start.

pub mod context_menu;
pub mod error;
pub mod ipc;
pub mod ledger;
pub mod path;
pub mod registry;
pub mod shortcut;
pub mod takeover;

pub use error::{CoreError, CoreResult};
