//! SolidCraft Routing's tool library file format.
//!
//! This mirrors, field for field and default for default, what SolidCraft Routing writes and
//! reads (`crates/feature-routing/src/library.rs`, which took the format over from Carvepath
//! 0.5.0's engine). A file written here opens in SolidCraft Routing's Tool Library panel, and vice
//! versa. If SolidCraft Routing ever changes the format, this is the file to change with it —
//! hence the deliberate duplication: this tool is standalone and does not, and must not, depend on
//! SolidCraft's tree.
//!
//! The file is one JSON object: a version, the material and machine names used across the
//! database, and groups of tools. Every tool keeps its exact geometry, cutting data (pass depth,
//! stepover, speeds and feeds) per material and machine, and its tool number per machine.

use serde::{Deserialize, Serialize};

/// Unknown fields, kept and written back unchanged.
pub type Extra = serde_json::Map<String, serde_json::Value>;

/// The format version written; older files are read and upgraded, newer ones refused.
pub const VERSION: u32 = 1;
/// The file the command line works on when none is named.
pub const DEFAULT_FILE: &str = "solidcraft-tools.json";
/// The name the Carvepath plugins gave their default database. With no file named, the command
/// line works on this one when it is there and [`DEFAULT_FILE`] is not.
pub const OLD_DEFAULT_FILE: &str = "carvepath-tools.json";

/// What a cutter is, by shape. The words are the ones SolidCraft Routing writes (serde snake_case).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolKind {
    EndMill,
    BallNose,
    /// An end mill with rounded corners (`corner_radius`).
    BullNose,
    /// A conical cutter with a ball tip (`tip_radius`, `angle_deg` the included taper angle).
    TaperedBallNose,
    VBit,
    Drill,
    ThreadMill,
    /// A laser: `diameter` is its kerf. Its cutting rows carry `power_pct`, `passes` and
    /// `air_assist`, and need no flutes, rpm, plunge or pass depth.
    Laser,
}

impl ToolKind {
    pub const ALL: [ToolKind; 8] = [
        ToolKind::EndMill,
        ToolKind::BallNose,
        ToolKind::BullNose,
        ToolKind::TaperedBallNose,
        ToolKind::VBit,
        ToolKind::Drill,
        ToolKind::ThreadMill,
        ToolKind::Laser,
    ];

    pub fn word(self) -> &'static str {
        match self {
            ToolKind::EndMill => "end_mill",
            ToolKind::BallNose => "ball_nose",
            ToolKind::BullNose => "bull_nose",
            ToolKind::TaperedBallNose => "tapered_ball_nose",
            ToolKind::VBit => "v_bit",
            ToolKind::Drill => "drill",
            ToolKind::ThreadMill => "thread_mill",
            ToolKind::Laser => "laser",
        }
    }

    pub fn parse(word: &str) -> Result<ToolKind, String> {
        ToolKind::ALL
            .into_iter()
            .find(|k| k.word() == word.trim())
            .ok_or_else(|| format!("'{word}' is not a tool kind; one of: {}", ToolKind::WORDS.join(", ")))
    }

    /// The kind in words, for messages.
    pub fn label(self) -> &'static str {
        match self {
            ToolKind::EndMill => "end mill",
            ToolKind::BallNose => "ball nose",
            ToolKind::BullNose => "bull nose",
            ToolKind::TaperedBallNose => "tapered ball nose",
            ToolKind::VBit => "V-bit",
            ToolKind::Drill => "drill",
            ToolKind::ThreadMill => "thread mill",
            ToolKind::Laser => "laser",
        }
    }

    pub const WORDS: [&'static str; 8] = ["end_mill", "ball_nose", "bull_nose", "tapered_ball_nose", "v_bit", "drill", "thread_mill", "laser"];
}

/// The units a tool's sizes and feeds are shown and typed in. The database itself always keeps
/// millimetres; this only records how the tool's own numbers were meant to be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Units {
    #[default]
    Mm,
    In,
}

