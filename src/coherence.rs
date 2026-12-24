//! What the tool databases and the material database say to each other — the coherence report.
//!
//! The two files have one interface between them: a cutting row's material is a name, and the
//! material database answers names. SolidCraft's export looks each job's material up in the
//! database — the material's own names first, then the names of the material it cuts like, then
//! a row whose material is empty — and refuses a job a tool holds no cutting data for. A folder
//! the Vault is asked to keep coherent is a folder where those lookups find what they need.
//!
//! The report answers three questions about a folder (every tool database in it against its
//! `materials.json`):
//!
//! - how many tools and cutting rows each material serves — a row serves a material it is named
//!   after (any of its names, folded), and also every material that cuts like it, because the
//!   host's lookup reaches the lender's rows through `cuts_like`;
//! - cutting rows whose material is no database material's name and no lender's — no job picking
//!   a database material will ever find them;
//! - names in a tool database's top-level `materials` list with no entry in the database: a material
//!   SolidCraft Routing offers that nothing backs.
//!
//! A material no tool holds cutting data for is no disagreement between the files, only one that
//! isn't cut yet: its usage says 0, and the lists show that beside it. Nor is a material the
//! top-level list leaves out, since only SolidCraft Routing reads that list. A fresh starter set has both.
//!
//! A row whose material is empty is left alone: it serves any job.

use std::path::Path;

use serde::Serialize;

use crate::db::Library;
use crate::materials::{folded, Material, Materials};

/// How much of the folder one material serves.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Usage {
    pub id: String,
    pub name: String,
    /// Tools holding at least one cutting row for it.
    pub tools: usize,
    /// Cutting rows for it, across every tool.
    pub rows: usize,
}

/// A cutting row whose material is no database material's name, and no material it cuts like's.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct OrphanRow {
    /// The tool database's file name.
    pub db: String,
    pub tool: String,
    pub material: String,
}

/// One tool database's material list against the database's entries.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ListGap {
    /// The tool database's file name.
    pub db: String,
    /// List names the database holds no entry for — SolidCraft Routing offers them, nothing backs them.
    pub unknown: Vec<String>,
}

/// A folder's coherence: usage of every material, and where the two files disagree.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Coherence {
    /// The tool databases the report considered.
    pub dbs: usize,
    pub usage: Vec<Usage>,
    pub orphans: Vec<OrphanRow>,
    pub gaps: Vec<ListGap>,
}

impl Coherence {
    /// The gaps as warnings, in the voice `Library::warnings` speaks: things worth fixing that
    /// SolidCraft Routing itself accepts.
    pub fn warnings(&self) -> Vec<String> {
        let mut out = Vec::new();
        for o in &self.orphans {
            out.push(format!(
                "{} ({}): cutting data names '{}', which no database material holds — \
                 a job picking a database material will never find this row, and the export \
                 refuses a tool whose only rows are like these",
                o.tool, o.db, o.material
            ));
        }
        for g in &self.gaps {
            for n in &g.unknown {
                out.push(format!(
                    "{}: '{}' is in its material list but the database has no entry — SolidCraft Routing offers a material nothing backs",
                    g.db, n
                ));
            }
        }
        out
    }
}

/// The names a material's cutting data is looked up by, in the host's order: its own names, then
/// the names of the material it cuts like.
fn serving_names<'a>(db: &'a Materials, m: &'a Material) -> Vec<&'a str> {
    let mut names: Vec<&str> = m.names().collect();
    if let Some(like) = m.cuts_like.as_deref().and_then(|id| db.materials.iter().find(|x| x.id == id)) {
        names.extend(like.names());
    }
    names
}

/// Whether a cutting row's material serves `m`: one of its names, or one of the material it cuts
/// like's — compared as the host compares them, trimmed and lowercased on both sides. An empty
/// material serves every material and is left out.
///
/// A row linked by id (SolidCraft writes `material_id`) serves the material with that id and the
/// materials that cut like it, whatever its name says; an id the database doesn't hold falls back
/// to the name.
fn serves_row(db: &Materials, m: &Material, row: &crate::db::Cutting) -> bool {
    if let Some(id) = row.material_id.as_deref().filter(|id| db.materials.iter().any(|x| x.id == *id)) {
        return m.id == id || m.cuts_like.as_deref() == Some(id);
    }
    let r = folded(&row.material);
    !r.is_empty() && serving_names(db, m).iter().any(|n| folded(n) == r)
}

