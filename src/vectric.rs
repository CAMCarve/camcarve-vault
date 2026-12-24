//! Vectric tool databases (.vtdb, VCarve and Aspire 11 and later) read into a SolidCraft tool library.
//!
//! A .vtdb is an SQLite file (read with `crate::sqlite`). Its tables, as far as the Vault uses them:
//! - `tool_tree_entry`: the folder tree. Folders have no geometry; a tool's entry points at its
//!   `tool_geometry` and may carry its own name and notes.
//! - `tool_geometry`: the cutter. `units` 0 is mm, 1 inches. `tool_type`: 0 ball nose, 1 end
//!   mill, 2 radiused end mill, 3 V-bit, 4 engraving, 5 tapered ball nose, 6 drill, 8 form tool,
//!   9 diamond drag. A V-bit's and a drill's angle is the included angle; an engraving tool's and a
//!   tapered ball nose's is the half (side) angle. `name_format` is the name, or a template such as
//!   `{Tool Type} ({Diameter|F}{Units Short})`.
//! - `tool_entity`: one tool on one machine, for one material or (no material) for any. It points
//!   at a `tool_cutting_data` row: feeds, speed, pass depth (`stepdown`) and stepover as lengths,
//!   in `length_units`, feeds in `rate_units` (0 mm/s, 1 mm/min, 2 m/min, 3 in/s, 4 in/min, 5 ft/min),
//!   and the tool number on that machine.
//!
//! SolidCraft Routing keeps millimetres and mm/min, and a stepover as a fraction of the diameter (a
//! tapered ball nose's: of its ball tip), so everything is converted. Form tools, diamond drags and
//! types the Vault doesn't know are left out and reported, as are cutting rows missing a feed, speed or
//! pass depth.

use std::collections::{BTreeMap, HashMap};

use crate::db::{Cutting, Geometry, LibTool, Library, Number, ToolKind, Units};
use crate::sqlite::{Db, Table, Value};

/// The SolidCraft tool library read from a .vtdb, and what was left out.
#[derive(Debug, Default)]
pub struct VectricImport {
    pub library: Library,
    /// Tools left out, each "name: why".
    pub skipped: Vec<String>,
    /// Cutting data rows left out for a missing feed, plunge rate, speed or pass depth.
    pub rows_skipped: usize,
    /// Cutting rows with no stepover in the file, given SolidCraft Routing's default 0.4.
    pub stepovers_filled: usize,
    /// Tool numbers left off: Vectric lets tools share a number on a machine, SolidCraft Routing allows
    /// one tool per number on a machine, so a later tool with a number already taken keeps none.
    pub numbers_dropped: usize,
}

impl VectricImport {
    /// One line on what was left out or filled in, empty when nothing was.
    pub fn notes(&self) -> Vec<String> {
        let mut out = Vec::new();
        if !self.skipped.is_empty() {
            out.push(format!(
                "{} {} left out (the Vault has no tool kind for {}): {}",
                self.skipped.len(),
                plural(self.skipped.len(), "tool", "tools"),
                if self.skipped.len() == 1 { "it" } else { "them" },
                self.skipped.join("; ")
            ));
        }
        if self.rows_skipped > 0 {
            out.push(format!(
                "{} cutting data {} left out for a missing feed, speed or pass depth",
                self.rows_skipped,
                plural(self.rows_skipped, "row", "rows")
            ));
        }
        if self.numbers_dropped > 0 {
            out.push(format!(
                "{} tool {} left off: Vectric lets tools share a number, SolidCraft Routing needs one tool per number on a machine",
                self.numbers_dropped,
                plural(self.numbers_dropped, "number", "numbers")
            ));
        }
        if self.stepovers_filled > 0 {
            out.push(format!("{} cutting data {} had no stepover and got 0.4", self.stepovers_filled, plural(self.stepovers_filled, "row", "rows")));
        }
        out
    }

