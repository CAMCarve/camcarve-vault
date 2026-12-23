//! The starters a new user works from: the materials, machines and tools SolidCraft makes on its own
//! first use. They are SolidCraft's files themselves (`starters/`, copied from
//! `crates/feature-routing/tests/data/starter-*.json`, where its tests hold them to what it
//! writes), so the two can't drift apart. To change one, change SolidCraft's and copy it here.
//!
//! The bits are on the generic GRBL router and the laser on the xTool D1 Pro, linked by id to both
//! the machine and the material. Feeds are for a hobby router (1.5 kW, 24,000 rpm spindle), from the
//! bit makers' chip loads (Amana, Freud, SpeTool) at or below the low end of their ranges, with
//! shallower passes and lower speeds for acrylic and aluminium, and drills at 8,000 rpm. They are
//! starting points: check them against the bit maker's figures and a cut in scrap before cutting
//! anything precious.

use crate::db::Library;

/// The starter tools, as SolidCraft writes them.
pub const TOOLS: &str = include_str!("../starters/tools.json");
/// The starter machines, as SolidCraft writes them.
pub const MACHINES: &str = include_str!("../starters/machines.json");
/// The starter materials, as SolidCraft writes them.
pub const MATERIALS: &str = include_str!("../starters/materials.json");

/// A new database with the starter tools.
pub fn starter() -> Library {
    Library::parse(TOOLS).expect("the built-in starter tools read")
}