impl Units {
    pub fn word(self) -> &'static str {
        match self {
            Units::Mm => "mm",
            Units::In => "in",
        }
    }

    pub fn parse(word: &str) -> Result<Units, String> {
        match word.trim() {
            "mm" => Ok(Units::Mm),
            "in" | "inch" | "inches" => Ok(Units::In),
            other => Err(format!("'{other}' is not a unit; use mm or in")),
        }
    }
}

/// Pass depth, stepover, speeds and feeds for one material on one machine.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct Cutting {
    /// The material's name: the label SolidCraft Routing reads.
    pub material: String,
    /// The material's hidden id in the material database (SolidCraft writes it): when set, the
    /// row is that material's whatever it is named now; a row without one goes by its name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub material_id: Option<String>,
    /// The machine's name: the label SolidCraft Routing reads.
    pub machine: String,
    /// The machine's hidden id in SolidCraft's machine library, as `material_id`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub machine_id: Option<String>,
    /// Deepest cut per pass, mm.
    pub pass_depth: f64,
    /// Stepover, a fraction of the diameter; a tapered ball nose's, of its ball tip's diameter
    /// (2 x tip_radius), as SolidCraft Routing reads it.
    pub stepover: f64,
    pub rpm: f64,
    /// Feed and plunge rates, mm/min.
    pub feed: f64,
    pub plunge_feed: f64,
    /// Laser: power, % of full (`feed` is its speed).
    #[serde(skip_serializing_if = "is_zero")]
    pub power_pct: f64,
    /// Laser: passes round each shape.
    #[serde(skip_serializing_if = "is_zero_u32")]
    pub passes: u32,
    /// Laser: air assist on.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub air_assist: bool,
    /// Fields this version of the Vault doesn't know (written by a newer SolidCraft), kept as they
    /// were so a save here never drops them.
    #[serde(flatten)]
    pub extra: Extra,
}

fn is_zero(v: &f64) -> bool {
    *v == 0.0
}

fn is_zero_u32(v: &u32) -> bool {
    *v == 0
}

impl Cutting {
    /// Whether this row can cut — SolidCraft Routing's own checks, for the tool's kind. A router row
    /// needs positive speeds, feeds and pass depth (SolidCraft Routing's own check), and a stepover
    /// above 0 and at most the whole diameter, which SolidCraft Routing doesn't check. A laser row needs
    /// its speed above 0 and a power above 0 and at most 100% — nothing spins or plunges, so
    /// rpm, plunge and pass depth mean nothing for it and the router strictness does not apply.
    pub fn validate(&self, kind: ToolKind) -> Result<(), String> {
        if kind == ToolKind::Laser {
            if !(self.feed > 0.0 && self.power_pct > 0.0 && self.power_pct <= 100.0) {
                return Err("a laser needs a speed above 0 and a power above 0 and at most 100%".into());
            }
            return Ok(());
        }
        if !(self.feed > 0.0 && self.plunge_feed > 0.0 && self.rpm > 0.0 && self.pass_depth > 0.0) {
            return Err("feeds, speed and pass depth must be above 0".into());
        }
        if !(self.stepover > 0.0 && self.stepover <= 1.0) {
            return Err(format!("the stepover is a fraction of the diameter, above 0 and at most 1, not {}", self.stepover));
        }
        Ok(())
    }
}

impl Default for Cutting {
    fn default() -> Self {
        Cutting {
            material: String::new(),
            material_id: None,
            machine: String::new(),
            machine_id: None,
            pass_depth: 1.5,
            stepover: 0.4,
            rpm: 18000.0,
            feed: 1000.0,
            plunge_feed: 300.0,
            power_pct: 0.0,
            passes: 0,
            air_assist: false,
            extra: Extra::new(),
        }
    }
}

/// A tool number on one machine.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize, Serialize)]
pub struct Number {
    pub machine: String,
    /// The machine's hidden id, as [`Cutting::machine_id`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine_id: Option<String>,
    pub number: u32,
    /// Fields this version of the Vault doesn't know (written by a newer SolidCraft), kept as they
    /// were so a save here never drops them.
    #[serde(flatten)]
    pub extra: Extra,
}

