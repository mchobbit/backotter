//! bko-mondo: restores a Mondo Rescue backup, together with bko-holt.
//!
//! - `layout` works out from the backup's records how the disks were
//!   divided, as a layout for `bko-holt load`: docs/design/mondo-layout.md.
//! - `unpack` restores the files into the tree that bko-holt has then made
//!   and mounted (`load --through mount`): docs/design/mondo-unpack.md.
//! - `check` reads a whole backup and writes nothing.
//!
//! The readers know Mondo's formats and write to no file system.  The
//! target's side writes, and parses none of those formats.  `unpack` is
//! where the two meet.  `layout` writes its own file and nothing else.

#![cfg_attr(not(test), warn(clippy::unwrap_used, clippy::expect_used))]

// Shared.
pub mod entry;
/// holt's JSON reader and writer, shared as source (as rescue/ does).  Its
/// lints are holt's business.
#[allow(clippy::pedantic)]
#[path = "../../holt/src/json.rs"]
pub mod json;
pub mod links;
pub mod progress;
pub mod report;
pub mod set;
pub mod sys;

// The readers.
pub mod afio;
pub mod check;
pub mod child;
pub mod codec;
pub mod gzip;
pub mod lists;
pub mod md5;
pub mod media;
pub mod slices;
pub mod source;
pub mod star;

// The command `layout`, and the hash that only it needs.
pub mod layout;
pub mod sha256;

// The target's side.
pub mod acl;
pub mod ids;
pub mod meta;
pub mod target;
pub mod write;

// Where the two sides meet: the command line, `unpack` and its question
// whether there is room, and what is printed at the end.
pub mod cli;
pub mod render;
pub mod room;
pub mod unpack;
