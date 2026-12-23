//! The material database file format: the materials a job can be cut from, kept per user (one
//! file, [`MATERIALS_FILE`]) and picked by name. A material is found by its name or any of its
//! other names, in any case, so a design naming "Acrylic" or "Aluminum" finds the database's own.
//!
//! This mirrors, field for field and rule for rule, what SolidCraft's routing host reads and
//! writes (`solidcraft` repo, `crates/feature-routing/src/material.rs`, CAMCarve/routing-solidcraft):
//! the `materials.json` SolidCraft keeps per user in its data folder. A file written here opens
//! there unchanged. If the format changes, this is the file to change with it — hence the
//! deliberate duplication: this tool is standalone and does not, and must not, depend on the
//! routing tree.
//!
//! The cutting data stays with the tools ([crate::db::Cutting]), by material name. A material says
//! which other one it cuts like, for a tool that has data for that one only.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::db::Extra;

/// The database's file name in SolidCraft's per-user data folder.
pub const MATERIALS_FILE: &str = "materials.json";
/// The format version written.
pub const MATERIALS_VERSION: u32 = 1;
/// The most materials the database keeps.
pub const MAX_MATERIALS: usize = 1_000;

const MAX_NAME: usize = 64;
const MAX_OTHER_NAMES: usize = 32;
const MAX_THICKNESSES: usize = 64;
/// The thickest sheet, mm.
const MAX_THICKNESS: f64 = 1_000.0;
const MAX_NOTES: usize = 4_000;

/// What a material is made of, for the list's groups.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MaterialCategory {
    Wood,
    Plastic,
    Metal,
    Foam,
    Composite,
    #[default]
    Other,
}

/// Whether a laser may cut it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LaserUse {
    /// Not known: check with its maker first.
    #[default]
    Unknown,
    Yes,
    No,
}

/// One material.
#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct Material {
    /// Stable id: `cuts_like` refers to it.
    pub id: String,
    pub name: String,
    pub category: MaterialCategory,
    /// Other names that find it ("Plexiglass" for cast acrylic).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub other_names: Vec<String>,
    /// Common sheet thicknesses, mm.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub thicknesses: Vec<f64>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub notes: String,
    /// A hazard to show when it is picked.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub warning: String,
    pub laser: LaserUse,
    /// The id of the material whose cutting data serves when a tool has none for this one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cuts_like: Option<String>,
    /// Fields this version of the Vault doesn't know (written by a newer SolidCraft), kept as they
    /// were so a save here never drops them.
    #[serde(flatten)]
    pub extra: Extra,
}

impl Material {
    /// Its name, then its other names.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.name.as_str()).chain(self.other_names.iter().map(String::as_str))
    }
    /// Whether `name` is its name or one of its other names, in any case.
    pub fn is_named(&self, name: &str) -> bool {
        let name = folded(name);
        self.names().any(|n| folded(n) == name)
    }
}

/// A name as the host compares it: trimmed and lowercased, both sides.
pub fn folded(name: &str) -> String {
    name.trim().to_lowercase()
}

/// The database.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct Materials {
    pub version: u32,
    pub materials: Vec<Material>,
    /// Fields this version of the Vault doesn't know (written by a newer SolidCraft), kept as they
    /// were so a save here never drops them.
    #[serde(flatten)]
    pub extra: Extra,
}

impl Default for Materials {
    fn default() -> Self {
        Materials { version: MATERIALS_VERSION, materials: Vec::new(), extra: Extra::new() }
    }
}

impl Materials {
    /// Read and check a database file; the version is normalized to what the Vault writes. A file
    /// from a newer format version is refused, not mangled. Unlike a tool database, an empty file
    /// is a broken one, not an empty database: a database with no materials is made, never read.
    pub fn parse(text: &str) -> Result<Materials, String> {
        let db: Materials = serde_json::from_str(text).map_err(|e| format!("the material database can't be read: {e}"))?;
        if db.version > MATERIALS_VERSION {
            return Err(format!("the material database is format {}, newer than this tool reads ({MATERIALS_VERSION})", db.version));
        }
        db.check()?;
        Ok(Materials { version: MATERIALS_VERSION, ..db })
    }

    /// The file's text, byte-identical in shape to what SolidCraft writes (pretty JSON, no
    /// trailing newline).
    pub fn to_text(&self) -> Result<String, String> {
        serde_json::to_string_pretty(self).map_err(|e| format!("the database can't be written: {e}"))
    }

    /// A material by id, else by its name, else by one of its other names (any case).
    pub fn find(&self, key: &str) -> Option<&Material> {
        let key = key.trim();
        self.materials
            .iter()
            .find(|m| m.id == key)
            .or_else(|| self.materials.iter().find(|m| folded(&m.name) == folded(key)))
            .or_else(|| self.materials.iter().find(|m| m.is_named(key)))
    }

