//! The KIKI API: `Server::handle` answers every request. Transports (Tauri IPC, loopback HTTP) adapt to it.

pub mod api_error;
pub mod http;

mod atlassian;
mod atlassian_list;
mod clone;
mod controller;
mod documents;
mod epic;
mod groups;
mod guard;
mod guides;
mod open;
mod runs;
mod server;
mod tasks;
mod team;
mod templates;
mod usage;

#[cfg(test)]
mod core_test;
#[cfg(test)]
mod test_repos;

pub use controller::Controller;
pub use server::*;
pub use team::FolderPicker;
