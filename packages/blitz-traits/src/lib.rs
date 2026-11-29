//! Types and traits to enable interoperability between the other Blitz crates without
//! circular or unnecessary dependencies.

pub mod node_id;
pub mod shell;

pub use node_id::NodeId;
pub use smol_str::SmolStr;
