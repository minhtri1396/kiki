//! The plugins Settings can turn on, and the install into each AI tool whose CLI is on this computer.
//!
//! A plugin is either a GitHub repository (Diagram Design) or files this app ships (KIKI task).
//! Turning one on or off updates Cursor, Claude, Codex, and Gemini when that tool's CLI is installed.

mod builtin;
#[path = "catalog.rs"]
mod spec;
mod sync;

pub use spec::{catalog, find, Origin, Selection, Spec};
pub use sync::{
    install_missing, install_missing_machine, missing, missing_machine, sync, sync_machine, tool_title, Gap, Host,
    Machine, Scan,
};