    /// Give every machine one name: a Vectric machine ("ShopBot") becomes the
    /// machine the tool numbers and cutting data should apply to.
    pub fn rename_machines(&mut self, to: &str) {
        let to = to.trim();
        if to.is_empty() {
            return;
        }
        for g in &mut self.library.groups {
            for t in &mut g.tools {
                for c in &mut t.cutting {
                    c.machine = to.to_string();
                }
                let mut seen = false;
                t.numbers.retain(|_| !std::mem::replace(&mut seen, true));
                for n in &mut t.numbers {
                    n.machine = to.to_string();
                }
                // Two machines' rows for one material are now the same pair: keep the first.
                let mut pairs: Vec<String> = Vec::new();
                t.cutting.retain(|c| {
                    let key = c.material.to_lowercase();
                    if pairs.contains(&key) {
                        false
                    } else {
                        pairs.push(key);
                        true
                    }
                });
            }
        }
        self.library.machines = vec![to.to_string()];
    }
}

fn plural<'a>(n: usize, one: &'a str, many: &'a str) -> &'a str {
    if n == 1 {
        one
    } else {
        many
    }
}

/// Whether these bytes look like a Vectric tool database: an SQLite file with its tool tables.
pub fn is_vtdb(bytes: &[u8]) -> bool {
    crate::sqlite::is_sqlite(bytes)
}

const IN: f64 = 25.4;

/// mm/min per unit of a Vectric `rate_units` code.
fn rate_scale(code: i64) -> Option<f64> {
    match code {
        0 => Some(60.0),
        1 => Some(1.0),
        2 => Some(1000.0),
        3 => Some(IN * 60.0),
        4 => Some(IN),
        5 => Some(304.8),
        _ => None,
    }
}

fn length_scale(units: i64) -> f64 {
    if units == 1 {
        IN
    } else {
        1.0
    }
}

