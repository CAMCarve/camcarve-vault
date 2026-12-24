//! The database operations, written against `&mut Library` so they are testable without a file.
//! Every one of them leaves the library in a state `Library::check` accepts when it returns
//! `Ok`; the caller checks once more before writing, so a refused operation never reaches disk.
//!
//! The operations are stricter than `check` about what they make: no impossible geometry, no
//! stepover outside (0, 1], no two tools under one name, and no two tools under one number on a
//! machine. Existing problems in a file are left alone until the user touches them, so a file
//! SolidCraft Routing wrote never becomes uneditable here.
//!
//! The last section holds the material database's operations — the same pattern against
//! `&mut Materials`: every one leaves the database in a state `Materials::check` accepts.

use crate::db::{Cutting, Extra, Geometry, Group, LibTool, Library, Number, ToolKind, Units, VERSION};
use crate::ids::new_id;
use crate::machines::{Dialect, Machine, Machines, ProgramUnits, SpindleStart, ToolChange};
use crate::materials::{folded, LaserUse, Material, MaterialCategory, Materials};

/// The host's engine takes tool numbers 1..=9999 (`MAX_NUMBER` in engine-routing's tools.rs):
/// a number outside that range is one the host refuses, so it is refused here rather than
/// saved for the host to turn around and refuse.
pub const MAX_TOOL_NUMBER: u32 = 9_999;

/// The group `add` uses when none is given.
pub const DEFAULT_GROUP: &str = "Ungrouped";

// ------------------------------------------------------------------ parsing ----

/// A `--cutting` spec as it was typed: the row it gives, and whether the spec gave its speed and
/// the laser's power and passes. An empty field takes SolidCraft Routing's default, and on a laser's row
/// the figures SolidCraft Routing gives a new laser's — full power, one pass — but only where the field
/// was really empty: a power or passes typed as 0 is refused, and the two look alike once both
/// are numbers, so the typing is kept until the tool's kind says which figures a field takes
/// (the command line's `laser_figures`, the server's `laser_defaults`). A laser's speed has no
/// default of its own: the typing says so there, and a row left without it is refused.
pub struct ParsedCutting {
    pub row: Cutting,
    pub feed_given: bool,
    pub power_given: bool,
    pub passes_given: bool,
}

/// One `--cutting` spec: the seven router fields, and — for a laser's row — its power, passes
/// and air assist after them. Empty fields take SolidCraft Routing's defaults — except a laser's speed,
/// which has none of its own: `laser_figures` refuses a laser row without it. Whether the row
/// can cut is the tool's kind's question — a laser's speed and power, a router's feeds, speed,
/// pass depth and stepover — and `add`/`edit` ask it where the kind is known (`new_cutting`),
/// before anything is written.
pub fn parse_cutting(spec: &str) -> Result<ParsedCutting, String> {
    let fields: Vec<&str> = spec.split(',').map(|f| f.trim()).collect();
    if fields.len() > 10 {
        return Err(format!(
            "'{spec}' is not a cutting spec; expected material,machine,pass_depth,stepover,rpm,feed,plunge_feed[,power_pct,passes,air_assist]"
        ));
    }
    let d = Cutting::default();
    let num = |i: usize, what: &str, def: f64| -> Result<f64, String> {
        match fields.get(i).copied() {
            None | Some("") => Ok(def),
            Some(s) => s.parse::<f64>().map_err(|_| format!("{what} '{s}' is not a number")),
        }
    };
    let passes = match fields.get(8).copied() {
        None | Some("") => Ok(d.passes),
        Some(s) => s.parse::<u32>().map_err(|_| format!("passes '{s}' is not a whole number")),
    }?;
    let air_assist = match fields.get(9).copied() {
        None | Some("") => Ok(d.air_assist),
        Some(s) if matches!(s.to_ascii_lowercase().as_str(), "yes" | "true" | "1") => Ok(true),
        Some(s) if matches!(s.to_ascii_lowercase().as_str(), "no" | "false" | "0") => Ok(false),
        Some(s) => Err(format!("air assist '{s}' is not yes or no")),
    }?;
    Ok(ParsedCutting {
        row: Cutting {
            material: fields.first().copied().unwrap_or("").to_string(),
            machine: fields.get(1).copied().unwrap_or("").to_string(),
            material_id: None,
            machine_id: None,
            pass_depth: num(2, "pass depth", d.pass_depth)?,
            stepover: num(3, "stepover", d.stepover)?,
            rpm: num(4, "rpm", d.rpm)?,
            feed: num(5, "feed", d.feed)?,
            plunge_feed: num(6, "plunge feed", d.plunge_feed)?,
            power_pct: num(7, "power", d.power_pct)?,
            passes,
            air_assist,
            extra: Extra::new(),
        },
        // Given: the spec holds the field and it is not empty. A field left out or emptied
        // takes the tool's kind's figures; a field given as 0 is the user's own number, to be
        // refused rather than changed. A laser's speed has no figures of its own to take.
        feed_given: fields.get(5).is_some_and(|s| !s.is_empty()),
        power_given: fields.get(7).is_some_and(|s| !s.is_empty()),
        passes_given: fields.get(8).is_some_and(|s| !s.is_empty()),
    })
}

/// One `--number` spec: `machine,number`. The range is not checked here: `add` and `edit` know
/// the tool's own numbers, and a number it already had is let through there.
pub fn parse_number(spec: &str) -> Result<Number, String> {
    let mut it = spec.split(',');
    let machine = it.next().unwrap_or("").trim().to_string();
    let number: u32 = it.next().unwrap_or("").trim().parse().map_err(|_| format!("'{spec}' is not a number spec; expected machine,number"))?;
    if machine.is_empty() {
        return Err(format!("'{spec}' names no machine"));
    }
    if it.next().is_some() {
        return Err(format!("'{spec}' has too many fields; expected machine,number"));
    }
    Ok(Number::new(machine, number))
}

