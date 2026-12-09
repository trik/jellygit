//! What jellygit is, apart from how it is drawn: the worker that does the git
//! work off the UI thread, the settings and session it keeps between runs, the
//! recent list, hidden refs, the file watcher, history search and the command
//! palette's commands.
//!
//! Nothing here depends on a UI toolkit, so the egui front end and the GPUI
//! one share it while the second is being built.

pub mod actions;
pub mod changes;
pub mod commands;
pub mod conflicts;
pub mod fill;
pub mod graph;
pub mod hidden;
pub mod owners;
pub mod present;
pub mod recent;
pub mod remote;
pub mod search;
pub mod session;
pub mod settings;
pub mod tokens;
pub mod tree;
pub mod watch;
pub mod worker;