impl Number {
    /// Whether two numbers are on one machine: by the machines' ids when both have one, else by
    /// their names in any case, as SolidCraft Routing tells machines apart.
    pub fn same_machine(&self, other: &Number) -> bool {
        let id = |n: &Number| n.machine_id.clone().filter(|id| !id.trim().is_empty());
        match (id(self), id(other)) {
            (Some(a), Some(b)) => a == b,
            _ => crate::materials::folded(&self.machine) == crate::materials::folded(&other.machine),
        }
    }

    pub fn new(machine: impl Into<String>, number: u32) -> Number {
        Number { machine: machine.into(), machine_id: None, number, extra: Extra::new() }
    }
}

/// What a cutter is: its type and exact shape. Sizes in mm, angle in degrees.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct Geometry {
    pub kind: ToolKind,
    /// Cutting diameter, mm (V-bit: its widest; tapered ball nose: where the taper ends).
    pub diameter: f64,
    /// V-bit or tapered ball nose: included angle, degrees.
    pub angle_deg: f64,
    /// V-bit flat tip diameter, mm.
    pub tip_diameter: f64,
    /// Tapered ball nose tip radius, mm.
    pub tip_radius: f64,
    /// Bull nose corner radius, mm.
    pub corner_radius: f64,
    pub flutes: u32,
    /// Cutting length, mm (0: not known).
    pub flute_length: f64,
    /// Fields this version of the Vault doesn't know (written by a newer SolidCraft), kept as they
    /// were so a save here never drops them.
    #[serde(flatten)]
    pub extra: Extra,
}

impl Geometry {
    /// Whether this is a shape a cutter can have. Stricter than SolidCraft Routing's `check` (which asks
    /// only for a diameter and a flute — and for a laser, neither): a 0° V-bit or a tip wider
    /// than the tool would give toolpaths that are wrong without anything saying so. A laser
    /// needs no flute, as SolidCraft Routing's laser branch says.
    pub fn validate(&self) -> Result<(), String> {
        let finite_non_neg = [
            ("the diameter", self.diameter),
            ("the angle", self.angle_deg),
            ("the tip diameter", self.tip_diameter),
            ("the tip radius", self.tip_radius),
            ("the corner radius", self.corner_radius),
            ("the flute length", self.flute_length),
        ];
        for (what, v) in finite_non_neg {
            if !(v.is_finite() && v >= 0.0) {
                return Err(format!("{what} must be a number of 0 or more, not {v}"));
            }
        }
        if self.diameter <= 0.0 {
            return Err("the diameter must be above 0".into());
        }
        // A laser has no flutes: SolidCraft Routing's laser branch skips the flute rule, and its starter
        // laser passes `check` with flutes 0.
        if self.flutes == 0 && self.kind != ToolKind::Laser {
            return Err("it needs at least one flute".into());
        }
        let d = self.diameter;
        match self.kind {
            ToolKind::VBit | ToolKind::TaperedBallNose if !(self.angle_deg > 0.0 && self.angle_deg < 180.0) => {
                Err(format!("a {}'s included angle must be between 0 and 180°, not {}", self.kind.label(), self.angle_deg))
            }
            ToolKind::Drill if !(self.angle_deg > 0.0 && self.angle_deg <= 180.0) => {
                Err(format!("a drill's point angle must be above 0 and at most 180°, not {}", self.angle_deg))
            }
            ToolKind::VBit if self.tip_diameter >= d => Err(format!("the tip diameter ({}) must be less than the diameter ({d})", self.tip_diameter)),
            ToolKind::TaperedBallNose if self.tip_radius * 2.0 >= d => {
                Err(format!("the tip radius ({}) must be less than half the diameter ({d})", self.tip_radius))
            }
            ToolKind::BullNose if self.corner_radius * 2.0 > d => {
                Err(format!("the corner radius ({}) can be at most half the diameter ({d})", self.corner_radius))
            }
            _ => Ok(()),
        }
    }
}