// ------------------------------------------------------------------ specs ----

/// Everything `add` and `edit` can set. `None` means "not given": add falls back to defaults,
/// edit leaves the field alone. Serializable so the web UI can send one over HTTP; the CLI
/// builds it from flags and never touches serde.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct ToolSpec {
    pub name: Option<String>,
    pub group: Option<String>,
    pub notes: Option<String>,
    pub units: Option<Units>,
    pub clear_units: bool,
    pub kind: Option<ToolKind>,
    pub diameter: Option<f64>,
    pub angle_deg: Option<f64>,
    pub tip_diameter: Option<f64>,
    pub tip_radius: Option<f64>,
    pub corner_radius: Option<f64>,
    pub flutes: Option<u32>,
    pub flute_length: Option<f64>,
    /// Cutting rows; on edit these replace the tool's rows entirely when any are given — or
    /// always, even when empty, with `replace_cutting` (the web UI's editor sends the whole set,
    /// so removing the last row must clear them).
    pub cutting: Vec<Cutting>,
    pub replace_cutting: bool,
    /// Tool numbers; on edit these replace the rows for the machines they name — or all of
    /// them, when `replace_numbers` is set (the web UI's editor sends the whole set).
    pub numbers: Vec<Number>,
    pub replace_numbers: bool,
}

fn apply_geometry(g: &mut Geometry, s: &ToolSpec) -> Result<(), String> {
    let non_neg = |what: &str, v: f64| -> Result<f64, String> {
        if !v.is_finite() || v < 0.0 {
            return Err(format!("{what} must be a number of 0 or more, not {v}"));
        }
        Ok(v)
    };
    if let Some(v) = s.diameter {
        g.diameter = non_neg("diameter", v)?;
    }
    if let Some(v) = s.angle_deg {
        g.angle_deg = non_neg("angle", v)?;
    }
    if let Some(v) = s.tip_diameter {
        g.tip_diameter = non_neg("tip diameter", v)?;
    }
    if let Some(v) = s.tip_radius {
        g.tip_radius = non_neg("tip radius", v)?;
    }
    if let Some(v) = s.corner_radius {
        g.corner_radius = non_neg("corner radius", v)?;
    }
    if let Some(v) = s.flutes {
        g.flutes = v;
    }
    if let Some(v) = s.flute_length {
        g.flute_length = non_neg("flute length", v)?;
    }
    if let Some(k) = s.kind {
        g.kind = k;
    }
    Ok(())
}

/// The smallest tool number in 1..=MAX not used by any tool on `machine`.
fn free_number(lib: &Library, machine: &str) -> Option<u32> {
    (1..=MAX_TOOL_NUMBER).find(|n| lib.tools().all(|(_, t)| t.number_on(machine) != Some(*n)))
}

fn name_taken(lib: &Library, name: &str, except_id: Option<&str>) -> bool {
    lib.tools().any(|(_, t)| Some(t.id.as_str()) != except_id && t.name.eq_ignore_ascii_case(name))
}

/// The first of "`base` `word`", "`base` `word` 2", … no tool is named yet.
fn free_name(lib: &Library, base: &str, word: &str) -> String {
    let first = format!("{base} {word}");
    if !name_taken(lib, &first, None) {
        return first;
    }
    (2..).map(|k| format!("{base} {word} {k}")).find(|n| !name_taken(lib, n, None)).unwrap_or(first)
}

fn note_names(lib: &mut Library, t: &LibTool) {
    for c in &t.cutting {
        lib.note(true, &c.material);
        lib.note(false, &c.machine);
    }
    for n in &t.numbers {
        lib.note(false, &n.machine);
    }
}

/// Numbers arriving over HTTP (the UI's editor) bypass `parse_number`, so the range the host's
/// engine takes is checked here too: a number outside 1..=MAX would save fine and then be
/// refused there. `before` is what the tool already carries: a number it already had is let
/// through, as `check_new_numbers` lets a clash it already had through — the limit binds the
/// numbers a tool newly takes, so a database that already holds one outside the range can be
/// edited without re-earning it.
fn check_numbers(before: &[Number], nums: &[Number]) -> Result<(), String> {
    for n in nums {
        if n.machine.trim().is_empty() {
            return Err(format!("tool number {} names no machine", n.number));
        }
        let had = before.iter().any(|b| b.machine.eq_ignore_ascii_case(&n.machine) && b.number == n.number);
        if !had && (n.number == 0 || n.number > MAX_TOOL_NUMBER) {
            return Err(format!("tool numbers run from 1 to {MAX_TOOL_NUMBER}, not {}", n.number));
        }
    }
    Ok(())
}

/// A tool's numbers, `after` a change from `before`: one number per machine, and every number
/// it newly takes free on that machine. SolidCraft Routing finds tools by number, so two tools under T3
/// on one machine would put the wrong cutter in the spindle. A clash the tool already had is
/// left for the user to fix, so it doesn't block unrelated edits.
fn check_new_numbers(lib: &Library, own_id: Option<&str>, before: &[Number], after: &[Number]) -> Result<(), String> {
    for (i, n) in after.iter().enumerate() {
        if after[..i].iter().any(|m| m.machine.eq_ignore_ascii_case(&n.machine)) {
            return Err(format!("two tool numbers on {}; a tool has one number per machine", n.machine));
        }
        let had = before.iter().any(|b| b.machine.eq_ignore_ascii_case(&n.machine) && b.number == n.number);
        if had {
            continue;
        }
        if let Some((_, other)) = lib.tools().find(|(_, t)| Some(t.id.as_str()) != own_id && t.number_on(&n.machine) == Some(n.number)) {
            return Err(format!("T{} on {} is already '{}'", n.number, n.machine, other.name));
        }
    }
    Ok(())
}

