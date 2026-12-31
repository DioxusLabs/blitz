#![cfg_attr(docsrs, feature(doc_cfg))]

//! Types and traits to enable interoperability between the other Blitz crates without
//! circular or unnecessary dependencies.

pub mod devtools;
pub mod events;
pub mod geometry;
pub mod navigation;
pub mod net;
pub mod node_id;
pub mod shell;
pub mod time;

pub use node_id::NodeId;
pub use smol_str::SmolStr;
