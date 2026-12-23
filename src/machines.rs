//! The machine library file format: the machines a job is cut on, kept per user (one file,
//! [`MACHINES_FILE`]) and picked by name or id. A machine is found by its name in any case; two
//! machines can't share one.
//!
//! This mirrors, field for field and rule for rule, what SolidCraft's routing host reads and
//! writes (`crates/feature-routing/src/machine.rs`, CAMCarve/routing-solidcraft, with the parts of
//! `setup.rs` and `laser.rs` a machine holds). A file written here opens there unchanged. If the
//! format changes, this is the file to change with it: the Vault is standalone and must not depend
//! on the routing tree, so the duplication is deliberate.
//!
//! Tools link to a machine by its hidden id ([crate::links]), so a machine is renamed freely.

use std::collections::{BTreeMap, BTreeSet};
use std::hash::{BuildHasher, Hasher};

use serde::{Deserialize, Serialize};

use crate::db::Extra;
use crate::materials::folded;

/// The library's file name in SolidCraft's per-user data folder.
pub const MACHINES_FILE: &str = "machines.json";
/// The format version written.
pub const MACHINES_VERSION: u32 = 1;
/// The most machines the library keeps.
pub const MAX_MACHINES: usize = 200;

const MAX_NAME: usize = 64;
const MAX_NOTES: usize = 4_000;
/// The most of any limit: a travel in mm, a spindle speed in rpm, a feed in mm/min.
const MAX_LIMIT: f64 = 100_000.0;

/// The controller the G-code is written for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Dialect {
    /// GRBL, grblHAL, FluidNC and Buildbotics (Onefinity, Shapeoko, LongMill, X-Carve).
    #[default]
    Grbl,
    /// Mach3, Mach4 and UCCNC.
    Mach,
    /// Masso G3.
    Masso,
    LinuxCnc,
    /// Marlin (MPCNC, LowRider).
    Marlin,
}

impl Dialect {
    /// Its name in messages.
    pub fn name(self) -> &'static str {
        match self {
            Dialect::Grbl => "GRBL",
            Dialect::Mach => "Mach",
            Dialect::Masso => "Masso",
            Dialect::LinuxCnc => "LinuxCNC",
            Dialect::Marlin => "Marlin",
        }
    }
    /// Whether the controller has a tool change command (M6). Only Marlin has none.
    pub fn has_m6(self) -> bool {
        self != Dialect::Marlin
    }
}

/// The units a program is written in.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProgramUnits {
    #[default]
    Mm,
    Inch,
}

/// How a tool change is written: a pause (M0) for a manual change, or a T.. M6.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolChange {
    #[default]
    Pause,
    M6,
}

/// What the program does after starting the spindle, before cutting.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SpindleStart {
    /// Pause (M0): the operator presses Continue once it is up to speed.
    #[default]
    Pause,
    /// Wait `spindle_delay_s` seconds (G4).
    Wait,
    /// Go straight on.
    None,
}

/// A laser's output settings.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct LaserSetup {
    /// The S value for full power (GRBL's $30).
    pub s_max: f64,
    /// M4, power following speed so corners don't burn, rather than M3's constant power.
    pub dynamic_power: bool,
    /// Start with M17 (motors on).
    pub enable_steppers: bool,
    /// Write M8/M9 round toolpaths with air assist on.
    pub air_assist_codes: bool,
    /// Go back to X0 Y0 at the end.
    pub return_home: bool,
    /// Fields this version of the Vault doesn't know, kept as they were.
    #[serde(flatten)]
    pub extra: Extra,
}

impl Default for LaserSetup {
    fn default() -> Self {
        LaserSetup { s_max: 1000.0, dynamic_power: true, enable_steppers: true, air_assist_codes: false, return_home: true, extra: Extra::new() }
    }
}

