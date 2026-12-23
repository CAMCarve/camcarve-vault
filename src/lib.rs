//! CAMCarve Vault — a standalone manager for Carvepath tool database files and the material database
//! beside them.
//!
//! The file is plain JSON: one database of cutter tools, their geometry, cutting data per
//! material and machine, and tool numbers per machine. Beside them a folder may hold
//! `materials.json`, the material database SolidCraft's routing keeps per user: the materials a
//! job can be cut from, with their categories, thicknesses, warnings and what each cuts like.
//! the Vault manages both and reports where they disagree. Carvepath (the SolidCraft plugin pair at
//! github.com/CAMCarve/Carvepath) reads and writes these files; this tool manages them without
//! SolidCraft, on its own or on a server, and compiles to a WASI component for the same.

pub mod coherence;
pub mod db;
pub mod ids;
pub mod links;
pub mod machines;
pub mod materials;
pub mod ops;
// The web UI server needs TCP sockets, which wasm32-wasip2 has no way to open; it is native-only.
#[cfg(not(target_arch = "wasm32"))]
pub mod server;
pub mod sqlite;
pub mod starter;
pub mod store;
pub mod vectric;