    /// An id no material has, from a name: "baltic-birch-plywood", then "-2", ...
    pub fn fresh_id(&self, name: &str) -> String {
        let ids: BTreeSet<&str> = self.materials.iter().map(|m| m.id.as_str()).collect();
        let base: String = name.to_ascii_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
        let base = base.split('-').filter(|s| !s.is_empty()).collect::<Vec<_>>().join("-");
        let base = if base.is_empty() { "material".to_string() } else { base };
        if !ids.contains(base.as_str()) {
            return base;
        }
        (2..).map(|k| format!("{base}-{k}")).find(|id| !ids.contains(id.as_str())).unwrap_or(base)
    }

    /// Take out the material `id`. The materials that cut like it no longer name one: their names.
    pub fn remove(&mut self, id: &str) -> Vec<String> {
        self.materials.retain(|m| m.id != id);
        let mut unlinked = Vec::new();
        for m in &mut self.materials {
            if m.cuts_like.as_deref() == Some(id) {
                m.cuts_like = None;
                unlinked.push(m.name.clone());
            }
        }
        unlinked
    }

    /// Add the starter materials the database lacks, leaving every material it has as it is. A
    /// starter one of whose names is another material's is left out. Returns the names added, and
    /// for each left out its name and the material in its place.
    pub fn restore_starters(&mut self) -> (Vec<String>, Vec<(String, String)>) {
        let (mut added, mut skipped) = (Vec::new(), Vec::new());
        for m in starter_materials().materials {
            if self.materials.iter().any(|h| h.id == m.id) {
                continue;
            }
            match self.materials.iter().find(|h| m.names().any(|n| h.is_named(n))) {
                Some(h) => skipped.push((m.name, h.name.clone())),
                None => {
                    added.push(m.name.clone());
                    self.materials.push(m);
                }
            }
        }
        // One that cut like a starter left out names none.
        let ids: BTreeSet<String> = self.materials.iter().map(|m| m.id.clone()).collect();
        for m in &mut self.materials {
            if m.cuts_like.as_ref().is_some_and(|id| !ids.contains(id)) {
                m.cuts_like = None;
            }
        }
        (added, skipped)
    }

    /// What every database holds to, read or written: names and ids of one material each, sizes
    /// in range, and each `cuts_like` another material in it.
    pub fn check(&self) -> Result<(), String> {
        if self.materials.len() > MAX_MATERIALS {
            return Err(format!("the database keeps at most {MAX_MATERIALS} materials"));
        }
        let mut ids = BTreeSet::new();
        let mut names: BTreeMap<String, &str> = BTreeMap::new();
        for m in &self.materials {
            check_material(m)?;
            if !ids.insert(m.id.as_str()) {
                return Err(format!("two materials share the id '{}'", m.id));
            }
            for n in m.names() {
                if let Some(first) = names.insert(folded(n), &m.name) {
                    return Err(format!("the name '{}' is used twice: by {first} and {}", n.trim(), m.name));
                }
            }
        }
        for m in &self.materials {
            if let Some(like) = &m.cuts_like {
                if *like == m.id {
                    return Err(format!("{} can't cut like itself", m.name));
                }
                if !ids.contains(like.as_str()) {
                    return Err(format!("{} cuts like '{like}', which the database doesn't have", m.name));
                }
            }
        }
        Ok(())
    }
}

fn check_material(m: &Material) -> Result<(), String> {
    if m.id.trim().is_empty() {
        return Err("every material needs an id".into());
    }
    if m.name.trim().is_empty() {
        return Err("every material needs a name".into());
    }
    if m.other_names.len() > MAX_OTHER_NAMES {
        return Err(format!("{}: at most {MAX_OTHER_NAMES} other names", m.name));
    }
    for n in m.names() {
        if n.trim().is_empty() {
            return Err(format!("{}: another name is empty", m.name));
        }
        if n.chars().count() > MAX_NAME {
            return Err(format!("a material's name is at most {MAX_NAME} characters"));
        }
    }
    if m.thicknesses.len() > MAX_THICKNESSES {
        return Err(format!("{}: at most {MAX_THICKNESSES} thicknesses", m.name));
    }
    if !m.thicknesses.iter().all(|t| *t > 0.0 && *t <= MAX_THICKNESS) {
        return Err(format!("{}: a thickness must be above 0 and at most {MAX_THICKNESS} mm", m.name));
    }
    if m.notes.chars().count() > MAX_NOTES || m.warning.chars().count() > MAX_NOTES {
        return Err(format!("{}: the notes and the warning are at most {MAX_NOTES} characters each", m.name));
    }
    Ok(())
}