/// The report over every tool database of a folder against its material database. `dbs` pairs
/// each database's file name with its library.
pub fn report(dbs: &[(&str, &Library)], db: &Materials) -> Coherence {
    // Usage: per material, the tools and rows its serving names reach. A row is counted once per
    // material it serves (a lender's row counts for every material that cuts like it — the host's
    // lookup finds it for each).
    let mut usage: Vec<Usage> = Vec::new();
    for m in &db.materials {
        let mut tools = 0usize;
        let mut rows = 0usize;
        for (_, lib) in dbs {
            let row_count = lib.tools().map(|(_, t)| t.cutting.iter().filter(|c| serves_row(db, m, c)).count()).sum::<usize>();
            if row_count > 0 {
                tools += lib.tools().filter(|(_, t)| t.cutting.iter().any(|c| serves_row(db, m, c))).count();
            }
            rows += row_count;
        }
        usage.push(Usage { id: m.id.clone(), name: m.name.clone(), tools, rows });
    }

    // Orphans: rows whose material serves no material at all.
    let mut orphans = Vec::new();
    for (file, lib) in dbs {
        for (_, t) in lib.tools() {
            for c in &t.cutting {
                if c.material.trim().is_empty() && c.material_id.is_none() {
                    continue;
                }
                if !db.materials.iter().any(|m| serves_row(db, m, c)) {
                    orphans.push(OrphanRow { db: file.to_string(), tool: t.name.clone(), material: c.material.clone() });
                }
            }
        }
    }

    // List gaps: each database's material names against the database's entries, by any name.
    let mut gaps = Vec::new();
    for (file, lib) in dbs {
        let unknown: Vec<String> = lib.materials.iter().filter(|n| !db.materials.iter().any(|m| m.is_named(n))).cloned().collect();
        if !unknown.is_empty() {
            gaps.push(ListGap { db: file.to_string(), unknown });
        }
    }

    Coherence { dbs: dbs.len(), usage, orphans, gaps }
}

/// Every tool database of a folder — its non-hidden `*.json` files except the material database
/// itself — paired with its file name. A file that can't be read or isn't a tool database is
/// skipped, and what happened to it is reported, so one broken file never hides the rest.
pub fn scan_folder(dir: &Path, materials_file: &str) -> (Vec<(String, Library)>, Vec<String>) {
    let mut libs = Vec::new();
    let mut notes = Vec::new();
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) => return (libs, vec![format!("{} can't be read: {e}", dir.display())]),
    };
    let mut names: Vec<String> = entries
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| {
            !n.starts_with('.')
                && n.to_ascii_lowercase().ends_with(".json")
                && !n.eq_ignore_ascii_case(materials_file)
                && !n.eq_ignore_ascii_case(crate::machines::MACHINES_FILE)
        })
        .collect();
    names.sort();
    for name in names {
        let path = dir.join(&name);
        match std::fs::read_to_string(&path) {
            Ok(text) => match Library::parse(&text) {
                Ok(lib) => libs.push((name, lib)),
                Err(e) => notes.push(format!("{name} isn't a tool database ({e}) — left out of the report")),
            },
            Err(e) => notes.push(format!("{name} can't be read ({e}) — left out of the report")),
        }
    }
    (libs, notes)
}

/// The tools of `lib` that have cutting data or a number for the machine `id`, called `name`.
pub fn tools_on(lib: &Library, id: &str, name: &str) -> Vec<String> {
    let on = |machine: &str, machine_id: &Option<String>| crate::links::is_machine(machine, machine_id.as_deref(), id, name);
    lib.tools()
        .filter(|(_, t)| t.cutting.iter().any(|c| on(&c.machine, &c.machine_id)) || t.numbers.iter().any(|n| on(&n.machine, &n.machine_id)))
        .map(|(_, t)| t.name.clone())
        .collect()
}

/// Cutting rows across the libraries of the material `id` — linked by its id, or, without one,
/// naming any of `names` as the host compares them, trimmed and lowercased on both sides — per
/// database file name: what a deleted material still leaves behind in the folder's tool databases.
pub fn rows_naming(libs: &[(&str, &Library)], id: &str, names: &[String]) -> Vec<(String, usize)> {
    libs.iter()
        .map(|(file, lib)| {
            let n = lib.tools().map(|(_, t)| t.cutting.iter().filter(|c| crate::links::row_is(c, id, names)).count()).sum();
            (file.to_string(), n)
        })
        .filter(|(_, n)| *n > 0)
        .collect()
}
