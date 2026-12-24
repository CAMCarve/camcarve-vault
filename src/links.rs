//! Linking a tool database's cutting rows and tool numbers to their material and machine by id.
//!
//! SolidCraft writes `material_id` and `machine_id` beside a row's `material` and `machine`
//! names: the ids of its material database (`materials.json`) and its machine library
//! (`machines.json`), which it keeps in its data folder, beside the folder of tool databases. A
//! row with an id is that material's or machine's whatever either is called now; a row without
//! one (older files, the Carvepath plugins') goes by its name.
//!
//! When the Vault saves an edited database it does what SolidCraft does on its next write:
//!
//! - a row or number without an id gets one when its name finds exactly one record;
//! - a row or number whose id finds its record, and whose name is none of that record's names,
//!   takes the record's current name after a rename made in SolidCraft or here, so the name stays
//!   current to read (SolidCraft Routing itself goes by the id),
//!   and the database's name list goes with it. A name that is one of the record's (another
//!   spelling, another case) is left as written.
//!
//! A name that finds no record, or more than one, is left as it is. An id that finds no record
//! (one deleted since, or a file from another computer) is left too: the name still works.

use std::path::{Path, PathBuf};

use crate::db::Library;
use crate::machines::{Machine, Machines};
use crate::materials::{folded, Materials, MATERIALS_FILE};

pub use crate::machines::MACHINES_FILE;

/// The folder SolidCraft keeps its tool databases in, inside its data folder.
pub const LIBRARY_FOLDER: &str = "tool-libraries";

/// One material or machine as the links see it: its id and the names that find it, its own
/// first.
#[derive(Debug, Clone, PartialEq)]
pub struct Record {
    pub id: String,
    pub names: Vec<String>,
}

impl Record {
    fn name(&self) -> &str {
        self.names.first().map(String::as_str).unwrap_or("")
    }
}

/// The materials and machines a folder's rows can link to.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Known {
    pub materials: Vec<Record>,
    pub machines: Vec<Record>,
}

impl Known {
    /// From a material database and the text of a machine library. A machine library that
    /// doesn't read gives no machines: rows then keep going by their names.
    pub fn new(materials: Option<&Materials>, machines: Option<&str>) -> Known {
        let materials = materials
            .map(|db| {
                db.materials
                    .iter()
                    .filter(|m| !m.id.trim().is_empty())
                    .map(|m| Record { id: m.id.clone(), names: m.names().map(str::to_string).collect() })
                    .collect()
            })
            .unwrap_or_default();
        let machines = machines.map(machine_records).unwrap_or_default();
        Known { materials, machines }
    }

    /// The files beside a tool database: `materials.json` and `machines.json` in its folder, or,
    /// for a database in SolidCraft's `tool-libraries` folder, in the data folder above it.
    pub fn beside(file: &Path) -> Known {
        let materials = data_file(file, MATERIALS_FILE).and_then(|p| std::fs::read_to_string(p).ok()).and_then(|text| Materials::parse(&text).ok());
        let machines = data_file(file, MACHINES_FILE).and_then(|p| std::fs::read_to_string(p).ok());
        Known::new(materials.as_ref(), machines.as_deref())
    }
}

/// Where SolidCraft's data file `name` is for the tool database `file`, when it exists.
pub fn data_file(file: &Path, name: &str) -> Option<PathBuf> {
    let folder = file.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let here = folder.join(name);
    if here.is_file() {
        return Some(here);
    }
    let folder = std::fs::canonicalize(folder).ok()?;
    if folder.file_name()? != LIBRARY_FOLDER {
        return None;
    }
    let above = folder.parent()?.join(name);
    above.is_file().then_some(above)
}

/// The machines of a machine library's text: each one's id and name.
fn machine_records(text: &str) -> Vec<Record> {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(text) else { return Vec::new() };
    let Some(list) = value.get("machines").and_then(serde_json::Value::as_array) else { return Vec::new() };
    list.iter()
        .filter_map(|m| {
            let id = m.get("id")?.as_str()?.trim();
            let name = m.get("name")?.as_str()?.trim();
            (!id.is_empty() && !name.is_empty()).then(|| Record { id: id.to_string(), names: vec![name.to_string()] })
        })
        .collect()
}