/// The cutting rows a tool takes from `rows`, judged before anything is written: the ones it
/// doesn't already carry in `before` are new. Every new row is judged by the tool's kind: a
/// laser's speed and power, a router's feeds, speed, pass depth and stepover — and a laser's
/// passes stay within the 1 to 100 SolidCraft Routing's tool commands take; a cutter's passes are left as
/// the file has them, for a cutter that holds more than 100 from its time as a laser is still a
/// cutter's row to edit. A field left empty took SolidCraft Routing's figure at the door (the command
/// line's `laser_figures`, the server's `laser_defaults`) — except a laser's speed, which is
/// refused there — so a laser row's 0 for power or passes here was typed: an entered value is
/// never changed without approval, nor saved as a different one. A row the tool already carried
/// is left untouched: a file's own numbers are for its user to change, and a page that sends a
/// row back as it is never fails on it.
fn new_cutting(kind: ToolKind, before: &[Cutting], rows: &[Cutting]) -> Result<Vec<Cutting>, String> {
    let mut out = rows.to_vec();
    for c in out.iter_mut().filter(|c| !before.contains(c)) {
        c.validate(kind).map_err(|e| format!("cutting data for {}, {}: {e}", or_any(&c.material), or_any(&c.machine)))?;
        if kind == ToolKind::Laser && !(1..=100).contains(&c.passes) {
            return Err(format!("cutting data for {}: passes run from 1 to 100 in SolidCraft Routing, not {}", or_any(&c.material), c.passes));
        }
    }
    Ok(out)
}

pub fn or_any(s: &str) -> &str {
    if s.trim().is_empty() {
        "any"
    } else {
        s
    }
}

// ---------------------------------------------------------------- commands ----

/// Add a tool. Returns its new id.
pub fn add(lib: &mut Library, s: &ToolSpec) -> Result<String, String> {
    let name = s.name.as_deref().map(str::trim).filter(|n| !n.is_empty()).ok_or("a tool needs a name; pass --name")?;
    let group = s.group.as_deref().map(str::trim).filter(|g| !g.is_empty()).unwrap_or(DEFAULT_GROUP);
    if name_taken(lib, name, None) {
        return Err(format!("a tool named '{name}' is already in the database; edit it or give the new one another name"));
    }
    let mut g = Geometry::default();
    apply_geometry(&mut g, s)?;
    g.validate()?;
    let cutting = new_cutting(g.kind, &[], &s.cutting)?;
    check_numbers(&[], &s.numbers)?;
    check_new_numbers(lib, None, &[], &s.numbers)?;
    let mut t = LibTool {
        id: new_id()?,
        name: name.to_string(),
        notes: s.notes.clone().unwrap_or_default(),
        geometry: g,
        cutting,
        numbers: s.numbers.clone(),
        units: s.units,
        extra: Extra::new(),
    };
    if t.numbers.is_empty() {
        if let Some(machine) = machine_for(lib, &t) {
            if let Some(n) = free_number(lib, &machine) {
                t.numbers.push(Number::new(machine, n));
            }
        }
    }
    note_names(lib, &t);
    lib.group_mut(group).tools.push(t.clone());
    lib.check()?;
    Ok(t.id)
}

/// The machine a new tool given no number takes its next free one on, where only one can be meant:
/// the database's only machine, as the plugin's tool form does; else the one its cutting data is
/// for; else the one the tools of its sort are numbered on, so a bit goes to the router and a
/// laser to the laser. `None` where that leaves a choice.
fn machine_for(lib: &Library, t: &LibTool) -> Option<String> {
    fn only<'a>(names: impl Iterator<Item = &'a String>) -> Option<String> {
        let mut names = names.filter(|n| !n.trim().is_empty());
        let first = names.next()?;
        names.all(|n| n.eq_ignore_ascii_case(first)).then(|| first.clone())
    }
    if let Some(machine) = only(lib.machines.iter()) {
        return Some(machine);
    }
    if t.cutting.iter().any(|c| !c.machine.trim().is_empty()) {
        return only(t.cutting.iter().map(|c| &c.machine));
    }
    let laser = |t: &LibTool| t.geometry.kind == ToolKind::Laser;
    only(lib.tools().filter(|(_, o)| laser(o) == laser(t)).flat_map(|(_, o)| &o.numbers).map(|n| &n.machine))
}