/// Read a .vtdb file's bytes into a SolidCraft tool library.
pub fn read(bytes: &[u8]) -> Result<VectricImport, String> {
    let db = Db::open(bytes)?;
    let tables = db.tables()?;
    for t in ["tool_tree_entry", "tool_geometry", "tool_entity", "tool_cutting_data"] {
        if !tables.iter().any(|x| x.eq_ignore_ascii_case(t)) {
            return Err(format!("this SQLite file isn't a Vectric tool database (it has no {t} table)"));
        }
    }
    let tree = db.table("tool_tree_entry")?;
    let geometry = db.table("tool_geometry")?;
    let entity = db.table("tool_entity")?;
    let cutting = db.table("tool_cutting_data")?;
    let names_of = |name: &str| -> Result<HashMap<String, String>, String> {
        if !tables.iter().any(|x| x.eq_ignore_ascii_case(name)) {
            return Ok(HashMap::new());
        }
        let t = db.table(name)?;
        Ok(t.rows.iter().filter_map(|r| Some((text(&t, r, "id")?, text(&t, r, "name")?))).collect())
    };
    let materials = names_of("material")?;
    let machines = names_of("machine")?;

    let geometries: HashMap<String, &Vec<Value>> = geometry.rows.iter().filter_map(|r| Some((text(&geometry, r, "id")?, r))).collect();
    let cuts: HashMap<String, &Vec<Value>> = cutting.rows.iter().filter_map(|r| Some((text(&cutting, r, "id")?, r))).collect();
    // Each geometry's entities, in file order.
    let mut entities: HashMap<String, Vec<&Vec<Value>>> = HashMap::new();
    for r in &entity.rows {
        if let Some(g) = text(&entity, r, "tool_geometry_id") {
            entities.entry(g).or_default().push(r);
        }
    }

    // The tree: children of each parent, in sibling order. Roots have no parent (or an empty one).
    struct Entry {
        id: String,
        name: String,
        notes: String,
        geometry: Option<String>,
        order: i64,
    }
    let mut children: BTreeMap<String, Vec<Entry>> = BTreeMap::new();
    for r in &tree.rows {
        let Some(id) = text(&tree, r, "id") else { continue };
        let parent = text(&tree, r, "parent_group_id").unwrap_or_default();
        children.entry(parent).or_default().push(Entry {
            id,
            name: text(&tree, r, "name").unwrap_or_default(),
            notes: text(&tree, r, "notes").unwrap_or_default(),
            geometry: text(&tree, r, "tool_geometry_id").filter(|g| !g.is_empty()),
            order: tree.get(r, "sibling_order").as_i64().unwrap_or(0),
        });
    }
    for list in children.values_mut() {
        list.sort_by_key(|e| e.order);
    }
    // Walk depth first from the roots: each tool with its folder path.
    let mut placed: Vec<(String, &Entry)> = Vec::new();
    let mut stack: Vec<(&Entry, Vec<String>)> = children.get("").map(|l| l.iter().rev().map(|e| (e, Vec::new())).collect()).unwrap_or_default();
    let mut visits = 0usize;
    while let Some((e, path)) = stack.pop() {
        visits += 1;
        if visits > tree.rows.len() {
            return Err("the Vectric tool tree loops".into());
        }
        if e.geometry.is_some() {
            placed.push((path.join(" / "), e));
            continue;
        }
        let mut sub = path.clone();
        if !e.name.trim().is_empty() {
            sub.push(e.name.trim().to_string());
        }
        if let Some(list) = children.get(&e.id) {
            stack.extend(list.iter().rev().map(|c| (c, sub.clone())));
        }
    }

    let mut out = VectricImport::default();
    // Every material and machine the file names, used or not, so the lists match Vectric's.
    let mut material_rows: Vec<(String, String)> = materials.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
    material_rows.sort_by(|a, b| a.1.cmp(&b.1));
    let mut used_geometries: Vec<String> = Vec::new();
    for (group, e) in &placed {
        let Some(gid) = &e.geometry else { continue };
        let Some(g) = geometries.get(gid) else {
            out.skipped.push(format!("{}: its geometry is missing from the file", if e.name.is_empty() { "a tool" } else { &e.name }));
            continue;
        };
        used_geometries.push(gid.clone());
        let group = if group.is_empty() { "Vectric".to_string() } else { group.clone() };
        let mut tool = match make_tool(&geometry, g, e.name.trim(), &e.notes) {
            Ok(t) => t,
            Err(why) => {
                out.skipped.push(why);
                continue;
            }
        };
        add_cutting(&mut out, &mut tool, entities.get(gid).map(Vec::as_slice).unwrap_or(&[]), &entity, &cutting, &cuts, &materials, &machines);
        place(&mut out, &group, tool)?;
    }
    // Geometries no tree entry points at: kept, in a group of their own.
    for r in &geometry.rows {
        let Some(gid) = text(&geometry, r, "id") else { continue };
        if used_geometries.contains(&gid) {
            continue;
        }
        match make_tool(&geometry, r, "", "") {
            Ok(mut tool) => {
                add_cutting(
                    &mut out,
                    &mut tool,
                    entities.get(&gid).map(Vec::as_slice).unwrap_or(&[]),
                    &entity,
                    &cutting,
                    &cuts,
                    &materials,
                    &machines,
                );
                place(&mut out, "Vectric", tool)?;
            }
            Err(why) => out.skipped.push(why),
        }
    }
    for (_, m) in material_rows {
        out.library.note(true, &m);
    }
    let mut machine_names: Vec<&String> = machines.values().collect();
    machine_names.sort();
    for m in machine_names {
        // Only machines the tools use: Vectric's empty "New Machine" would only be noise.
        if out.library.tools().any(|(_, t)| t.numbers.iter().any(|n| &n.machine == m) || t.cutting.iter().any(|c| &c.machine == m)) {
            out.library.note(false, m);
        }
    }
    out.library.check()?;
    Ok(out)
}

/// Put a tool in a group, under a name and id no other tool has, keeping only tool numbers no
/// other tool has on that machine.
fn place(out: &mut VectricImport, group: &str, mut tool: LibTool) -> Result<(), String> {
    let lib = &mut out.library;
    let before = tool.numbers.len();
    tool.numbers.retain(|n| !lib.tools().any(|(_, t)| t.number_on(&n.machine) == Some(n.number)));
    out.numbers_dropped += before - tool.numbers.len();
    let base = tool.name.clone();
    let taken = |lib: &Library, n: &str| lib.tools().any(|(_, t)| t.name.eq_ignore_ascii_case(n));
    let mut k = 2;
    while taken(lib, &tool.name) {
        tool.name = format!("{base} ({k})");
        k += 1;
    }
    tool.id = crate::ids::new_id()?;
    lib.group_mut(group).tools.push(tool);
    Ok(())
}