/// The one record `name` finds, by any of its names in any case; none when it finds none or
/// more than one.
fn by_name<'a>(records: &'a [Record], name: &str) -> Option<&'a Record> {
    let want = folded(name);
    if want.is_empty() {
        return None;
    }
    let mut found = records.iter().filter(|r| r.names.iter().any(|n| folded(n) == want));
    let first = found.next()?;
    found.next().is_none().then_some(first)
}

/// What [`link`] changed.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Linked {
    /// Rows and numbers given an id.
    pub ids: usize,
    /// Rows and numbers whose name was brought up to date: (old, new).
    pub renamed: Vec<(String, String)>,
}

/// One row's or number's link: give it an id, or bring its name up to date.
fn link_one(records: &[Record], name: &mut String, id: &mut Option<String>, out: &mut Linked) {
    match id.as_deref() {
        Some(have) => {
            // Relabelled only when its name is none of the record's: a rename, not another
            // spelling ("Plexiglass" for cast acrylic, a machine's name in another case).
            if let Some(r) = records.iter().find(|r| r.id == have) {
                if !r.names.iter().any(|n| folded(n) == folded(name)) {
                    out.renamed.push((std::mem::replace(name, r.name().to_string()), r.name().to_string()));
                }
            }
        }
        None => {
            if let Some(r) = by_name(records, name) {
                *id = Some(r.id.clone());
                out.ids += 1;
            }
        }
    }
}

/// Link every row and number of `lib` (see the module header), and keep the database's name
/// lists in step with the names brought up to date.
pub fn link(lib: &mut Library, known: &Known) -> Linked {
    let mut materials = Linked::default();
    let mut machines = Linked::default();
    for g in &mut lib.groups {
        for t in &mut g.tools {
            for c in &mut t.cutting {
                link_one(&known.materials, &mut c.material, &mut c.material_id, &mut materials);
                link_one(&known.machines, &mut c.machine, &mut c.machine_id, &mut machines);
            }
            for n in &mut t.numbers {
                link_one(&known.machines, &mut n.machine, &mut n.machine_id, &mut machines);
            }
        }
    }
    relist(&mut lib.materials, &materials.renamed);
    relist(&mut lib.machines, &machines.renamed);
    Linked { ids: materials.ids + machines.ids, renamed: materials.renamed.into_iter().chain(machines.renamed).collect() }
}

/// [`link`] for the tool numbers alone: done before a database is changed, so the numbers its tools
/// have on a machine are compared under the machine's id and present name. The cutting rows wait
/// for the save, as an edit tells the rows a tool already carried by comparing them.
pub fn link_numbers(lib: &mut Library, known: &Known) {
    let mut machines = Linked::default();
    for n in lib.groups.iter_mut().flat_map(|g| &mut g.tools).flat_map(|t| &mut t.numbers) {
        link_one(&known.machines, &mut n.machine, &mut n.machine_id, &mut machines);
    }
    relist(&mut lib.machines, &machines.renamed);
}

/// Give the id `id` to every row and number that names the machine `name` and has no id. Returns
/// how many.
pub fn link_machine(lib: &mut Library, id: &str, name: &str) -> usize {
    let mut n = 0;
    let mut give = |machine: &str, machine_id: &mut Option<String>| {
        if machine_id.is_none() && is_machine(machine, None, id, name) {
            *machine_id = Some(id.to_string());
            n += 1;
        }
    };
    for t in lib.groups.iter_mut().flat_map(|g| &mut g.tools) {
        for c in &mut t.cutting {
            give(&c.machine, &mut c.machine_id);
        }
        for x in &mut t.numbers {
            give(&x.machine, &mut x.machine_id);
        }
    }
    n
}

/// Whether a row's or number's machine is none of the library's: its id is of none, or it has no
/// id and its name finds none. A row for any machine (no name) names none, so it isn't lost.
pub fn finds_no_machine(machine: &str, machine_id: Option<&str>, db: &Machines) -> bool {
    !machine.trim().is_empty() && !db.machines.iter().any(|m| is_machine(machine, machine_id, &m.id, &m.name))
}