/// Edit the tool `key` names (id, name, or number on `machine`). `None` fields stay as they are;
/// given cutting rows replace all of them; given numbers replace the rows for their machines.
pub fn edit(lib: &mut Library, key: &str, machine: &str, s: &ToolSpec) -> Result<(), String> {
    let before = lib.find(key, machine).cloned().ok_or_else(|| format!("no tool matching '{key}'"))?;
    let id = before.id.clone();
    let mut t = before.clone();
    if let Some(name) = s.name.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
        // Only a new name must be free: a tool that already shares its name (from an older
        // file) can still be saved unchanged.
        if !name.eq_ignore_ascii_case(&before.name) && name_taken(lib, name, Some(&id)) {
            return Err(format!("a tool named '{name}' is already in the database"));
        }
        t.name = name.to_string();
    }
    if let Some(notes) = &s.notes {
        t.notes = notes.clone();
    }
    if s.clear_units {
        t.units = None;
    } else if let Some(u) = s.units {
        t.units = Some(u);
    }
    apply_geometry(&mut t.geometry, s)?;
    if t.geometry != before.geometry {
        t.geometry.validate()?;
    }
    if s.replace_cutting || !s.cutting.is_empty() {
        t.cutting = new_cutting(t.geometry.kind, &before.cutting, &s.cutting)?;
    }
    check_numbers(&before.numbers, &s.numbers)?;
    if s.replace_numbers {
        t.numbers = s.numbers.clone();
    } else {
        for n in &s.numbers {
            match t.numbers.iter().position(|x| x.machine.eq_ignore_ascii_case(&n.machine)) {
                Some(i) => t.numbers[i] = n.clone(),
                None => t.numbers.push(n.clone()),
            }
        }
    }
    check_new_numbers(lib, Some(&id), &before.numbers, &t.numbers)?;
    note_names(lib, &t);
    // Moving between groups: the UI's group field is a move, not just a label.
    let current = lib.tools().find(|(_, x)| x.id == id).map(|(g, _)| g.name.clone()).unwrap_or_default();
    match s.group.as_deref().map(str::trim).filter(|g| !g.is_empty()) {
        Some(group) if !group.eq_ignore_ascii_case(&current) => {
            lib.remove(&id);
            lib.group_mut(group).tools.push(t);
        }
        _ => {
            if let Some(slot) = lib.find_mut(&id) {
                *slot = t;
            }
        }
    }
    lib.check()
}

/// Delete the tool `key` names.
pub fn delete(lib: &mut Library, key: &str, machine: &str) -> Result<(), String> {
    let id = lib.find(key, machine).map(|t| t.id.clone()).ok_or_else(|| format!("no tool matching '{key}'"))?;
    lib.remove(&id);
    Ok(())
}

/// Copy the tool `key` names, under `as_name` or else "<name> copy", into `group` or else the
/// original's group. The copy gets a new id, and on each machine the original has a number,
/// the next free number there (none when every number is taken) — never the original's.
pub fn copy(lib: &mut Library, key: &str, machine: &str, as_name: Option<&str>, group: Option<&str>) -> Result<String, String> {
    let mut t = lib.find(key, machine).cloned().ok_or_else(|| format!("no tool matching '{key}'"))?;
    let source_group = lib.tools().find(|(_, x)| x.id == t.id).map(|(g, _)| g.name.clone()).unwrap_or_default();
    let name = match as_name.map(str::trim).filter(|n| !n.is_empty()) {
        Some(n) => {
            if name_taken(lib, n, None) {
                return Err(format!("a tool named '{n}' is already in the database"));
            }
            n.to_string()
        }
        None => free_name(lib, &t.name, "copy"),
    };
    let group = group.map(str::trim).filter(|g| !g.is_empty()).map(str::to_string).unwrap_or(source_group);
    let group = if group.is_empty() { DEFAULT_GROUP.to_string() } else { group };
    let mut numbers: Vec<Number> = Vec::new();
    for n in &t.numbers {
        if numbers.iter().any(|m| m.machine.eq_ignore_ascii_case(&n.machine)) {
            continue;
        }
        if let Some(free) = free_number(lib, &n.machine) {
            numbers.push(Number { number: free, ..n.clone() });
        }
    }
    t.numbers = numbers;
    t.name = name;
    t.id = new_id()?;
    note_names(lib, &t);
    lib.group_mut(&group).tools.push(t.clone());
    lib.check()?;
    Ok(t.id)
}

/// Add an empty group by name. A group is only a label tools are shelved under, and SolidCraft Routing's
/// checks say nothing about emptiness, so a name can exist before its first tool does.
pub fn add_group(lib: &mut Library, name: &str) -> Result<(), String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("a tool group needs a name".into());
    }
    if lib.groups.iter().any(|g| g.name.eq_ignore_ascii_case(name)) {
        return Err(format!("a tool group named '{name}' is already in the database"));
    }
    lib.group_mut(name);
    lib.check()
}

/// Remove a group by name. An empty one simply goes away; one that holds tools moves them to
/// "Ungrouped" first, so removing a label never deletes a cutter. "Ungrouped" is the landing
/// spot, so it can only go away while empty.
pub fn remove_group(lib: &mut Library, name: &str) -> Result<(), String> {
    let idx = lib.groups.iter().position(|g| g.name.eq_ignore_ascii_case(name)).ok_or_else(|| format!("no tool group named '{name}'"))?;
    if lib.groups[idx].name.eq_ignore_ascii_case(DEFAULT_GROUP) && !lib.groups[idx].tools.is_empty() {
        return Err(format!(
            "'{DEFAULT_GROUP}' is where a removed tool group's tools land, so it can only be removed while empty; \
             move its {} tool(s) to another tool group first",
            lib.groups[idx].tools.len()
        ));
    }
    let removed = lib.groups.remove(idx);
    if !removed.tools.is_empty() {
        lib.group_mut(DEFAULT_GROUP).tools.extend(removed.tools);
    }
    lib.check()
}

/// How many cutting-data rows name `material` (any case), across every tool.
pub fn material_uses(lib: &Library, material: &str) -> usize {
    lib.tools().map(|(_, t)| t.cutting.iter().filter(|c| c.material.eq_ignore_ascii_case(material)).count()).sum()
}

/// Add a material by name. The list is what SolidCraft Routing's Tool Library panel offers as the job's
/// Material, so a material can be listed before any tool has cutting data for it.
pub fn add_material(lib: &mut Library, name: &str) -> Result<(), String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("a material needs a name".into());
    }
    if lib.materials.iter().any(|m| m.eq_ignore_ascii_case(name)) {
        return Err(format!("a material named '{name}' is already in the database"));
    }
    lib.materials.push(name.to_string());
    lib.check()
}