fn text(t: &Table, row: &[Value], col: &str) -> Option<String> {
    match t.get(row, col) {
        Value::Text(s) => Some(s.clone()),
        Value::Int(i) => Some(i.to_string()),
        _ => None,
    }
}

fn num(t: &Table, row: &[Value], col: &str) -> Option<f64> {
    t.get(row, col).as_f64().filter(|v| v.is_finite())
}

/// A tool from a `tool_geometry` row, named by its tree entry or else its name format.
fn make_tool(t: &Table, g: &[Value], entry_name: &str, entry_notes: &str) -> Result<LibTool, String> {
    let kind_code = t.get(g, "tool_type").as_i64().unwrap_or(-1);
    let unit = t.get(g, "units").as_i64().unwrap_or(0);
    let s = length_scale(unit);
    let raw = |c: &str| num(t, g, c).unwrap_or(0.0);
    let diameter = raw("diameter");
    let angle = raw("included_angle");
    let name =
        if entry_name.is_empty() { expand(&text(t, g, "name_format").unwrap_or_default(), kind_code, unit, t, g) } else { entry_name.to_string() };
    let name = if name.trim().is_empty() { format!("{} {}", type_label(kind_code), fmt_len(diameter, unit, None)) } else { name };
    let (kind, angle_deg) = match kind_code {
        0 => (ToolKind::BallNose, 0.0),
        1 => (ToolKind::EndMill, 0.0),
        2 if raw("tip_radius") > 0.0 => (ToolKind::BullNose, 0.0),
        2 => (ToolKind::EndMill, 0.0),
        3 => (ToolKind::VBit, angle),
        // Engraving and tapered ball nose angles are half angles; SolidCraft Routing's are included.
        4 => (ToolKind::VBit, angle * 2.0),
        5 => (ToolKind::TaperedBallNose, angle * 2.0),
        6 => (ToolKind::Drill, if angle > 0.0 { angle } else { 118.0 }),
        8 => return Err(format!("{name}: a form tool")),
        9 => return Err(format!("{name}: a diamond drag")),
        k => return Err(format!("{name}: Vectric tool type {k}, which the Vault doesn't know")),
    };
    let flutes = t.get(g, "num_flutes").as_i64().filter(|f| *f > 0).unwrap_or(if kind_code == 4 { 1 } else { 2 });
    let geometry = Geometry {
        kind,
        diameter: diameter * s,
        angle_deg: if angle_deg > 0.0 { angle_deg } else { Geometry::default().angle_deg },
        tip_diameter: if matches!(kind_code, 3 | 4) { raw("flat_diameter") * s } else { 0.0 },
        tip_radius: if kind_code == 5 { raw("tip_radius") * s } else { 0.0 },
        corner_radius: if kind == ToolKind::BullNose { raw("tip_radius") * s } else { 0.0 },
        flutes: u32::try_from(flutes).unwrap_or(2),
        flute_length: raw("flute_length") * s,
        ..Geometry::default()
    };
    geometry.validate().map_err(|e| format!("{name}: {e}"))?;
    let notes: Vec<String> = [text(t, g, "notes").unwrap_or_default(), entry_notes.to_string()]
        .into_iter()
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty())
        .collect();
    let mut notes_dedup: Vec<String> = Vec::new();
    for n in notes {
        if !notes_dedup.contains(&n) {
            notes_dedup.push(n);
        }
    }
    Ok(LibTool {
        name: name.trim().to_string(),
        notes: notes_dedup.join("\n"),
        geometry,
        units: Some(if unit == 1 { Units::In } else { Units::Mm }),
        ..LibTool::default()
    })
}