impl Default for Geometry {
    fn default() -> Self {
        Geometry {
            kind: ToolKind::EndMill,
            diameter: 6.35,
            angle_deg: 90.0,
            tip_diameter: 0.0,
            tip_radius: 0.0,
            corner_radius: 0.0,
            flutes: 2,
            flute_length: 0.0,
            extra: Extra::new(),
        }
    }
}

/// One tool: identity, geometry, cutting data per material and machine, and numbers per machine.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
#[derive(Default)]
pub struct LibTool {
    /// Stable id: SolidCraft's designs link to it. Never reuse one.
    pub id: String,
    pub name: String,
    pub notes: String,
    pub geometry: Geometry,
    pub cutting: Vec<Cutting>,
    pub numbers: Vec<Number>,
    /// The units its sizes and feeds are shown and typed in (the database keeps mm). Absent:
    /// worked out from the name, so a "1/4 in" tool reads as inches.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub units: Option<Units>,
    /// Fields this version of the Vault doesn't know (written by a newer SolidCraft), kept as they
    /// were so a save here never drops them.
    #[serde(flatten)]
    pub extra: Extra,
}

impl LibTool {
    /// The units its sizes are shown in: its own, else inches when its name says so. The
    /// same heuristic as SolidCraft Routing's `LibTool::units`, kept for display only.
    pub fn units_shown(&self) -> Units {
        self.units.unwrap_or_else(|| {
            let n = format!(" {} ", self.name.to_lowercase());
            if n.contains(" in ") || n.contains('"') || n.contains("inch") {
                Units::In
            } else {
                Units::Mm
            }
        })
    }

    /// The cutting data for a material on a machine: that pair, else that material on any
    /// machine, else the first entry, else defaults. SolidCraft Routing's own lookup differs: it also
    /// goes by ids and by the material a material cuts like, and never cuts with another material's
    /// row.
    pub fn cutting_for(&self, material: &str, machine: &str) -> Cutting {
        let eq = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
        self.cutting
            .iter()
            .find(|c| eq(&c.material, material) && eq(&c.machine, machine))
            .or_else(|| self.cutting.iter().find(|c| eq(&c.material, material)))
            .or_else(|| self.cutting.first())
            .cloned()
            .unwrap_or_default()
    }

    pub fn number_on(&self, machine: &str) -> Option<u32> {
        self.numbers.iter().find(|n| n.machine.eq_ignore_ascii_case(machine)).map(|n| n.number)
    }

    /// This tool's number on the machine `on` is for (see [`Number::same_machine`]).
    pub fn number_beside(&self, on: &Number) -> Option<u32> {
        self.numbers.iter().find(|n| n.same_machine(on)).map(|n| n.number)
    }

    /// Carries this number on any machine, for resolving a bare "T9" with no machine given.
    pub fn has_number(&self, number: u32) -> bool {
        self.numbers.iter().any(|n| n.number == number)
    }