/// Remove a material by name, with every tool's cutting data for it: rows for a material that
/// isn't listed could no longer be picked in SolidCraft Routing. Returns how many rows went. Tools
/// themselves are never removed, even one left with no cutting data.
pub fn remove_material(lib: &mut Library, name: &str) -> Result<usize, String> {
    let name = name.trim();
    let idx = lib.materials.iter().position(|m| m.eq_ignore_ascii_case(name)).ok_or_else(|| format!("no material named '{name}'"))?;
    let removed = lib.materials.remove(idx);
    let mut rows = 0;
    for g in &mut lib.groups {
        for t in &mut g.tools {
            let before = t.cutting.len();
            t.cutting.retain(|c| !c.material.eq_ignore_ascii_case(&removed));
            rows += before - t.cutting.len();
        }
    }
    lib.check()?;
    Ok(rows)
}

/// What an import did, for the summary line.
#[derive(Debug, Default, PartialEq)]
pub struct ImportReport {
    pub added: usize,
    /// Tools given a new id, because theirs was taken (or empty).
    pub renamed: usize,
    /// Tools given a new name, because theirs was taken: "<name> (imported)".
    pub renamed_names: usize,
    /// Tool numbers left off, because another tool already has that number on that machine.
    pub numbers_dropped: usize,
}

/// Merge every tool of `other` into `lib`. Ids that would collide (or are empty) get a fresh
/// one — SolidCraft's designs link to ids, so an imported tool must keep a distinct one. Names
/// that would collide get " (imported)", and numbers already taken on a machine are left off,
/// so the merged database keeps one tool per name and per number. Tools land in `group_pref`,
/// else their group of origin, else "Imported".
pub fn import(lib: &mut Library, other: &Library, group_pref: Option<&str>) -> Result<ImportReport, String> {
    let mut report = ImportReport::default();
    for (group, t) in other.tools() {
        let mut t = t.clone();
        if t.id.trim().is_empty() || lib.tools().any(|(_, o)| o.id == t.id) {
            t.id = new_id()?;
            report.renamed += 1;
        }
        if name_taken(lib, &t.name, None) {
            let base = t.name.clone();
            let candidate = |k: u32| if k == 1 { format!("{base} (imported)") } else { format!("{base} (imported {k})") };
            t.name = (1..).map(candidate).find(|n| !name_taken(lib, n, None)).unwrap_or_else(|| candidate(1));
            report.renamed_names += 1;
        }
        let before = t.numbers.len();
        let mut kept: Vec<Number> = Vec::new();
        for n in t.numbers {
            let clash = kept.iter().any(|k| k.machine.eq_ignore_ascii_case(&n.machine))
                || lib.tools().any(|(_, o)| o.number_on(&n.machine) == Some(n.number));
            if !clash {
                kept.push(n);
            }
        }
        report.numbers_dropped += before - kept.len();
        t.numbers = kept;
        let target = group_pref.map(str::trim).filter(|g| !g.is_empty()).unwrap_or(&group.name).to_string();
        let target = if target.trim().is_empty() { "Imported".to_string() } else { target };
        note_names(lib, &t);
        lib.group_mut(&target).tools.push(t);
        report.added += 1;
    }
    for m in &other.materials {
        lib.note(true, m);
    }
    for m in &other.machines {
        lib.note(false, m);
    }
    lib.check()?;
    Ok(report)
}

/// Take every cutting row of the material `id` out of a library, and the name-list entries for
/// it: the folder-wide half of removing a material database entry. A row linked by id goes when
/// the id is this material's, whatever its name; a row without an id goes when it names any of
/// `names`, compared as the host compares them — trimmed and lowercased on both sides — so a row
/// named `"MDF "` goes with `"MDF"`, as the host's lookup counts it. Returns the rows removed and
/// the list entries removed. Tools themselves are never removed.
pub fn drop_material(lib: &mut Library, id: &str, names: &[String]) -> (usize, Vec<String>) {
    let mut wanted: Vec<String> = names.iter().map(|n| folded(n)).collect();
    let mut rows = 0;
    for g in &mut lib.groups {
        for t in &mut g.tools {
            let before = t.cutting.len();
            t.cutting.retain(|c| {
                let gone = crate::links::row_is(c, id, names);
                // A row linked by id may still carry a name the material had before a rename:
                // its list entry goes too, unless a row that stays still uses it.
                if gone && !wanted.contains(&folded(&c.material)) {
                    wanted.push(folded(&c.material));
                }
                !gone
            });
            rows += before - t.cutting.len();
        }
    }
    let still: Vec<String> = lib.tools().flat_map(|(_, t)| t.cutting.iter().map(|c| folded(&c.material))).collect();
    let own: Vec<String> = names.iter().map(|n| folded(n)).collect();
    wanted.retain(|w| own.contains(w) || !still.contains(w));
    let mut listed = Vec::new();
    lib.materials.retain(|m| {
        if wanted.iter().any(|n| folded(m) == *n) {
            listed.push(m.clone());
            false
        } else {
            true
        }
    });
    (rows, listed)
}

// ------------------------------------------------- material database ----
//
// The same pattern against `&mut Materials`: a spec of what is given, an op that applies it and
// leaves the database in a state `Materials::check` accepts. Deleting a material's cutting rows
// across the folder's tool databases is not here: it touches more than one file, so it lives
// with the folder in the server.

/// Everything `material add` and `material edit` can set. `None` means "not given": add falls
/// back to defaults, edit leaves the field alone. Serializable so the web UI can send one over
/// HTTP; the CLI builds it from flags and never touches serde.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct MaterialSpec {
    pub name: Option<String>,
    pub category: Option<MaterialCategory>,
    /// Other names; the whole set replaces the old one when given.
    pub other_names: Option<Vec<String>>,
    /// Sheet thicknesses in mm; the whole set replaces the old one when given.
    pub thicknesses: Option<Vec<f64>>,
    pub notes: Option<String>,
    pub warning: Option<String>,
    pub laser: Option<LaserUse>,
    /// The material this one cuts like, by id or name; `clear_cuts_like` (or an empty value)
    /// takes the answer away.
    pub cuts_like: Option<String>,
    pub clear_cuts_like: bool,
}

