//! bko-mondo: brings back what a Mondo Rescue backup holds.  `unpack`
//! restores its files into a tree that bko-holt has made and mounted
//! (`load --through mount`), `check` reads a whole backup and writes
//! nothing.  The design, and why each rule is as it is:
//! docs/design/mondo-unpack.md.
//!
//! The modules come in three groups: the shared types, the readers (no
//! writes to a file system anywhere in them), and the target's side (no
//! knowledge of Mondo's formats).

#![cfg_attr(not(test), warn(clippy::unwrap_used, clippy::expect_used))]

// Shared: both sides use these.
pub mod codec;
pub mod entry;
/// holt's JSON reader and writer, shared as source (as rescue/ does).  Its
/// lints are holt's business.
#[allow(clippy::pedantic)]
#[path = "../../holt/src/json.rs"]
pub mod json;
pub mod links;
pub mod report;
pub mod set;
pub mod sha256;
pub mod source;

// The readers.
pub mod afio;
pub mod check;
pub mod child;
pub mod gzip;
pub mod lists;
pub mod md5;
pub mod media;
pub mod slices;
pub mod star;

/// From a backup's records to a layout for `bko-holt load`:
/// docs/design/mondo-layout.md.
pub mod layout;

// The target's side, and the command line.
pub mod acl;
pub mod cli;
pub mod ids;
pub mod meta;
pub mod progress;
pub mod render;
pub mod room;
pub mod sys;
pub mod target;
pub mod unpack;
pub mod write;
