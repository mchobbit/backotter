//! bko-rescue: BackOtter's restore program for the rescue stick.  One
//! Whiptail-style 80x24 program on all seven rescue platforms, with its own
//! small terminal layer and no crates (docs/design/rescue-tui.md).
//!
//! `app` is the restore, screen by screen.  It asks through the `Ui` trait
//! (`ui`), which the full screen (`widgets`, on `screen` and `term`), plain
//! mode (`plain`) and bko-rescue-gui's pipe (`pipe`) each implement.

// First: its macros stand in for std's in every module after it.
#[macro_use]
pub mod print;

/// holt's JSON reader and writer, shared as source (D2).
#[path = "../../holt/src/json.rs"]
pub mod json;
pub mod app;
pub mod bip39;
pub mod demo;
pub mod pipe;
pub mod plain;
pub mod screen;
pub mod secret;
pub mod spike;
pub mod term;
#[doc(hidden)]
pub mod testkit;
pub mod text;
pub mod ui;
pub mod widgets;
