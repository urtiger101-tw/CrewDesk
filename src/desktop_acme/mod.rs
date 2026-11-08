//! AcmeUI-Native desktop shell. The daemon owns PTYs, VT state and layout; this module
//! paints `crewdesk-grid` frames with AcmeUI and forwards input through `DesktopBackend`.
//! Modules: `app` (controller), `view` (frame -> view model), `paint` (text/shape
//! painting), `canvas` (chrome widgets + hit regions), `theme` (AcmeUI semantic tokens),
//! `grid` (cell runs), `palette`, `input` (key mapping), `selection`, `caret`.
#![allow(dead_code)] // Wired up incrementally while the Slint shell is still the default.

mod app;
mod canvas;
mod chrome;
mod caret;
mod geometry;
mod grid;
mod input;
mod model;
mod paint;
mod palette;
mod selection;
#[cfg(test)]
mod snapshot;
mod terminal;
mod theme;
mod view;
