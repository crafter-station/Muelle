#![allow(dead_code)]
// Vendored from the standalone island app; keep its own idioms and error
// handling instead of rewriting 160 files for Muelle's strict clippy lints.
#![allow(clippy::all, clippy::expect_used, clippy::unwrap_used)]

pub use island_bar::{IslandBar, ui_thread};

#[macro_use]
pub mod i18n;
pub mod ai;
pub mod app;
pub mod autostart;
pub mod config;
pub mod controls;
pub mod dates;
pub mod events;
pub mod island_bar;
pub mod kept;
pub mod launch;
pub mod layout;
pub mod log;
pub mod monitors;
pub mod music;
pub mod net;
pub mod notes;
pub mod notifications;
pub mod panels;
pub mod popups;
pub mod presence;
pub mod render;
pub mod screentime;
pub mod settings;
pub mod shelf;
pub mod shell;
pub mod support;
pub mod todo;
pub mod tools;
pub mod ui;
pub mod wallpaper;
pub mod window;
pub mod winver;
