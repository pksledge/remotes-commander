//! rd_core — the connection core of a RustDesk-compatible remote desktop client,
//! as a plain library without UI, for embedding in other programs.
//!
//! What is in here (see MECHANICS.md for where each rule comes from):
//! - [`config`]: which ID/relay server and key to use (also read from an installed RustDesk)
//! - [`id`]: the rules for valid peer IDs
//! - [`peers`]: a small address book of known peers
//! - [`codec`]: RustDesk's TCP framing and session encryption
//! - [`messages`]: the rendezvous messages and their network encoding
//! - [`rendezvous`]: online check and reaching a peer through the relay
//! - [`session`]: connection state, failure reasons and a server reachability check

pub mod codec;
pub mod config;
pub mod files;
pub mod id;
pub mod messages;
pub mod options;
pub mod peers;
pub mod proto;
pub mod remote;
pub mod rendezvous;
pub mod session;
pub mod vpx;

pub use config::{Config, ServerAddr};
pub use id::{validate_id, IdError};
pub use peers::{AddressBook, Peer};
pub use rendezvous::{connect_peer, connect_relay, decode_addr, reach_peer, online_states, PeerHello, RelayLink};
pub use session::{probe_servers, ConnKind, Failure, ProbeResult, Session, State};