/// The materials the database is made with: the ones hobby and sign-shop routers cut most. The
/// names the starter tools' cutting data uses ("Acrylic", "Aluminium") all find one.
///
/// `cuts_like` is set only between materials the bit makers' and workshops' charts put together,
/// the tougher of the two lending its data: plywood with softwood, hard Baltic birch with
/// hardwood, particleboard with MDF, HDPE and polycarbonate with acrylic. Amana Tool's 2D/3D
/// carving chart (ZrN-3D-Profiling-Feed-Chip-Load-Chart-v9) puts sign foam with MDF, and brass
/// with aluminium; the Techno CNC chart in use at university shops puts solid surface with cast
/// acrylic, and Sintra with polycarbonate and extruded acrylic, which lend from cast acrylic here, so
/// PVC foam board does too. The rest name none, so nothing is guessed for them.
///
/// The laser's No is for what university laser shops prohibit, and for metals, which a diode laser
/// doesn't cut. Thicknesses are ones suppliers list.
pub fn starter_materials() -> Materials {
    use LaserUse::{No, Unknown, Yes};
    use MaterialCategory::{Composite, Foam, Metal, Plastic, Wood};
    let m = |id: &str, name: &str, category, other: &[&str], laser, like: Option<&str>| Material {
        id: id.into(),
        name: name.into(),
        category,
        other_names: other.iter().map(|n| n.to_string()).collect(),
        laser,
        cuts_like: like.map(Into::into),
        ..Material::default()
    };
    let sheet = |material: Material, inches: &[f64]| Material { thicknesses: inches.iter().map(|t| t * 25.4).collect(), ..material };
    let warn = |material: Material, warning: &str| Material { warning: warning.into(), ..material };
    let note = |material: Material, notes: &str| Material { notes: notes.into(), ..material };
    const NO_LASER_FUMES: &str = "Never cut it with a laser: it gives off toxic fumes.";
    const FINE_DUST: &str = "Its dust is harmful to breathe: use extraction and a respirator, and never clear it with compressed air.";
    let materials = vec![
        m("softwood", "Softwood", Wood, &["Pine", "Spruce", "Fir", "Cedar"], Yes, None),
        m("hardwood", "Hardwood", Wood, &["Oak", "Maple", "Walnut", "Cherry", "Beech"], Yes, None),
        sheet(m("softwood-plywood", "Softwood plywood", Wood, &["Plywood"], Yes, Some("softwood")), &[0.25, 0.75]),
        note(
            sheet(m("baltic-birch-plywood", "Baltic birch plywood", Wood, &["Birch plywood", "Baltic birch"], Yes, Some("hardwood")), &[0.25, 0.75]),
            "Harder than construction plywood.",
        ),
        sheet(m("mdf", "MDF", Wood, &["Medium-density fibreboard", "Medium-density fiberboard"], Yes, None), &[0.25, 0.5, 0.625, 0.75]),
        m("particleboard", "Particleboard", Wood, &["Chipboard", "Melamine"], Unknown, Some("mdf")),
        sheet(m("cast-acrylic", "Cast acrylic", Plastic, &["Acrylic", "Plexiglass", "Perspex", "PMMA"], Yes, None), &[0.0625, 0.125]),
        note(
            m("extruded-acrylic", "Extruded acrylic", Plastic, &[], Yes, Some("cast-acrylic")),
            "Melts onto the bit more easily than cast acrylic: keep the feed up and the chips clear.",
        ),
        warn(
            note(
                sheet(m("hdpe", "HDPE", Plastic, &["High-density polyethylene"], No, Some("cast-acrylic")), &[0.1875]),
                "Soft: too light a chip melts it.",
            ),
            "Never cut it with a laser: it melts and can catch fire.",
        ),
        warn(
            sheet(m("polycarbonate", "Polycarbonate", Plastic, &["Lexan"], No, Some("cast-acrylic")), &[0.375]),
            "Never cut it with a laser: it melts and can catch fire.",
        ),
        warn(
            m("pvc-foam-board", "PVC foam board", Plastic, &["Expanded PVC", "Sintra", "PVC"], No, Some("cast-acrylic")),
            "Never cut it with a laser: it gives off chlorine gas.",
        ),
        warn(m("abs", "ABS", Plastic, &[], No, None), NO_LASER_FUMES),
        m("aluminium", "Aluminium", Metal, &["Aluminum"], No, None),
        m("brass", "Brass", Metal, &[], No, Some("aluminium")),
        m("solid-surface", "Solid surface", Composite, &["Corian"], Unknown, Some("cast-acrylic")),
        m("hdu-foam", "HDU sign foam", Foam, &["HDU", "High-density urethane", "Precision Board"], Unknown, Some("mdf")),
        warn(m("xps-foam", "XPS foam", Foam, &["Extruded polystyrene"], No, None), "Never cut it with a laser: it catches fire."),
        warn(m("g10-fr4", "G10 / FR4", Composite, &["G10", "FR4", "Garolite", "Fibreglass", "Fiberglass"], No, None), FINE_DUST),
        warn(
            m("carbon-fibre", "Carbon fibre", Composite, &["Carbon fiber", "CFRP"], No, None),
            "Its dust is harmful to breathe and conducts electricity: use extraction and a respirator, keep it out of the machine's electronics, and \
             never clear it with compressed air.",
        ),
    ];
    Materials { version: MATERIALS_VERSION, materials, extra: Extra::new() }
}
