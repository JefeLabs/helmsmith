//! The frame the shell draws a full view in when its feature gives it cards
//! ([`crate::registry::FullViewCards`]): the header, the cards it opens on,
//! and the page an item's card opens. It names no feature: it knows a view
//! by its registered id, name and items alone.

pub mod ids;

/// A full view's frame.
pub struct FullViewFrame {}
