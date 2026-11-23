//! Portable CrewDesk wire DTOs shared by the daemon, the hub and the GUI.
//! Holds no daemon state; I/O is limited to bounded frame helpers.
pub mod agent_session;
pub mod desktop_protocol;
pub mod image_preview;
pub mod layout;
pub mod subagent;
