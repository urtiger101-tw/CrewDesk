//! LAN transport for hub and client connections (r11). Shared contracts live in
//! `paths`, `proto` and `duplex`; `server`, `tls`, `devices`, `pairing`, `limits` and
//! `cli` belong to the hub side; `client` belongs to the client side.

pub mod cli;
pub mod client;
pub mod devices;
pub mod duplex;
pub mod limits;
pub mod pairing;
pub mod paths;
pub(crate) mod permissions;
pub mod proto;
pub mod server;
pub mod setup;
pub mod tls;