/// A tool's cutting data and numbers, from its entities.
#[allow(clippy::too_many_arguments)]
fn add_cutting(
    out: &mut VectricImport,
    tool: &mut LibTool,
    rows: &[&Vec<Value>],
    entity: &Table,
    cutting: &Table,
    cuts: &HashMap<String, &Vec<Value>>,
    materials: &HashMap<String, String>,
    machines: &HashMap<String, String>,
) {
    // The width a stepover is a fraction of: the diameter, or a tapered ball nose's ball tip.
    let base = match tool.geometry.kind {
        ToolKind::TaperedBallNose => tool.geometry.tip_radius * 2.0,
        _ => tool.geometry.diameter,
    };
    for e in rows {
        let Some(c) = text(entity, e, "tool_cutting_data_id").and_then(|id| cuts.get(&id).copied()) else { continue };
        let machine = text(entity, e, "machine_id").and_then(|id| machines.get(&id).cloned()).unwrap_or_default();
        let material_id = text(entity, e, "material_id").filter(|m| !m.is_empty());
        let material = material_id.as_ref().and_then(|id| materials.get(id).cloned()).unwrap_or_default();
        if let Some(n) = cutting.get(c, "tool_number").as_i64().filter(|n| *n > 0) {
            if !tool.numbers.iter().any(|x| x.machine.eq_ignore_ascii_case(&machine)) {
                if let Ok(n) = u32::try_from(n) {
                    tool.numbers.push(Number::new(machine.clone(), n));
                }
            }
        }
        let feed = num(cutting, c, "feed_rate");
        let plunge = num(cutting, c, "plunge_rate");
        let rpm = num(cutting, c, "spindle_speed");
        let depth = num(cutting, c, "stepdown");
        let rate = cutting.get(c, "rate_units").as_i64().and_then(rate_scale);
        let len = length_scale(cutting.get(c, "length_units").as_i64().unwrap_or(0));
        let (Some(feed), Some(plunge), Some(rpm), Some(depth), Some(rate)) = (feed, plunge, rpm, depth, rate) else {
            // A row for no material that carries only the tool number is how Vectric keeps
            // numbers; only a material's incomplete row is worth reporting.
            if material_id.is_some() {
                out.rows_skipped += 1;
            }
            continue;
        };
        if !(feed > 0.0 && plunge > 0.0 && rpm > 0.0 && depth > 0.0) {
            out.rows_skipped += 1;
            continue;
        }
        let stepover = num(cutting, c, "stepover").filter(|v| *v > 0.0).or_else(|| num(cutting, c, "clear_stepover").filter(|v| *v > 0.0));
        let stepover = match stepover {
            Some(s) if base > 0.0 => round(s * len / base, 4),
            _ => {
                // A drill never steps over, so its missing stepover isn't worth a note.
                if tool.geometry.kind != ToolKind::Drill {
                    out.stepovers_filled += 1;
                }
                Cutting::default().stepover
            }
        };
        if tool.cutting.iter().any(|x| x.material.eq_ignore_ascii_case(&material) && x.machine.eq_ignore_ascii_case(&machine)) {
            continue;
        }
        tool.cutting.push(Cutting {
            material,
            machine: machine.clone(),
            pass_depth: round(depth * len, 4),
            stepover,
            rpm: rpm.round(),
            feed: round(feed * rate, 1),
            plunge_feed: round(plunge * rate, 1),
            ..Cutting::default()
        });
    }
}

fn round(v: f64, places: i32) -> f64 {
    let k = 10f64.powi(places);
    (v * k).round() / k
}

/// Vectric's name for a tool type, as its `{Tool Type}` placeholder gives it.
fn type_label(code: i64) -> &'static str {
    match code {
        0 => "Ball Nose",
        1 => "End Mill",
        2 => "Radiused End Mill",
        3 => "V-Bit",
        4 => "Engraving",
        5 => "Tapered Ball Nose",
        6 => "Drill",
        8 => "Form Tool",
        9 => "Diamond Drag",
        _ => "Tool",
    }
}

