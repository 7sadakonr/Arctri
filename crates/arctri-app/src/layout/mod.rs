//! The window's grid and the tabs in it, ported from `src/renderer/features/layout`. Pure: no GPUI here.
mod model;
mod tree;

pub use model::*;
pub use tree::*;
pub mod dnd;
mod split;

pub use split::*;
pub mod blocks_store;
pub mod snapshot;