/// Put every row and number under the machine name `name` that finds no machine on `to`: they get
/// its id and its name. Returns how many. Refused, with `lib` part-changed, when a tool would then
/// have two numbers, or two rows for one material, on the machine, or two tools one number.
pub fn adopt_name(lib: &mut Library, name: &str, to: &Machine, db: &Machines) -> Result<usize, String> {
    let mut n = 0;
    let mut adopt = |machine: &mut String, machine_id: &mut Option<String>| {
        let lost = folded(machine) == folded(name) && finds_no_machine(machine, machine_id.as_deref(), db);
        if lost {
            *machine = to.name.clone();
            *machine_id = Some(to.id.clone());
            n += 1;
        }
        lost
    };
    let mut adopted_numbers = Vec::new();
    for t in lib.groups.iter_mut().flat_map(|g| &mut g.tools) {
        let rows: Vec<bool> = t.cutting.iter_mut().map(|c| adopt(&mut c.machine, &mut c.machine_id)).collect();
        let numbers: Vec<bool> = t.numbers.iter_mut().map(|x| adopt(&mut x.machine, &mut x.machine_id)).collect();
        let on = |machine: &str, id: &Option<String>| is_machine(machine, id.as_deref(), &to.id, &to.name);
        for (c, _) in t.cutting.iter().zip(&rows).filter(|(_, adopted)| **adopted) {
            let same = |o: &&crate::db::Cutting| on(&o.machine, &o.machine_id) && folded(&o.material) == folded(&c.material);
            if t.cutting.iter().filter(same).count() > 1 {
                return Err(format!("{} already has cutting data for {} on {}; remove one of the two first", t.name, c.material, to.name));
            }
        }
        if numbers.contains(&true) && t.numbers.iter().filter(|x| on(&x.machine, &x.machine_id)).count() > 1 {
            return Err(format!("{} already has a number on {}; remove one of the two first", t.name, to.name));
        }
        adopted_numbers.extend(t.numbers.iter().zip(&numbers).filter(|(_, a)| **a).map(|(x, _)| (t.id.clone(), t.name.clone(), x.number)));
    }
    for (id, tool, number) in &adopted_numbers {
        let clash = |t: &&crate::db::LibTool| {
            t.id != *id && t.numbers.iter().any(|x| x.number == *number && is_machine(&x.machine, x.machine_id.as_deref(), &to.id, &to.name))
        };
        if let Some(other) = lib.tools().map(|(_, t)| t).find(clash) {
            return Err(format!("{tool} and {} would both be T{number} on {}; change one of the two first", other.name, to.name));
        }
    }
    if n > 0 {
        relist(&mut lib.machines, &[(name.to_string(), to.name.clone())]);
    }
    Ok(n)
}

/// A name list after renames: an old name becomes the new one, or goes when the new one is
/// listed already.
fn relist(list: &mut Vec<String>, renamed: &[(String, String)]) {
    for (old, new) in renamed {
        let (old_f, new_f) = (folded(old), folded(new));
        if list.iter().any(|n| folded(n) == new_f) {
            if old_f != new_f {
                list.retain(|n| folded(n) != old_f);
            }
        } else if let Some(n) = list.iter_mut().find(|n| folded(n) == old_f) {
            *n = new.clone();
        }
    }
}

/// Whether a row's or tool number's machine is the one with the id `id` and the name `name`: by
/// its id when it has one, else by its name in any case. A row for any machine (no name) is none's.
pub fn is_machine(machine: &str, machine_id: Option<&str>, id: &str, name: &str) -> bool {
    match machine_id {
        Some(have) => have == id,
        None => !machine.trim().is_empty() && folded(machine) == folded(name),
    }
}

/// Whether a cutting row is the material with the id `id` and the names `names`: by its id when
/// it has one, else by its name, compared as the host compares them.
pub fn row_is(c: &crate::db::Cutting, id: &str, names: &[String]) -> bool {
    match c.material_id.as_deref() {
        Some(have) => have == id,
        None => {
            let r = folded(&c.material);
            !r.is_empty() && names.iter().any(|n| folded(n) == r)
        }
    }
}