/// One thickness as it is meant to be typed: a number, optionally a fraction (`3/4in`), with an
/// optional unit — bare numbers are millimetres, `in`, `inch` or `"` is inches, kept as mm
/// (× 25.4). A fraction with no unit is refused — nobody means three quarters of a millimetre.
/// The page's thickness field uses the same grammar.
pub fn parse_thickness(entry: &str) -> Result<f64, String> {
    let s = entry.trim();
    let (num, scale, unit) = if let Some(rest) = s.strip_suffix('"') {
        (rest.trim(), 25.4, true)
    } else {
        let lower = s.to_ascii_lowercase();
        if lower.ends_with("inch") {
            (s[..s.len() - 4].trim(), 25.4, true)
        } else if lower.ends_with("in") {
            (s[..s.len() - 2].trim(), 25.4, true)
        } else if lower.ends_with("mm") {
            (s[..s.len() - 2].trim(), 1.0, true)
        } else {
            (s, 1.0, false)
        }
    };
    if num.is_empty() {
        return Err(format!("'{entry}' is not a thickness"));
    }
    let value = match num.split_once('/') {
        Some((a, b)) => {
            // A bare fraction would read as a fraction of a millimetre, which nobody means.
            if !unit {
                return Err(format!("'{entry}' is not a thickness — give a fraction a unit, as in 3/4in"));
            }
            let (a, b) = (a.trim().parse::<f64>(), b.trim().parse::<f64>());
            match (a, b) {
                (Ok(a), Ok(b)) if b != 0.0 => a / b,
                _ => return Err(format!("'{entry}' is not a thickness")),
            }
        }
        None => num.parse::<f64>().map_err(|_| format!("'{entry}' is not a thickness"))?,
    };
    if !value.is_finite() {
        return Err(format!("'{entry}' is not a thickness"));
    }
    Ok(value * scale)
}

/// A thickness in the field's own voice: mm, trimmed of trailing zeros ("19.05", "6", "12.7").
pub fn show_thickness(mm: f64) -> String {
    let s = format!("{mm:.3}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn apply_material_spec(db: &Materials, m: &mut Material, s: &MaterialSpec) -> Result<(), String> {
    if let Some(name) = s.name.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
        m.name = name.to_string();
    }
    if let Some(c) = s.category {
        m.category = c;
    }
    if let Some(names) = &s.other_names {
        m.other_names = names.clone();
    }
    if let Some(t) = &s.thicknesses {
        m.thicknesses = t.clone();
    }
    if let Some(n) = &s.notes {
        m.notes = n.clone();
    }
    if let Some(w) = &s.warning {
        m.warning = w.clone();
    }
    if let Some(l) = s.laser {
        m.laser = l;
    }
    if s.clear_cuts_like {
        m.cuts_like = None;
    } else if let Some(like) = s.cuts_like.as_deref().map(str::trim).filter(|l| !l.is_empty()) {
        let id = db.find(like).map(|m| m.id.clone()).ok_or_else(|| format!("the material database has no '{like}'"))?;
        if id == m.id {
            return Err(format!("{} can't cut like itself", m.name));
        }
        m.cuts_like = Some(id);
    }
    Ok(())
}

/// A material's names against every material but its own, compared as the host compares them:
/// only a name it would newly take must be free, so a material that already shares one (from an
/// older file) can still be saved.
fn material_name_taken(db: &Materials, name: &str, except_id: Option<&str>) -> bool {
    let name = folded(name);
    db.materials.iter().any(|m| Some(m.id.as_str()) != except_id && m.names().any(|n| folded(n) == name))
}

/// Add a material. Returns its new id.
pub fn mat_add(db: &mut Materials, s: &MaterialSpec) -> Result<String, String> {
    let name = s.name.as_deref().map(str::trim).filter(|n| !n.is_empty()).ok_or("a material needs a name; pass --name")?;
    if material_name_taken(db, name, None) {
        return Err(format!("a material named '{name}' is already in the database; edit it or give the new one another name"));
    }
    let mut m = Material { id: new_id()?, name: name.to_string(), ..Material::default() };
    apply_material_spec(db, &mut m, s)?;
    db.materials.push(m.clone());
    db.check()?;
    Ok(m.id)
}

/// Edit the material `key` names (id, name, or any other name, in any case). `None` fields stay
/// as they are; a given set of other names or thicknesses replaces the old one.
pub fn mat_edit(db: &mut Materials, key: &str, s: &MaterialSpec) -> Result<(), String> {
    let before = db.find(key).cloned().ok_or_else(|| format!("no material matching '{key}'"))?;
    let id = before.id.clone();
    let mut m = before.clone();
    if let Some(name) = s.name.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
        if !name.eq_ignore_ascii_case(&before.name) && material_name_taken(db, name, Some(&id)) {
            return Err(format!("a material named '{name}' is already in the database"));
        }
        m.name = name.to_string();
    }
    apply_material_spec(db, &mut m, s)?;
    match db.materials.iter_mut().position(|x| x.id == id) {
        Some(i) => db.materials[i] = m,
        None => return Err(format!("no material matching '{key}'")),
    }
    db.check()
}