/// One machine.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct Machine {
    /// Hidden, stable id: jobs, cutting data and tool numbers keep it.
    pub id: String,
    pub name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub notes: String,
    /// It has a spindle (a router).
    pub spindle: bool,
    /// It has a laser. A machine has one, the other or both.
    pub laser: bool,
    pub dialect: Dialect,
    /// The units the program is written in. `None`: the job's units.
    pub units: Option<ProgramUnits>,
    pub tool_change: ToolChange,
    /// After starting the spindle. `None`: wait when a wait was set, else pause.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spindle_start: Option<SpindleStart>,
    /// Wait after starting the spindle, seconds.
    pub spindle_delay_s: f64,
    /// Clearance (Z1): rapid moves happen this far above the material top, mm.
    pub safe_z: f64,
    /// Plunge (Z2): rapid down to this far above the material, then plunge, mm. `None`: plunge
    /// from the clearance height.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plunge_gap: Option<f64>,
    /// Home: where the program starts and, with `return_home`, ends. X and Y from X0 Y0; Z above
    /// the material top, mm.
    pub home_x: f64,
    pub home_y: f64,
    pub home_z: f64,
    pub return_home: bool,
    /// Kept whether or not the machine has a laser.
    pub laser_setup: LaserSetup,
    /// Travels, mm. `None`: not known, so nothing is checked against it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub travel_x: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub travel_y: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub travel_z: Option<f64>,
    /// The fastest the spindle turns, rpm.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_rpm: Option<f64>,
    /// The fastest the machine feeds, mm/min.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_feed: Option<f64>,
    /// The default tool database: a file's name, without `.json`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub library: Option<String>,
    /// That database's hidden id, which the machine links to it by; `library` is the name shown.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub library_id: Option<String>,
    /// Fields this version of the Vault doesn't know (written by a newer SolidCraft), kept as they
    /// were so a save here never drops them.
    #[serde(flatten)]
    pub extra: Extra,
}

impl Default for Machine {
    /// SolidCraft's built-in defaults.
    fn default() -> Self {
        Machine {
            id: String::new(),
            name: String::new(),
            notes: String::new(),
            spindle: false,
            laser: false,
            dialect: Dialect::Grbl,
            units: None,
            tool_change: ToolChange::Pause,
            spindle_start: None,
            spindle_delay_s: 0.0,
            safe_z: 5.0,
            plunge_gap: None,
            home_x: 0.0,
            home_y: 0.0,
            home_z: 20.0,
            return_home: true,
            laser_setup: LaserSetup::default(),
            travel_x: None,
            travel_y: None,
            travel_z: None,
            max_rpm: None,
            max_feed: None,
            library: None,
            library_id: None,
            extra: Extra::new(),
        }
    }
}

/// The library.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct Machines {
    pub version: u32,
    pub machines: Vec<Machine>,
    /// Fields this version of the Vault doesn't know, kept as they were.
    #[serde(flatten)]
    pub extra: Extra,
}

impl Default for Machines {
    fn default() -> Self {
        Machines { version: MACHINES_VERSION, machines: Vec::new(), extra: Extra::new() }
    }
}

impl Machines {
    /// Read and check a library file. One from a newer format version is refused, not mangled.
    pub fn parse(text: &str) -> Result<Machines, String> {
        let db: Machines = serde_json::from_str(text).map_err(|e| format!("the machine library can't be read: {e}"))?;
        if db.version > MACHINES_VERSION {
            return Err(format!("the machine library is format {}, newer than this tool reads ({MACHINES_VERSION})", db.version));
        }
        db.check()?;
        Ok(Machines { version: MACHINES_VERSION, ..db })
    }

    /// The file's text as SolidCraft writes it (pretty JSON, no trailing newline).
    pub fn to_text(&self) -> Result<String, String> {
        serde_json::to_string_pretty(self).map_err(|e| format!("the machine library can't be written: {e}"))
    }

    /// Where a machine is: by id, else by its name (any case).
    pub fn position(&self, key: &str) -> Option<usize> {
        let key = key.trim();
        self.machines.iter().position(|m| m.id == key).or_else(|| self.machines.iter().position(|m| folded(&m.name) == folded(key)))
    }

    /// A machine by id, else by its name (any case).
    pub fn find(&self, key: &str) -> Option<&Machine> {
        self.position(key).and_then(|i| self.machines.get(i))
    }

    /// A new hidden id. It is random, never made from the name as a material's is: a machine
    /// deleted and made again under its old name must not take over the old one's cutting data.
    pub fn new_id(&self) -> String {
        loop {
            let id = random_id();
            if !self.machines.iter().any(|m| m.id == id) {
                return id;
            }
        }
    }

    /// Add the starter machines the library lacks, leaving every machine it has as it is. A
    /// starter whose id is here stays as it is here; one whose name another machine holds is left
    /// out. Returns the names added, and for each left out its name and the machine in its place.
    pub fn restore_starters(&mut self) -> (Vec<String>, Vec<(String, String)>) {
        let (mut added, mut skipped) = (Vec::new(), Vec::new());
        for starter in starter_machines().machines {
            if self.machines.iter().any(|m| m.id == starter.id) {
                continue;
            }
            match self.machines.iter().find(|m| folded(&m.name) == folded(&starter.name)) {
                Some(held) => skipped.push((starter.name, held.name.clone())),
                None => {
                    added.push(starter.name.clone());
                    self.machines.push(starter);
                }
            }
        }
        (added, skipped)
    }