/// A length in the tool's own units: a fraction of an inch for `|F` when one fits, else a
/// decimal (`|.N`: N places; none: up to 4, trailing zeros dropped).
fn fmt_len(v: f64, unit: i64, spec: Option<&str>) -> String {
    if spec == Some("F") && unit == 1 {
        if let Some(f) = fraction(v) {
            return f;
        }
    }
    fmt_num(v, spec)
}

fn fmt_num(v: f64, spec: Option<&str>) -> String {
    if let Some(places) = spec.and_then(|s| s.strip_prefix('.')).and_then(|p| p.parse::<usize>().ok()) {
        return format!("{v:.places$}");
    }
    let s = format!("{v:.4}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() || s == "-0" {
        "0".to_string()
    } else {
        s.to_string()
    }
}

/// An inch value as "1/4" or "1 1/4", to 1/64, when it is that close to one.
fn fraction(v: f64) -> Option<String> {
    if v.is_nan() || v <= 0.0 {
        return None;
    }
    let whole = v.floor();
    let rest = v - whole;
    if rest < 0.0005 {
        return Some(format!("{whole}"));
    }
    for d in [2u32, 4, 8, 16, 32, 64] {
        let n = (rest * f64::from(d)).round();
        if (rest - n / f64::from(d)).abs() < 0.0005 && n > 0.0 && n < f64::from(d) {
            return Some(if whole > 0.0 { format!("{whole} {n}/{d}") } else { format!("{n}/{d}") });
        }
    }
    None
}

/// A Vectric name format with its placeholders filled in: `{Tool Type}`, `{Diameter}`,
/// `{Units Short}`, `{Included Angle}`, `{Side Angle}`, `{Flat Diameter}`, `{Tip Radius}`,
/// `{Flutes}`, each optionally `|F` (an inch fraction) or `|.N` (N decimals). Placeholders it
/// can't fill (`{Line Width}`) are dropped.
fn expand(format: &str, code: i64, unit: i64, t: &Table, g: &[Value]) -> String {
    let mut out = String::new();
    let mut rest = format;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let Some(close) = after.find('}') else {
            out.push_str(&rest[open..]);
            rest = "";
            break;
        };
        let inner = &after[..close];
        let (key, spec) = match inner.split_once('|') {
            Some((k, s)) => (k.trim(), Some(s.trim())),
            None => (inner.trim(), None),
        };
        let n = |c: &str| num(t, g, c).unwrap_or(0.0);
        let value = match key.to_ascii_lowercase().as_str() {
            "tool type" => type_label(code).to_string(),
            "diameter" => fmt_len(n("diameter"), unit, spec),
            "units short" => (if unit == 1 { "\"" } else { "mm" }).to_string(),
            "units" => (if unit == 1 { "inch" } else { "mm" }).to_string(),
            "included angle" | "side angle" | "half angle" | "angle" => fmt_num(n("included_angle"), spec),
            "flat diameter" => fmt_len(n("flat_diameter"), unit, spec),
            "tip radius" => fmt_len(n("tip_radius"), unit, spec),
            "flutes" | "number of flutes" => fmt_num(n("num_flutes"), Some(".0")),
            "flute length" => fmt_len(n("flute_length"), unit, spec),
            _ => String::new(),
        };
        out.push_str(&value);
        rest = &after[close + 1..];
    }
    out.push_str(rest);
    out.split_whitespace().collect::<Vec<_>>().join(" ").replace("( ", "(").replace(" )", ")")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fractions() {
        assert_eq!(fraction(0.25).as_deref(), Some("1/4"));
        assert_eq!(fraction(0.0313).as_deref(), Some("1/32"));
        assert_eq!(fraction(1.25).as_deref(), Some("1 1/4"));
        assert_eq!(fraction(2.0).as_deref(), Some("2"));
        assert_eq!(fraction(0.3), None);
        assert_eq!(fmt_num(118.0, Some(".0")), "118");
        assert_eq!(fmt_num(0.0200, None), "0.02");
    }

    #[test]
    fn rate_units() {
        assert_eq!(rate_scale(4), Some(25.4));
        assert_eq!(rate_scale(0), Some(60.0));
        assert_eq!(rate_scale(9), None);
    }
}