/// Copy the material `key` names, under `as_name` or else "<name> copy". The copy gets a new id;
/// thicknesses, notes, warning, the laser answer and what it cuts like carry over. Its other
/// names do not: a name finds one material, as in the host's copy, and a copy that kept them
/// would name two materials the same — which check refuses, and rightly so.
pub fn mat_copy(db: &mut Materials, key: &str, as_name: Option<&str>) -> Result<String, String> {
    let mut m = db.find(key).cloned().ok_or_else(|| format!("no material matching '{key}'"))?;
    let name = match as_name.map(str::trim).filter(|n| !n.is_empty()) {
        Some(n) => {
            if material_name_taken(db, n, None) {
                return Err(format!("a material named '{n}' is already in the database"));
            }
            n.to_string()
        }
        None => {
            let first = format!("{} copy", m.name);
            if !material_name_taken(db, &first, None) {
                first
            } else {
                (2..).map(|k| format!("{} copy {k}", m.name)).find(|n| !material_name_taken(db, n, None)).unwrap_or(first)
            }
        }
    };
    m.name = name;
    m.id = new_id()?;
    m.other_names = Vec::new();
    db.materials.push(m.clone());
    db.check()?;
    Ok(m.id)
}

/// Take the material `key` names out of the database. The materials that cut like it no longer
/// name one: returns their names. Its cutting rows across the folder's tool databases are the
/// caller's to remove (the server cascades them; the CLI says what the folder still holds).
pub fn mat_delete(db: &mut Materials, key: &str) -> Result<Vec<String>, String> {
    let m = db.find(key).ok_or_else(|| format!("no material matching '{key}'"))?.clone();
    let unlinked = db.remove(&m.id);
    db.check()?;
    Ok(unlinked)
}

/// Add the starter materials the database lacks — which is also how a materials file is made:
/// a new one is never empty. Returns the names added, and for each starter left out its name
/// and the material in its place.
pub fn mat_restore(db: &mut Materials) -> (Vec<String>, Vec<(String, String)>) {
    db.restore_starters()
}

// -------------------------------------------------- machine library ----

/// Everything `machine add` and `machine edit` can set. `None` means "not given". A field a machine
/// may leave open is an option in an option: `Some(None)` (over HTTP, `null`) clears it.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct MachineSpec {
    pub name: Option<String>,
    pub notes: Option<String>,
    pub spindle: Option<bool>,
    pub laser: Option<bool>,
    pub dialect: Option<Dialect>,
    #[serde(deserialize_with = "given", skip_serializing_if = "Option::is_none")]
    pub units: Option<Option<ProgramUnits>>,
    pub tool_change: Option<ToolChange>,
    #[serde(deserialize_with = "given", skip_serializing_if = "Option::is_none")]
    pub spindle_start: Option<Option<SpindleStart>>,
    pub spindle_delay_s: Option<f64>,
    pub safe_z: Option<f64>,
    #[serde(deserialize_with = "given", skip_serializing_if = "Option::is_none")]
    pub plunge_gap: Option<Option<f64>>,
    pub home_x: Option<f64>,
    pub home_y: Option<f64>,
    pub home_z: Option<f64>,
    pub return_home: Option<bool>,
    pub s_max: Option<f64>,
    pub dynamic_power: Option<bool>,
    pub enable_steppers: Option<bool>,
    pub air_assist_codes: Option<bool>,
    /// The laser's own return home, at the end of a laser program.
    pub laser_return_home: Option<bool>,
    #[serde(deserialize_with = "given", skip_serializing_if = "Option::is_none")]
    pub travel_x: Option<Option<f64>>,
    #[serde(deserialize_with = "given", skip_serializing_if = "Option::is_none")]
    pub travel_y: Option<Option<f64>>,
    #[serde(deserialize_with = "given", skip_serializing_if = "Option::is_none")]
    pub travel_z: Option<Option<f64>>,
    #[serde(deserialize_with = "given", skip_serializing_if = "Option::is_none")]
    pub max_rpm: Option<Option<f64>>,
    #[serde(deserialize_with = "given", skip_serializing_if = "Option::is_none")]
    pub max_feed: Option<Option<f64>>,
    /// The default tool database's name, without `.json`. Its hidden id is the caller's to look
    /// up, in `library_id`: the file is in the folder, which an op never reads.
    #[serde(deserialize_with = "given", skip_serializing_if = "Option::is_none")]
    pub library: Option<Option<String>>,
    #[serde(skip)]
    pub library_id: Option<String>,
}

/// A field that was sent, `null` included; one that wasn't stays `None` by `default`.
fn given<'de, D: serde::Deserializer<'de>, T: serde::Deserialize<'de>>(d: D) -> Result<Option<Option<T>>, D::Error> {
    serde::Deserialize::deserialize(d).map(Some)
}

fn apply_machine_spec(m: &mut Machine, s: &MachineSpec) {
    fn set<T: Clone>(field: &mut T, value: &Option<T>) {
        if let Some(v) = value {
            *field = v.clone();
        }
    }
    set(&mut m.notes, &s.notes);
    set(&mut m.spindle, &s.spindle);
    set(&mut m.laser, &s.laser);
    set(&mut m.dialect, &s.dialect);
    set(&mut m.units, &s.units);
    set(&mut m.tool_change, &s.tool_change);
    set(&mut m.spindle_start, &s.spindle_start);
    set(&mut m.spindle_delay_s, &s.spindle_delay_s);
    set(&mut m.safe_z, &s.safe_z);
    set(&mut m.plunge_gap, &s.plunge_gap);
    set(&mut m.home_x, &s.home_x);
    set(&mut m.home_y, &s.home_y);
    set(&mut m.home_z, &s.home_z);
    set(&mut m.return_home, &s.return_home);
    set(&mut m.laser_setup.s_max, &s.s_max);
    set(&mut m.laser_setup.dynamic_power, &s.dynamic_power);
    set(&mut m.laser_setup.enable_steppers, &s.enable_steppers);
    set(&mut m.laser_setup.air_assist_codes, &s.air_assist_codes);
    set(&mut m.laser_setup.return_home, &s.laser_return_home);
    set(&mut m.travel_x, &s.travel_x);
    set(&mut m.travel_y, &s.travel_y);
    set(&mut m.travel_z, &s.travel_z);
    set(&mut m.max_rpm, &s.max_rpm);
    set(&mut m.max_feed, &s.max_feed);
    if let Some(library) = &s.library {
        let library = library.as_deref().map(str::trim).map(str::to_string);
        // The same database sent back without its file at hand keeps the id it is linked by.
        if library != m.library || s.library_id.is_some() {
            m.library_id = s.library_id.clone();
        }
        m.library = library;
    }
}

