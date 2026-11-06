//! Toolkit-neutral desktop view layer shared by the Slint (`crewdesk`) and Bevy
//! (`crewdesk-bevy`) shells: the controller, cell-run coalescing, palette and the
//! per-pane view model. Nothing here depends on a GUI toolkit.
pub mod controller;
pub mod grid;
pub mod palette;
pub mod panes;
#[cfg(test)]
pub mod sample;