    /// The first number on any machine, for listing.
    pub fn first_number(&self) -> Option<u32> {
        self.numbers.first().map(|n| n.number)
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
#[derive(Default)]
pub struct Group {
    pub name: String,
    pub tools: Vec<LibTool>,
    /// Fields this version of the Vault doesn't know (written by a newer SolidCraft), kept as they
    /// were so a save here never drops them.
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct Library {
    pub version: u32,
    pub materials: Vec<String>,
    pub machines: Vec<String>,
    pub groups: Vec<Group>,
    /// Fields this version of the Vault doesn't know (written by a newer SolidCraft), kept as they
    /// were so a save here never drops them.
    #[serde(flatten)]
    pub extra: Extra,
}

impl Default for Library {
    fn default() -> Self {
        Library { version: VERSION, materials: Vec::new(), machines: Vec::new(), groups: Vec::new(), extra: Extra::new() }
    }
}

/// The top-level field SolidCraft keeps a tool database's hidden id in: a design and a machine
/// link to the database by it, so its file can be renamed. Two files must never share one.
pub const LIBRARY_ID: &str = "id";

impl Library {
    /// The hidden id SolidCraft gave this database, when it has one.
    pub fn hidden_id(&self) -> Option<&str> {
        self.extra.get(LIBRARY_ID).and_then(serde_json::Value::as_str).filter(|id| !id.trim().is_empty())
    }

    /// The same database with a hidden id: its own, or a new one when it has none.
    pub fn with_hidden_id(mut self) -> Result<Library, String> {
        if self.hidden_id().is_none() {
            self.extra.insert(LIBRARY_ID.to_string(), crate::ids::new_id()?.into());
        }
        Ok(self)
    }

    /// The same database without its hidden id: what a copy is written as. SolidCraft gives a
    /// database with none a fresh id the next time it opens it.
    pub fn without_hidden_id(&self) -> Library {
        let mut lib = self.clone();
        lib.extra.remove(LIBRARY_ID);
        lib
    }

    /// Every tool with its group.
    pub fn tools(&self) -> impl Iterator<Item = (&Group, &LibTool)> {
        self.groups.iter().flat_map(|g| g.tools.iter().map(move |t| (g, t)))
    }

    /// A tool by id, by name (any case), or by its number on `machine` ("1", "T1", "t1", "#1").
    /// The same resolution SolidCraft Routing's panel uses, so a key that works there works here.
    pub fn find(&self, key: &str, machine: &str) -> Option<&LibTool> {
        let key = key.trim();
        let by = |f: &dyn Fn(&LibTool) -> bool| self.tools().map(|(_, t)| t).find(|t| f(t));
        by(&|t| t.id == key)
            .or_else(|| by(&|t| t.name.eq_ignore_ascii_case(key)))
            .or_else(|| key.trim_start_matches(['T', 't', '#']).parse::<u32>().ok().and_then(|n| by(&|t| t.number_on(machine) == Some(n))))
    }

    pub fn find_mut(&mut self, id: &str) -> Option<&mut LibTool> {
        self.groups.iter_mut().flat_map(|g| g.tools.iter_mut()).find(|t| t.id == id)
    }

    /// Remove a tool by id; true when there was one.
    pub fn remove(&mut self, id: &str) -> bool {
        for g in &mut self.groups {
            let before = g.tools.len();
            g.tools.retain(|t| t.id != id);
            if g.tools.len() != before {
                return true;
            }
        }
        false
    }

    /// The group with this name (in any case, so "end mills" finds "End Mills"), or a new
    /// empty one appended under that name.
    pub fn group_mut(&mut self, name: &str) -> &mut Group {
        let idx = match self.groups.iter().position(|g| g.name == name).or_else(|| self.groups.iter().position(|g| g.name.eq_ignore_ascii_case(name)))
        {
            Some(i) => i,
            None => {
                self.groups.push(Group { name: name.to_string(), ..Group::default() });
                self.groups.len() - 1
            }
        };
        &mut self.groups[idx]
    }

    /// Note a material or machine name, if it isn't there yet (kept in order of first use).
    pub fn note(&mut self, material: bool, name: &str) {
        let name = name.trim();
        if name.is_empty() {
            return;
        }
        let list = if material { &mut self.materials } else { &mut self.machines };
        if !list.iter().any(|m| m.eq_ignore_ascii_case(name)) {
            list.push(name.to_string());
        }
    }

    /// Read a database file; an empty or missing file is an empty library. A file from a newer
    /// format version is refused, not mangled.
    pub fn parse(text: &str) -> Result<Library, String> {
        if text.trim().is_empty() {
            return Ok(Library::default());
        }
        let mut lib: Library = serde_json::from_str(text).map_err(|e| format!("the tool database can't be read: {e}"))?;
        if lib.version > VERSION {
            return Err(format!("the tool database is format {}, newer than this tool reads ({VERSION})", lib.version));
        }
        lib.version = VERSION;
        Ok(lib)
    }

    /// The file's text, byte-identical in shape to what SolidCraft Routing writes (pretty JSON, no
    /// trailing newline).
    pub fn to_text(&self) -> Result<String, String> {
        serde_json::to_string_pretty(self).map_err(|e| format!("the database can't be written: {e}"))
    }

    /// The checks SolidCraft Routing's own `Library::check` makes. Anything that would make SolidCraft Routing
    /// refuse the file is caught here, before it is written.
    pub fn check(&self) -> Result<(), String> {
        let mut ids = std::collections::BTreeSet::new();
        for (_, t) in self.tools() {
            if t.name.trim().is_empty() {
                return Err("every tool needs a name".into());
            }
            if !ids.insert(t.id.as_str()) {
                return Err(format!("two tools share the id '{}'", t.id));
            }
            let g = &t.geometry;
            if g.diameter <= 0.0 || g.diameter.is_nan() {
                return Err(format!("{}: the diameter must be above 0", t.name));
            }
            if g.kind == ToolKind::Laser {
                // SolidCraft Routing's laser branch: a row needs its speed above 0 and a power above 0
                // and at most 100%. The flute rule and the router fields below do not apply to
                // a laser — it has no flutes, and nothing spins or plunges.
                for c in &t.cutting {
                    if let Err(e) = c.validate(ToolKind::Laser) {
                        return Err(format!("{} ({}, {}): {e}", t.name, c.material, c.machine));
                    }
                }
                continue;
            }
            if g.flutes == 0 {
                return Err(format!("{}: it needs at least one flute", t.name));
            }
            for c in &t.cutting {
                if !(c.feed > 0.0 && c.plunge_feed > 0.0 && c.rpm > 0.0 && c.pass_depth > 0.0) {
                    return Err(format!("{} ({}, {}): feeds, speed and pass depth must be above 0", t.name, c.material, c.machine));
                }
            }
        }
        Ok(())
    }

    /// Everything questionable that `check` lets through, because SolidCraft Routing itself accepts it:
    /// shapes no cutter has, cutting data that can't cut, two tools under one name, and two
    /// tools under one number on a machine. `camcarve-vault check` reports these; the Vault refuses to
    /// make any of them, but leaves existing ones for the user to fix.
    pub fn warnings(&self) -> Vec<String> {
        let mut out = Vec::new();
        let mut names: Vec<(String, &str)> = Vec::new();
        let mut numbers: Vec<(&Number, &str)> = Vec::new();
        for (_, t) in self.tools() {
            if let Err(e) = t.geometry.validate() {
                out.push(format!("{}: {e}", t.name));
            }
            for c in &t.cutting {
                // Each row is judged by its tool's kind: a laser's speed and power, a router's
                // feeds, speed, pass depth and stepover. Passes beyond the 1 to 100 SolidCraft Routing's
                // tool commands take are left as the file has them — a page or an edit sends a
                // row back as it is — but reported, for the user to put right.
                if let Err(e) = c.validate(t.geometry.kind) {
                    out.push(format!("{} ({}, {}): {e}", t.name, c.material, c.machine));
                }
                if c.passes > 100 {
                    out.push(format!("{} ({}, {}): passes run from 1 to 100 in SolidCraft Routing, not {}", t.name, c.material, c.machine, c.passes));
                }
            }
            let lower = t.name.to_lowercase();
            if let Some((_, first)) = names.iter().find(|(n, _)| *n == lower) {
                out.push(format!("'{}' and '{}' share a name; SolidCraft Routing finds only the first by name", first, t.id));
            } else {
                names.push((lower, &t.id));
            }
            for (i, n) in t.numbers.iter().enumerate() {
                if t.numbers[..i].iter().any(|m| m.same_machine(n)) {
                    out.push(format!("{}: two numbers on {}; SolidCraft Routing uses only the first", t.name, n.machine));
                    continue;
                }
                if let Some((_, other)) = numbers.iter().find(|(o, _)| o.number == n.number && o.same_machine(n)) {
                    out.push(format!("T{} on {} is both '{}' and '{}'", n.number, n.machine, other, t.name));
                } else {
                    numbers.push((n, &t.name));
                }
            }
        }
        out
    }

    pub fn tool_count(&self) -> usize {
        self.groups.iter().map(|g| g.tools.len()).sum()
    }
}