    /// What every library holds to, read or written: SolidCraft's own rules.
    pub fn check(&self) -> Result<(), String> {
        if self.machines.len() > MAX_MACHINES {
            return Err(format!("the library keeps at most {MAX_MACHINES} machines"));
        }
        let mut ids = BTreeSet::new();
        let mut names: BTreeMap<String, &str> = BTreeMap::new();
        for m in &self.machines {
            check_machine(m)?;
            if !ids.insert(m.id.as_str()) {
                return Err(format!("two machines share the id '{}'", m.id));
            }
            if let Some(first) = names.insert(folded(&m.name), &m.name) {
                return Err(format!("the name '{}' is used twice: by {first} and {}", m.name.trim(), m.name));
            }
        }
        Ok(())
    }
}

fn check_machine(m: &Machine) -> Result<(), String> {
    if m.id.trim().is_empty() {
        return Err("every machine needs an id".into());
    }
    if m.name.trim().is_empty() {
        return Err("every machine needs a name".into());
    }
    if m.name.chars().count() > MAX_NAME {
        return Err(format!("a machine's name is at most {MAX_NAME} characters"));
    }
    check_settings(m).map_err(|e| format!("{}: {e}", m.name))
}

/// The rules for one machine's settings; the caller puts its name in front.
fn check_settings(m: &Machine) -> Result<(), String> {
    if m.notes.chars().count() > MAX_NOTES {
        return Err(format!("the notes are at most {MAX_NOTES} characters"));
    }
    if !m.spindle && !m.laser {
        return Err("a machine has a spindle, a laser or both".into());
    }
    if !(m.safe_z.is_finite() && m.safe_z > 0.0) {
        return Err("safe Z must be above the material (more than 0)".into());
    }
    if let Some(z2) = m.plunge_gap {
        if !(z2.is_finite() && z2 >= 0.0) {
            return Err("the plunge gap (Z2) can't be below the material".into());
        }
        if z2 > m.safe_z {
            return Err("the plunge gap (Z2) must not be above the clearance (Z1)".into());
        }
    }
    if !(m.home_z.is_finite() && m.home_z > 0.0) {
        return Err("home Z must be above the material (more than 0)".into());
    }
    if !(m.home_x.is_finite() && m.home_y.is_finite()) {
        return Err("the home position must be numbers".into());
    }
    if m.tool_change == ToolChange::M6 && !m.dialect.has_m6() {
        return Err(format!("{} has no tool change command (M6): choose Pause for tool changes", m.dialect.name()));
    }
    if !(0.0..=600.0).contains(&m.spindle_delay_s) {
        return Err("the spindle wait must be 0 to 600 seconds".into());
    }
    if !(1.0..=100_000.0).contains(&m.laser_setup.s_max) {
        return Err("the laser's full-power S must be 1 to 100000".into());
    }
    for (v, what) in [
        (m.travel_x, "the X travel must be above 0 and at most 100000 mm"),
        (m.travel_y, "the Y travel must be above 0 and at most 100000 mm"),
        (m.travel_z, "the Z travel must be above 0 and at most 100000 mm"),
        (m.max_rpm, "the maximum spindle speed must be above 0 and at most 100000 rpm"),
        (m.max_feed, "the maximum feed must be above 0 and at most 100000 mm/min"),
    ] {
        if v.is_some_and(|v| !(v > 0.0 && v <= MAX_LIMIT)) {
            return Err(what.into());
        }
    }
    if let Some(lib) = m.library.as_deref().map(str::trim) {
        if lib.is_empty() {
            return Err("the tool library's name can't be empty".into());
        }
        if lib.contains(['/', '\\']) {
            return Err("the tool library is a file's name, not a path".into());
        }
        if lib.to_ascii_lowercase().ends_with(".json") {
            return Err("the tool library's name is given without .json".into());
        }
    }
    Ok(())
}

/// The machines a new library is made with: SolidCraft's own, a router and a laser.
pub fn starter_machines() -> Machines {
    Machines::parse(crate::starter::MACHINES).expect("the built-in starter machines read")
}

/// The digits an id is written in, 5 bits each, as SolidCraft writes its own.
const ID_DIGITS: &[u8; 32] = b"0123456789abcdefghjkmnpqrstvwxyz";

/// A version 4 UUID in SolidCraft's spelling: 26 base-32 digits. The standard library's hash keys come from the
/// system's random source, on every platform the Vault builds for, so no dependency is needed;
/// the clock is mixed in besides.
fn random_id() -> String {
    let word = |salt: u64| {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u64(salt);
        h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or_default());
        h.finish()
    };
    let bits = (u128::from(word(1)) << 64) | u128::from(word(2));
    let bits = (bits & !(0xf << 76)) | (0x4 << 76);
    let bits = (bits & !(0x3 << 62)) | (0x2 << 62);
    (0..26).rev().map(|i| char::from(ID_DIGITS[(bits >> (5 * i)) as usize & 31])).collect()
}