fn machine_name_free(db: &Machines, name: &str, except_id: Option<&str>) -> Result<(), String> {
    match db.machines.iter().find(|m| Some(m.id.as_str()) != except_id && folded(&m.name) == folded(name)) {
        Some(m) => Err(format!("a machine named '{}' is already in the library", m.name)),
        None => Ok(()),
    }
}

fn no_machine(key: &str) -> String {
    format!("no machine matching '{key}'")
}

/// Add a machine. Returns its new hidden id.
pub fn machine_add(db: &mut Machines, s: &MachineSpec) -> Result<String, String> {
    let name = s.name.as_deref().map(str::trim).filter(|n| !n.is_empty()).ok_or("a machine needs a name; pass --name")?;
    machine_name_free(db, name, None)?;
    let mut m = Machine { id: new_id()?, name: name.to_string(), ..Machine::default() };
    apply_machine_spec(&mut m, s);
    let id = m.id.clone();
    let mut next = db.clone();
    next.machines.push(m);
    next.check()?;
    *db = next;
    Ok(id)
}

/// Edit the machine `key` names (id, or name in any case). Its id never changes. A refused edit
/// leaves the library as it was.
pub fn machine_edit(db: &mut Machines, key: &str, s: &MachineSpec) -> Result<(), String> {
    let at = db.position(key).ok_or_else(|| no_machine(key))?;
    let mut next = db.clone();
    let m = &mut next.machines[at];
    if let Some(name) = &s.name {
        let name = name.trim();
        machine_name_free(db, name, Some(&m.id))?;
        m.name = name.to_string();
    }
    apply_machine_spec(m, s);
    next.check()?;
    *db = next;
    Ok(())
}

/// Copy the machine `key` names, under `as_name` or else "<name> copy", right after it. The copy
/// has its own id, so the tools' data for the original isn't the copy's. Returns that id.
pub fn machine_copy(db: &mut Machines, key: &str, as_name: Option<&str>) -> Result<String, String> {
    let at = db.position(key).ok_or_else(|| no_machine(key))?;
    let mut m = db.machines[at].clone();
    m.name = match as_name.map(str::trim).filter(|n| !n.is_empty()) {
        Some(n) => {
            machine_name_free(db, n, None)?;
            n.to_string()
        }
        None => {
            let base = format!("{} copy", m.name.trim());
            let free = |n: &String| machine_name_free(db, n, None).is_ok();
            std::iter::once(base.clone()).chain((2..).map(|k| format!("{base} {k}"))).find(free).unwrap_or(base)
        }
    };
    m.id = new_id()?;
    let id = m.id.clone();
    let mut next = db.clone();
    next.machines.insert(at + 1, m);
    next.check()?;
    *db = next;
    Ok(id)
}

/// Take the machine `key` names out of the library, and return it. The tools' data for it stays:
/// the caller says which tools have some.
pub fn machine_delete(db: &mut Machines, key: &str) -> Result<Machine, String> {
    let at = db.position(key).ok_or_else(|| no_machine(key))?;
    Ok(db.machines.remove(at))
}

/// A copy of `lib` holding only the given groups (any case) and/or tool keys. No filters: the
/// whole database. Groups must exist and keys must resolve (numbers via `machine`); a filter that
/// matches nothing is an error, not a quiet empty file.
///
/// The export is another database, so it carries no hidden id: the original's would make the two
/// files one database to SolidCraft.
pub fn export(lib: &Library, machine: &str, groups: &[String], keys: &[String]) -> Result<Library, String> {
    let lib = &lib.without_hidden_id();
    if groups.is_empty() && keys.is_empty() {
        return Ok(lib.clone());
    }
    let mut out =
        Library { version: VERSION, materials: lib.materials.clone(), machines: lib.machines.clone(), groups: Vec::new(), extra: lib.extra.clone() };
    for name in groups {
        let g = lib.groups.iter().find(|g| g.name.eq_ignore_ascii_case(name.trim())).ok_or_else(|| format!("the database has no group '{name}'"))?;
        if !out.groups.iter().any(|o| o.name == g.name) {
            out.groups.push(g.clone());
        }
    }
    for key in keys {
        let t = lib.find(key, machine).cloned().ok_or_else(|| format!("no tool matching '{key}'"))?;
        let source = lib.groups.iter().find(|g| g.tools.iter().any(|x| x.id == t.id));
        match out.groups.iter().position(|x| source.is_some_and(|s| s.name == x.name)) {
            // A tool already here (its group was selected whole, or an earlier key took it):
            // once, not twice — check() refuses duplicate ids, and rightly.
            Some(i) => {
                if !out.groups[i].tools.iter().any(|x| x.id == t.id) {
                    out.groups[i].tools.push(t);
                }
            }
            None => out.groups.push(Group {
                name: source.map(|s| s.name.clone()).unwrap_or_default(),
                tools: vec![t],
                extra: source.map(|s| s.extra.clone()).unwrap_or_default(),
            }),
        }
    }
    out.check()?;
    Ok(out)
}
