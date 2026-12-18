//! tooldb — a standalone manager for Carvepath tool database files.
//!
//! The file is plain JSON: one database of cutter tools, their geometry, cutting data per
//! material and machine, and tool numbers per machine. Carvepath (the SolidCraft plugin pair at
//! github.com/CAMCarve/Carvepath) reads and writes these files; this tool manages them without
//! SolidCraft, on its own or on a server, and compiles to a WASI component for the same.

pub mod db;
pub mod materials;
pub mod ops;
// The web UI server needs TCP sockets, which wasm32-wasip2 has no way to open; it is native-only.
#[cfg(not(target_arch = "wasm32"))]
pub mod server;
pub mod sqlite;
pub mod starter;
pub mod store;
pub mod vectric;
