//! The CAMCarve Vault command line: load a database, run one command, check, and write it back atomically.
//!
//! Exit codes: 0 success, 1 an error (missing file, bad spec, refused change), 2 usage.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use camcarve_vault::db::{Cutting, Library, ToolKind, Units, DEFAULT_FILE};
use camcarve_vault::ops::{self, ToolSpec};

const USAGE: &str = "\
CAMCarve Vault — manage Carvepath tool databases and their materials

usage:
  camcarve-vault init    [FILE] [--empty] [--force]     make a new database (starter set, or --empty)
  camcarve-vault list    [FILE] [--group G] [--machine M] [--json]
                                                        list tools
  camcarve-vault show    [FILE] KEY [--machine M]       one tool in full
  camcarve-vault add     [FILE] --name NAME [options]   add a tool
  camcarve-vault edit    [FILE] KEY [options]           change a tool; only given options change
  camcarve-vault delete  [FILE] KEY [--machine M]       remove a tool
  camcarve-vault copy    [FILE] KEY [--as NAME] [--group G] [--machine M]
                                                        copy a tool (default name: \"NAME copy\";
                                                        default group: the original's)
  camcarve-vault import  [FILE] OTHER.json [--group G]  merge another database in
  camcarve-vault import  [FILE] TOOLS.vtdb [--group G] [--machine M]
                                                        merge a Vectric (VCarve, Aspire) tool database
                                                        in; --machine M puts its numbers and cutting
                                                        data on your machine M
  camcarve-vault export  [FILE] OUT.json [--group G] [--tool KEY] [--machine M] [--force]
                                                        write a copy, whole or filtered (--force
                                                        replaces an existing OUT.json)
  camcarve-vault check   [FILE] [--materials FILE]      validate without changing; lists warnings,
                                                         and with the folder's material database,
                                                         where the two files disagree

material commands — the folder's materials.json, or --materials FILE:
  camcarve-vault material list [--materials FILE] [--json]
                                                         list the materials, with how much of the
                                                         folder's tool databases use them
  camcarve-vault material add [--materials FILE] --name NAME [options]
                                                         add a material; makes the file with the
                                                         starter set if the folder has none yet
  camcarve-vault material edit [--materials FILE] KEY [options] [--no-cuts-like]
                                                         change a material; only given options change
  camcarve-vault material copy [--materials FILE] KEY [--as NAME]
                                                         copy a material (default name: \"NAME copy\")
  camcarve-vault material delete [--materials FILE] KEY
                                                         remove a material from materials.json, and
                                                         say what the tool databases still hold
  camcarve-vault material restore-starters [--materials FILE]
                                                         make the database with the starter set, or
                                                         add the starters it lacks

options for material add and edit:
  --name NAME            material name (add: required; edit: rename)
  --category CAT         one of: wood, plastic, metal, foam, composite, other
  --other-name NAME      another name that finds it, repeatable (replaces the whole set)
  --thickness T          a sheet thickness, repeatable (replaces the whole set): a number is
                         mm; inches may be typed as a fraction or decimal with in or \"
                         (3/4in, 0.75in, 19mm) — kept as mm
  --notes TEXT           free-form notes
  --warning TEXT         a hazard to show when it is picked
  --laser YES|NO|UNKNOWN whether a laser may cut it
  --cuts-like KEY        the material this one cuts like, by id or name

options for add and edit:
  --name NAME            tool name (add: required; edit: rename, keeps the id)
  --group GROUP          group to put it in (add: default \"Ungrouped\"; edit: moves the tool)
  --notes TEXT           free-form notes
  --units mm|in          the units its sizes are shown in (edit: --no-units clears)
  --kind KIND            one of: end_mill, ball_nose, bull_nose, tapered_ball_nose,
                         v_bit, drill, thread_mill, laser
  --diameter MM          cutting diameter (v_bit: widest; tapered ball nose: taper end)
  --angle DEGREES        included angle (v-bit, tapered ball nose, drill point)
  --tip-diameter MM      v-bit flat tip diameter
  --tip-radius MM        tapered ball nose tip radius
  --corner-radius MM     bull nose corner radius
  --flutes N             cutting flutes
  --flute-length MM      cutting length (0: not known)
  --cutting SPEC         cutting data, repeatable:
                         material,machine,pass_depth,stepover,rpm,feed,plunge_feed
                         (leave trailing fields empty for defaults). A laser's row
                         carries three more fields — its power, passes and air
                         assist (yes or no), refused on a cutter's row; a laser
                         needs its speed, and an empty power takes 100% and empty
                         passes 1, as Carvepath gives a new laser's — a power or
                         passes typed as 0 is refused:
                         --cutting \"MDF,My laser,,,,300,,100,2,yes\"
  --number SPEC          tool number, repeatable: machine,number (1..=9999)

a tool is named by KEY: its id, its name (any case), or its number on --machine
(\"7\", \"T7\", \"#7\"). FILE defaults to ./carvepath-tools.json. A material is named by
KEY: its id, its name, or one of its other names (any case); the material database
defaults to ./materials.json — the file a folder holds beside its tool databases.

examples:
  camcarve-vault init shop.json
  camcarve-vault add shop.json --name \"6 mm upcut\" --group EndMills --diameter 6 --flutes 2 \\
      --cutting \"MDF,My router,1.2,0.4,18000,2400,700\"
  camcarve-vault add shop.json --name \"10 W laser\" --kind laser --diameter 0.1 --flutes 0 \\
      --cutting \"MDF,My laser,,,,300,,100,2,yes\"
  camcarve-vault list shop.json --machine \"My router\"
  camcarve-vault edit shop.json T7 --diameter 6.35 --units mm
  camcarve-vault material add --name \"Baltic birch\" --category wood --thickness 12 --thickness 3/4in
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(code) => code,
        Err(msg) => {
            eprintln!("camcarve-vault: {msg}");
            ExitCode::FAILURE
        }
    }
}

// ------------------------------------------------------------------ arguments ----

/// The flags one command takes: those with a value, and switches (no value).
struct Flags {
    values: &'static [&'static str],
    switches: &'static [&'static str],
    /// The most positional arguments (FILE, KEY, OTHER.json, …).
    positionals: usize,
}

const TOOL_VALUES: [&str; 14] = [
    "name",
    "group",
    "notes",
    "units",
    "kind",
    "diameter",
    "angle",
    "tip-diameter",
    "tip-radius",
    "corner-radius",
    "flutes",
    "flute-length",
    "cutting",
    "number",
];

/// What each command takes. Anything else is a usage error: a mistyped `--diamter 3` must not
/// quietly add a 6.35 mm tool.
fn flags_for(command: &str) -> Option<Flags> {
    const EDIT_VALUES: [&str; 15] = [
        "name",
        "group",
        "notes",
        "units",
        "kind",
        "diameter",
        "angle",
        "tip-diameter",
        "tip-radius",
        "corner-radius",
        "flutes",
        "flute-length",
        "cutting",
        "number",
        "machine",
    ];
    let f = |values, switches, positionals| Some(Flags { values, switches, positionals });
    match command {
        "init" => f(&[], &["empty", "force"], 1),
        "list" => f(&["group", "machine"], &["json"], 1),
        "show" => f(&["machine"], &[], 2),
        "add" => f(&TOOL_VALUES, &[], 1),
        "edit" => f(&EDIT_VALUES, &["no-units"], 2),
        "delete" | "rm" => f(&["machine"], &[], 2),
        "copy" => f(&["as", "group", "machine"], &[], 2),
        "import" => f(&["group", "machine"], &[], 2),
        "export" => f(&["group", "tool", "machine"], &["force"], 2),
        "check" => f(&["materials"], &[], 1),
        _ => None,
    }
}

/// What `material <sub>` takes. Anything else is a usage error, like the tools' flags.
fn material_flags(sub: &str) -> Option<Flags> {
    const MAT_VALUES: [&str; 9] = ["name", "category", "other-name", "thickness", "notes", "warning", "laser", "cuts-like", "materials"];
    let f = |values, switches, positionals| Some(Flags { values, switches, positionals });
    match sub {
        "list" => f(&["materials"], &["json"], 0),
        "add" => f(&MAT_VALUES, &[], 0),
        "edit" => f(&MAT_VALUES, &["no-cuts-like"], 1),
        "copy" => f(&["materials", "as"], &[], 1),
        "delete" => f(&["materials"], &[], 1),
        "restore-starters" => f(&["materials"], &[], 0),
        _ => None,
    }
}

/// Positional arguments plus flags, in order of appearance. A value flag is `--name value` or
/// `--name=value`; a switch is a bare `--name`.
struct Cli {
    positionals: Vec<String>,
    flags: Vec<(String, Option<String>)>,
}

impl Cli {
    fn parse(command: &str, args: &[String], spec: &Flags) -> Result<Cli, String> {
        let mut cli = Cli { positionals: Vec::new(), flags: Vec::new() };
        let mut i = 0;
        while i < args.len() {
            let a = &args[i];
            i += 1;
            let Some(rest) = a.strip_prefix("--") else {
                cli.positionals.push(a.clone());
                continue;
            };
            let (name, inline) = match rest.split_once('=') {
                Some((n, v)) => (n, Some(v.to_string())),
                None => (rest, None),
            };
            if spec.switches.contains(&name) {
                if inline.is_some() {
                    return Err(format!("--{name} takes no value"));
                }
                cli.flags.push((name.to_string(), None));
            } else if spec.values.contains(&name) {
                let value = match inline {
                    Some(v) => v,
                    // A following flag is not a value: `--diameter --flutes 3` is a mistake.
                    None => match args.get(i).filter(|v| !v.starts_with("--")) {
                        Some(v) => {
                            i += 1;
                            v.clone()
                        }
                        None => return Err(format!("--{name} needs a value")),
                    },
                };
                cli.flags.push((name.to_string(), Some(value)));
            } else {
                return Err(format!("`{command}` has no option --{name}"));
            }
        }
        if cli.positionals.len() > spec.positionals {
            let extra = &cli.positionals[spec.positionals..];
            return Err(format!(
                "`{command}` didn't expect {}; quote a value with spaces, e.g. --name \"6 mm upcut\"",
                extra.iter().map(|e| format!("'{e}'")).collect::<Vec<_>>().join(", ")
            ));
        }
        Ok(cli)
    }

    fn get(&self, name: &str) -> Option<&str> {
        self.flags.iter().rev().find(|(n, _)| n == name).and_then(|(_, v)| v.as_deref())
    }

    fn get_required(&self, name: &str, what: &str) -> Result<&str, String> {
        self.get(name).map(str::trim).filter(|s| !s.is_empty()).ok_or_else(|| format!("{what}; pass --{name}"))
    }

    fn all(&self, name: &str) -> Vec<&str> {
        self.flags.iter().filter(|(n, _)| n == name).filter_map(|(_, v)| v.as_deref()).collect()
    }

    fn has(&self, name: &str) -> bool {
        self.flags.iter().any(|(n, _)| n == name)
    }

    /// The file argument: the first positional, or the default name.
    fn file(&self) -> PathBuf {
        self.positionals.first().map(PathBuf::from).unwrap_or_else(|| PathBuf::from(DEFAULT_FILE))
    }

    /// The file and the tool key for the commands that name one (`show`, `edit`, `delete`,
    /// `copy`). The file is the first positional when it looks like a path — it ends in `.json`
    /// or exists — so `camcarve-vault show T3` works against the default file while
    /// `camcarve-vault show shop.json T3` still says what it means.
    fn file_and_key(&self) -> Result<(PathBuf, &str), String> {
        let default = PathBuf::from(DEFAULT_FILE);
        match self.positionals.len() {
            0 => Err("which tool? give its id, name, or number".to_string()),
            1 => {
                let p = Path::new(&self.positionals[0]);
                let looks_like_file = p.extension().is_some_and(|e| e.eq_ignore_ascii_case("json")) || p.exists();
                if looks_like_file {
                    Err("which tool? give its id, name, or number".to_string())
                } else {
                    Ok((default, p.to_str().ok_or("the tool key isn't valid UTF-8")?))
                }
            }
            _ => Ok((self.positionals[0].clone().into(), self.positionals[1].as_str())),
        }
    }
}

fn opt_f64(cli: &Cli, name: &str) -> Result<Option<f64>, String> {
    match cli.get(name) {
        None => Ok(None),
        Some(s) => s.trim().parse::<f64>().map(Some).map_err(|_| format!("--{name} '{s}' is not a number")),
    }
}

fn tool_spec(cli: &Cli, before_kind: Option<ToolKind>) -> Result<ToolSpec, String> {
    let units = if cli.has("units") { Some(Units::parse(cli.get_required("units", "a unit is needed")?)?) } else { None };
    let kind = if cli.has("kind") { Some(ToolKind::parse(cli.get_required("kind", "a tool kind is needed")?)?) } else { None };
    let flutes = match cli.get("flutes") {
        None => None,
        Some(f) => Some(f.trim().parse::<u32>().map_err(|_| format!("--flutes '{f}' is not a whole number"))?),
    };
    let cutting = cli.all("cutting").into_iter().map(ops::parse_cutting).collect::<Result<Vec<_>, _>>()?;
    // A laser's fields left empty take the figures Carvepath gives a new laser's — full power,
    // one pass — here, where --kind (or the tool's kind before an edit) says the tool is a
    // laser's. A field given as 0 keeps its 0, for the row's own check to refuse.
    let cutting = laser_figures(kind.or(before_kind).unwrap_or(ToolKind::EndMill), cutting)?;
    let numbers = cli.all("number").into_iter().map(ops::parse_number).collect::<Result<Vec<_>, _>>()?;
    Ok(ToolSpec {
        name: cli.get("name").map(|n| n.to_string()),
        group: cli.get("group").map(|g| g.to_string()),
        notes: cli.get("notes").map(|n| n.to_string()),
        clear_units: cli.has("no-units"),
        units,
        kind,
        diameter: opt_f64(cli, "diameter")?,
        angle_deg: opt_f64(cli, "angle")?,
        tip_diameter: opt_f64(cli, "tip-diameter")?,
        tip_radius: opt_f64(cli, "tip-radius")?,
        corner_radius: opt_f64(cli, "corner-radius")?,
        flutes,
        flute_length: opt_f64(cli, "flute-length")?,
        cutting,
        numbers,
        // The CLI keeps its original semantics: given numbers replace the rows for the
        // machines they name, never the whole set. Only the web UI replaces wholesale.
        replace_numbers: false,
        replace_cutting: false,
    })
}

// ------------------------------------------------------------------ file IO ----

fn load(path: &Path) -> Result<Library, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => Library::parse(&text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            Err(format!("no such file: {} — make one first with `camcarve-vault init {}`", path.display(), path.display()))
        }
        Err(e) => Err(format!("{} can't be read: {e}", path.display())),
    }
}

/// Check, link to the folder's materials and machines, then write atomically (see
/// `camcarve_vault::store::save_edited`).
fn save(path: &Path, lib: &Library) -> Result<(), String> {
    camcarve_vault::store::save_edited(path, lib).map(|_| ())
}

// ---------------------------------------------------------------- commands ----

/// The id of the tool `key` names. With `--machine`, exactly Carvepath's resolution: id, name
/// (any case), or that machine's number. Without one, a bare number ("9", "T9", "#9") still
/// works when exactly one tool carries it on any machine; an ambiguous number says so.
fn resolve_id(lib: &Library, cli: &Cli, key: &str) -> Result<String, String> {
    let machine = cli.get("machine").unwrap_or("");
    if let Some(t) = lib.find(key, machine) {
        return Ok(t.id.clone());
    }
    if machine.is_empty() {
        if let Ok(n) = key.trim().trim_start_matches(['T', 't', '#']).parse::<u32>() {
            let hits: Vec<&camcarve_vault::db::LibTool> = lib.tools().map(|(_, t)| t).filter(|t| t.has_number(n)).collect();
            match hits.len() {
                1 => return Ok(hits[0].id.clone()),
                2.. => return Err(format!("number {n} is on more than one tool; pass --machine to say which")),
                _ => {}
            }
        }
    }
    Err(format!("no tool matching '{key}'"))
}

fn cmd_init(cli: &Cli) -> Result<ExitCode, String> {
    let path = cli.file();
    if path.exists() && !cli.has("force") {
        return Err(format!("{} already exists; pass --force to replace it", path.display()));
    }
    let lib = if cli.has("empty") { Library::default() } else { camcarve_vault::starter::starter() };
    // A new database is the starter set as Carvepath writes it: nothing linked.
    camcarve_vault::store::save(&path, &lib)?;
    println!("{} — {} tools in {} groups", path.display(), lib.tool_count(), lib.groups.len());
    Ok(ExitCode::SUCCESS)
}

fn cmd_list(cli: &Cli) -> Result<ExitCode, String> {
    let lib = load(&cli.file())?;
    let machine = cli.get("machine").unwrap_or("").trim().to_string();
    let rows: Vec<(&str, &camcarve_vault::db::LibTool, Option<u32>)> = lib
        .tools()
        .filter(|(g, _)| match cli.get("group") {
            Some(want) => g.name.eq_ignore_ascii_case(want.trim()),
            None => true,
        })
        .map(|(g, t)| (g.name.as_str(), t, if machine.is_empty() { t.first_number() } else { t.number_on(&machine) }))
        .collect();
    if cli.has("json") {
        let out: Vec<serde_json::Value> = rows
            .iter()
            .map(|(g, t, n)| {
                serde_json::json!({
                    "group": g, "id": t.id, "name": t.name, "kind": t.geometry.kind.word(),
                    "diameter_mm": t.geometry.diameter, "flutes": t.geometry.flutes,
                    "number": n, "units": t.units_shown().word(), "numbers": t.numbers,
                })
            })
            .collect();
        println!("{}", serde_json::to_string_pretty(&out).map_err(|e| e.to_string())?);
        return Ok(ExitCode::SUCCESS);
    }
    if rows.is_empty() {
        println!("no tools{}", cli.get("group").map(|g| format!(" in '{g}'")).unwrap_or_default());
        return Ok(ExitCode::SUCCESS);
    }
    // Six columns: group, number, name, kind, diameter, flutes. Widths follow the widest cell.
    let cells: Vec<[String; 6]> = rows
        .iter()
        .map(|(g, t, n)| {
            [
                g.to_string(),
                n.map(|n| n.to_string()).unwrap_or_else(|| "-".into()),
                t.name.clone(),
                t.geometry.kind.word().to_string(),
                format_trim(t.geometry.diameter),
                t.geometry.flutes.to_string(),
            ]
        })
        .collect();
    let width = |col: usize, header: &str| cells.iter().map(|c| c[col].len()).max().unwrap_or(0).max(header.len());
    let (wg, wn, wk, wd, wf) = (width(0, "GROUP"), width(2, "NAME"), width(3, "KIND"), width(4, "DIA"), width(5, "FLUTES"));
    println!(
        "{:<wg$}  {:>2}  {:<wn$}  {:<wk$}  {:>wd$}  {:>wf$}",
        "GROUP",
        "#",
        "NAME",
        "KIND",
        "DIA",
        "FLUTES",
        wg = wg,
        wn = wn,
        wk = wk,
        wd = wd,
        wf = wf
    );
    for c in &cells {
        println!(
            "{:<wg$}  {:>2}  {:<wn$}  {:<wk$}  {:>wd$}  {:>wf$}",
            c[0],
            c[1],
            c[2],
            c[3],
            c[4],
            c[5],
            wg = wg,
            wn = wn,
            wk = wk,
            wd = wd,
            wf = wf
        );
    }
    Ok(ExitCode::SUCCESS)
}

fn format_trim(v: f64) -> String {
    let s = format!("{v:.3}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn cmd_show(cli: &Cli) -> Result<ExitCode, String> {
    let (path, key) = cli.file_and_key()?;
    let lib = load(&path)?;
    let id = resolve_id(&lib, cli, key)?;
    let t = lib.find(&id, "").ok_or_else(|| format!("no tool matching '{key}'"))?;
    let g = &t.geometry;
    println!("id:      {}", t.id);
    println!("name:    {}", t.name);
    println!("group:   {}", lib.tools().find(|(_, x)| x.id == t.id).map(|(g, _)| g.name.clone()).unwrap_or_default());
    println!("kind:    {}", g.kind.word());
    println!("diameter: {} mm   angle: {} deg", format_trim(g.diameter), format_trim(g.angle_deg));
    if g.tip_diameter > 0.0 {
        println!("tip diameter: {} mm", format_trim(g.tip_diameter));
    }
    if g.tip_radius > 0.0 {
        println!("tip radius:   {} mm", format_trim(g.tip_radius));
    }
    if g.corner_radius > 0.0 {
        println!("corner radius: {} mm", format_trim(g.corner_radius));
    }
    println!("flutes:  {}   flute length: {} mm", g.flutes, format_trim(g.flute_length));
    println!("units shown: {}{}", t.units_shown().word(), if t.units.is_none() { " (worked out from the name)" } else { "" });
    if !t.numbers.is_empty() {
        let nums: Vec<String> = t.numbers.iter().map(|n| format!("{}: {}", n.machine, n.number)).collect();
        println!("numbers: {}", nums.join(", "));
    }
    if !t.notes.is_empty() {
        println!("notes:   {}", t.notes);
    }
    if t.cutting.is_empty() {
        println!("cutting data: none (Carvepath will use its defaults)");
    } else if g.kind == ToolKind::Laser {
        // A laser row carries its speed, power, passes and air assist; rpm, plunge and pass
        // depth mean nothing for it, so the table shows what the row has.
        println!("cutting data:");
        println!("  {:<16} {:<16} {:>8} {:>8} {:>7} {:>4}", "material", "machine", "speed", "power %", "passes", "air");
        for c in &t.cutting {
            println!(
                "  {:<16} {:<16} {:>8} {:>8} {:>7} {:>4}",
                c.material,
                c.machine,
                format_trim(c.feed),
                format_trim(c.power_pct),
                c.passes,
                if c.air_assist { "yes" } else { "no" }
            );
        }
    } else {
        println!("cutting data:");
        println!("  {:<16} {:<16} {:>8} {:>6} {:>8} {:>8} {:>8}", "material", "machine", "pass/mm", "step", "rpm", "feed", "plunge");
        for c in &t.cutting {
            println!(
                "  {:<16} {:<16} {:>8} {:>6} {:>8} {:>8} {:>8}",
                c.material,
                c.machine,
                format_trim(c.pass_depth),
                format_trim(c.stepover),
                format_trim(c.rpm),
                format_trim(c.feed),
                format_trim(c.plunge_feed)
            );
        }
    }
    println!();
    // The tool's own JSON, exactly as the database stores it.
    println!("{}", serde_json::to_string_pretty(t).map_err(|e| e.to_string())?);
    Ok(ExitCode::SUCCESS)
}

/// The laser's figures where a `--cutting` field was left empty or absent: full power, one
/// pass — the figures Carvepath gives a new laser's, and the same reason the server's
/// `laser_defaults` gives them over HTTP. A laser's speed has no such figure: a row left
/// without one is refused here, for the router's default feed is three to five times a
/// laser's speed and a row saved at it would cut wrong. Only an empty field takes the
/// laser's figures: a power or passes typed as 0 is left for the row's own check to refuse,
/// for an entered value is never changed without approval — and 0 and empty look alike once
/// both are numbers, which is why `parse_cutting` keeps the typing this far. A cutter's rows
/// are not touched: its laser fields must be zero for `reject_laser_fields` to let the spec
/// through.
fn laser_figures(kind: ToolKind, rows: Vec<ops::ParsedCutting>) -> Result<Vec<Cutting>, String> {
    rows.into_iter()
        .map(|p| {
            let mut c = p.row;
            if kind == ToolKind::Laser {
                if !p.feed_given {
                    return Err(format!(
                        "cutting data for {}: a laser's row needs its speed — an empty field would take a router's default feed, which is no laser's speed",
                        ops::or_any(&c.material)
                    ));
                }
                if !p.power_given {
                    c.power_pct = 100.0;
                }
                if !p.passes_given {
                    c.passes = 1;
                }
            }
            Ok(c)
        })
        .collect()
}

/// Power, passes and air assist are a laser's cutting fields. The command line refuses them on
/// a cutter's row — a number the tool can never use is better refused than saved in silence.
/// The page keeps them when a laser becomes a cutter, since switching back restores them, and
/// the page's save does not come through here, so that save is untouched.
fn reject_laser_fields(kind: ToolKind, cutting: &[Cutting]) -> Result<(), String> {
    if kind == ToolKind::Laser {
        return Ok(());
    }
    for c in cutting {
        if c.power_pct > 0.0 || c.passes > 0 || c.air_assist {
            return Err(format!(
                "cutting data for {}, {}: power, passes and air assist belong to a laser's row — give them only when the tool is a laser",
                ops::or_any(&c.material),
                ops::or_any(&c.machine)
            ));
        }
    }
    Ok(())
}

fn cmd_add(cli: &Cli) -> Result<ExitCode, String> {
    let path = cli.file();
    let mut lib = load(&path)?;
    let s = tool_spec(cli, None)?;
    reject_laser_fields(s.kind.unwrap_or(ToolKind::EndMill), &s.cutting)?;
    let id = ops::add(&mut lib, &s)?;
    save(&path, &lib)?;
    println!("added {id}");
    Ok(ExitCode::SUCCESS)
}

fn cmd_edit(cli: &Cli) -> Result<ExitCode, String> {
    let (path, key) = cli.file_and_key()?;
    let mut lib = load(&path)?;
    let id = resolve_id(&lib, cli, key)?;
    // The tool's kind before this edit — so a laser's fields left empty take Carvepath's
    // figures in the spec even when --kind is not given.
    let before_kind = lib.find(&id, "").map(|t| t.geometry.kind).unwrap_or(ToolKind::EndMill);
    let s = tool_spec(cli, Some(before_kind))?;
    // The tool's kind after this edit: --kind when given, else the kind it has. A laser's
    // fields are refused on a cutter's row, and switching a laser to a cutter leaves its
    // rows' router numbers at the figures a laser's row carries by default — worth a word.
    let kind = s.kind.unwrap_or(before_kind);
    reject_laser_fields(kind, &s.cutting)?;
    ops::edit(&mut lib, &id, "", &s)?;
    save(&path, &lib)?;
    println!("updated {key}");
    if before_kind == ToolKind::Laser && kind != ToolKind::Laser && lib.find(&id, "").map(|t| !t.cutting.is_empty()).unwrap_or(false) {
        println!("note: the rows kept the laser's router numbers — check pass depth, stepover, rpm and plunge");
    }
    Ok(ExitCode::SUCCESS)
}

fn cmd_delete(cli: &Cli) -> Result<ExitCode, String> {
    let (path, key) = cli.file_and_key()?;
    let mut lib = load(&path)?;
    let id = resolve_id(&lib, cli, key)?;
    ops::delete(&mut lib, &id, "")?;
    save(&path, &lib)?;
    println!("deleted {key}");
    Ok(ExitCode::SUCCESS)
}

fn cmd_copy(cli: &Cli) -> Result<ExitCode, String> {
    let (path, key) = cli.file_and_key()?;
    let mut lib = load(&path)?;
    let id = resolve_id(&lib, cli, key)?;
    let new_id = ops::copy(&mut lib, &id, "", cli.get("as"), cli.get("group"))?;
    save(&path, &lib)?;
    println!("copied {key} as {new_id}");
    Ok(ExitCode::SUCCESS)
}

fn cmd_import(cli: &Cli) -> Result<ExitCode, String> {
    let path = cli.file();
    let mut lib = load(&path)?;
    let other = cli.positionals.get(1).ok_or("which file? give the database to import, e.g. `camcarve-vault import shop.json other.json`")?;
    let bytes = std::fs::read(other).map_err(|e| format!("{other} can't be read: {e}"))?;
    let mut vectric_notes = Vec::new();
    let other = if camcarve_vault::vectric::is_vtdb(&bytes) {
        let mut v = camcarve_vault::vectric::read(&bytes).map_err(|e| format!("{other}: {e}"))?;
        if let Some(m) = cli.get("machine") {
            v.rename_machines(m);
        }
        vectric_notes = v.notes();
        v.library
    } else {
        if cli.get("machine").is_some() {
            return Err("--machine is for a Vectric .vtdb; a Carvepath database keeps its own machines".into());
        }
        Library::parse(&String::from_utf8_lossy(&bytes)).map_err(|e| format!("{other}: {e}"))?
    };
    let report = ops::import(&mut lib, &other, cli.get("group"))?;
    for n in &vectric_notes {
        eprintln!("note: {n}");
    }
    if report.added == 0 {
        println!("nothing to import");
        return Ok(ExitCode::SUCCESS);
    }
    save(&path, &lib)?;
    let mut notes = Vec::new();
    if report.renamed > 0 {
        notes.push(format!("{} given new ids", report.renamed));
    }
    if report.renamed_names > 0 {
        notes.push(format!("{} renamed \"… (imported)\" because the name was taken", report.renamed_names));
    }
    if report.numbers_dropped > 0 {
        notes.push(format!("{} tool numbers left off because they were taken", report.numbers_dropped));
    }
    let notes = if notes.is_empty() { String::new() } else { format!(" ({})", notes.join("; ")) };
    println!("imported {} tools{notes} into {}", report.added, path.display());
    Ok(ExitCode::SUCCESS)
}

fn cmd_export(cli: &Cli) -> Result<ExitCode, String> {
    let path = cli.file();
    let lib = load(&path)?;
    let out_path = cli.positionals.get(1).ok_or("where to? give the file to write, e.g. `camcarve-vault export shop.json subset.json`")?;
    let groups: Vec<String> = cli.all("group").into_iter().map(str::to_string).collect();
    // Resolve each --tool key the same way show/edit do (id, name, or number with the
    // any-machine fallback), then export by id, which needs no machine.
    let keys: Vec<String> = cli.all("tool").into_iter().map(|k| resolve_id(&lib, cli, k)).collect::<Result<_, _>>()?;
    let out_file = Path::new(out_path);
    let same = |a: &Path, b: &Path| matches!((std::fs::canonicalize(a), std::fs::canonicalize(b)), (Ok(x), Ok(y)) if x == y);
    if same(out_file, &path) {
        return Err(format!("{out_path} is the database being exported; write the copy to another file"));
    }
    if out_file.exists() && !cli.has("force") {
        return Err(format!("{out_path} already exists; pass --force to replace it"));
    }
    let out = camcarve_vault::ops::export(&lib, "", &groups, &keys)?;
    save(out_file, &out)?;
    println!("wrote {} tools to {out_path}", out.tool_count());
    Ok(ExitCode::SUCCESS)
}

fn cmd_check(cli: &Cli) -> Result<ExitCode, String> {
    let path = cli.file();
    let lib = load(&path)?;
    lib.check()?;
    println!("OK: {} tools in {} groups ({} materials, {} machines)", lib.tool_count(), lib.groups.len(), lib.materials.len(), lib.machines.len());
    // Carvepath opens the file, but these are worth fixing; they don't change the exit code.
    for w in lib.warnings() {
        println!("warning: {w}");
    }
    // With the folder's material database beside the file (or an explicit --materials), the
    // coherence report: what the two files say to each other. Same rule — worth fixing, not fatal.
    let mat_path = match cli.get("materials") {
        Some(p) => Some(PathBuf::from(p)),
        None => folder_materials(&path),
    };
    if let Some(mat_path) = mat_path {
        // A material database that cannot be read is a note, not a failed check — the tool file
        // is fine, and the report was never meant to change the exit code — unless --materials
        // named it, and then reading it is the question.
        let mats = match load_materials(&mat_path) {
            Ok(m) => m,
            Err(e) => {
                if cli.get("materials").is_some() {
                    return Err(e);
                }
                eprintln!("note: {e} — the coherence report is skipped");
                return Ok(ExitCode::SUCCESS);
            }
        };
        let (libs, notes) = camcarve_vault::coherence::scan_folder(folder_of(&path), camcarve_vault::materials::MATERIALS_FILE);
        let pairs: Vec<(&str, &Library)> = libs.iter().map(|(n, l)| (n.as_str(), l)).collect();
        let report = camcarve_vault::coherence::report(&pairs, &mats);
        for n in &notes {
            eprintln!("note: {n}");
        }
        if report.dbs == 0 {
            eprintln!("note: no tool databases in this folder — nothing here counts the materials' cutting data");
        }
        for w in report.warnings() {
            println!("warning: {w}");
        }
    }
    Ok(ExitCode::SUCCESS)
}

// ------------------------------------------------------------- materials ----

/// The materials file a command works on: `--materials FILE`, or `materials.json` in the cwd.
fn materials_file(cli: &Cli) -> PathBuf {
    cli.get("materials").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(camcarve_vault::materials::MATERIALS_FILE))
}

/// The folder's material database: `materials.json` beside a file, when the folder holds one.
fn folder_materials(file: &Path) -> Option<PathBuf> {
    let guess = folder_of(file).join(camcarve_vault::materials::MATERIALS_FILE);
    guess.exists().then_some(guess)
}

/// A file's folder: its parent, or the working directory when the name carries no directory.
fn folder_of(file: &Path) -> &Path {
    file.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."))
}

fn load_materials(path: &Path) -> Result<camcarve_vault::materials::Materials, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => camcarve_vault::materials::Materials::parse(&text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(format!(
            "no such file: {} — make one with the starter set: `camcarve-vault material restore-starters --materials {}`",
            path.display(),
            path.display()
        )),
        Err(e) => Err(format!("{} can't be read: {e}", path.display())),
    }
}

fn parse_category(s: &str) -> Result<camcarve_vault::materials::MaterialCategory, String> {
    match s.trim().to_ascii_lowercase().as_str() {
        "wood" => Ok(camcarve_vault::materials::MaterialCategory::Wood),
        "plastic" => Ok(camcarve_vault::materials::MaterialCategory::Plastic),
        "metal" => Ok(camcarve_vault::materials::MaterialCategory::Metal),
        "foam" => Ok(camcarve_vault::materials::MaterialCategory::Foam),
        "composite" => Ok(camcarve_vault::materials::MaterialCategory::Composite),
        "other" => Ok(camcarve_vault::materials::MaterialCategory::Other),
        _ => Err(format!("'{s}' is not a category; use wood, plastic, metal, foam, composite or other")),
    }
}

fn parse_laser(s: &str) -> Result<camcarve_vault::materials::LaserUse, String> {
    match s.trim().to_ascii_lowercase().as_str() {
        "yes" => Ok(camcarve_vault::materials::LaserUse::Yes),
        "no" => Ok(camcarve_vault::materials::LaserUse::No),
        "unknown" => Ok(camcarve_vault::materials::LaserUse::Unknown),
        _ => Err(format!("'{s}' is not a laser answer; use yes, no or unknown")),
    }
}

/// The spec `material add` and `material edit` build from flags: only what is given is set.
fn material_spec(cli: &Cli) -> Result<ops::MaterialSpec, String> {
    let category = match cli.get("category") {
        None => None,
        Some(s) => Some(parse_category(s)?),
    };
    let other_names =
        cli.has("other-name").then(|| cli.all("other-name").into_iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect());
    let thicknesses =
        cli.has("thickness").then(|| cli.all("thickness").into_iter().map(ops::parse_thickness).collect::<Result<Vec<_>, _>>()).transpose()?;
    let laser = match cli.get("laser") {
        None => None,
        Some(s) => Some(parse_laser(s)?),
    };
    Ok(ops::MaterialSpec {
        name: cli.get("name").map(|n| n.to_string()),
        category,
        other_names,
        thicknesses,
        notes: cli.get("notes").map(|n| n.to_string()),
        warning: cli.get("warning").map(|w| w.to_string()),
        laser,
        cuts_like: cli.get("cuts-like").map(|c| c.to_string()),
        clear_cuts_like: cli.has("no-cuts-like"),
    })
}

/// The folder's tool databases beside a materials file, for the usage counts and the delete note.
fn folder_libs(mat_path: &Path) -> (Vec<(String, camcarve_vault::db::Library)>, Vec<String>) {
    camcarve_vault::coherence::scan_folder(folder_of(mat_path), camcarve_vault::materials::MATERIALS_FILE)
}

fn cmd_material_list(cli: &Cli) -> Result<ExitCode, String> {
    let path = materials_file(cli);
    let db = load_materials(&path)?;
    let (libs, notes) = folder_libs(&path);
    let pairs: Vec<(&str, &camcarve_vault::db::Library)> = libs.iter().map(|(n, l)| (n.as_str(), l)).collect();
    let report = camcarve_vault::coherence::report(&pairs, &db);
    for n in &notes {
        eprintln!("note: {n}");
    }
    if libs.is_empty() {
        // SolidCraft keeps materials.json beside the tool-libraries folder, not inside it: a
        // folder with no tool database counts nothing, and says so rather than showing zero.
        eprintln!("note: no tool databases in this folder — nothing here counts the materials' cutting data");
    }
    if cli.has("json") {
        let out: Vec<serde_json::Value> = db
            .materials
            .iter()
            .map(|m| {
                let usage = report.usage.iter().find(|u| u.id == m.id);
                let mut v = serde_json::to_value(m).map_err(|e| e.to_string())?;
                v["tools"] = serde_json::json!(usage.map(|u| u.tools).unwrap_or(0));
                v["rows"] = serde_json::json!(usage.map(|u| u.rows).unwrap_or(0));
                Ok(v)
            })
            .collect::<Result<_, String>>()?;
        println!("{}", serde_json::to_string_pretty(&out).map_err(|e| e.to_string())?);
        return Ok(ExitCode::SUCCESS);
    }
    if db.materials.is_empty() {
        println!(
            "no materials in {} — `camcarve-vault material restore-starters --materials {}` fills it with the starter set",
            path.display(),
            path.display()
        );
        return Ok(ExitCode::SUCCESS);
    }
    // Columns: name, category, laser, cuts like, tools, rows. Widths follow the widest cell.
    let like = |m: &camcarve_vault::materials::Material| {
        m.cuts_like.as_deref().and_then(|id| db.materials.iter().find(|x| x.id == id)).map(|l| l.name.clone()).unwrap_or_default()
    };
    let cells: Vec<[String; 6]> = db
        .materials
        .iter()
        .map(|m| {
            let u = report.usage.iter().find(|u| u.id == m.id);
            [
                m.name.clone(),
                format!("{:?}", m.category).to_ascii_lowercase(),
                format!("{:?}", m.laser).to_ascii_lowercase(),
                like(m),
                u.map(|u| u.tools.to_string()).unwrap_or_else(|| "-".into()),
                u.map(|u| u.rows.to_string()).unwrap_or_else(|| "-".into()),
            ]
        })
        .collect();
    let width = |col: usize, header: &str| cells.iter().map(|c| c[col].len()).max().unwrap_or(0).max(header.len());
    let (wn, wc, wl) = (width(0, "NAME"), width(1, "CATEGORY"), width(3, "CUTS LIKE"));
    let row =
        |c: &[String; 6]| format!("{:<wn$}  {:<wc$}  {:<7}  {:<wl$}  {:>5}  {:>4}", c[0], c[1], c[2], c[3], c[4], c[5], wn = wn, wc = wc, wl = wl);
    println!("{}", row(&["NAME".into(), "CATEGORY".into(), "LASER".into(), "CUTS LIKE".into(), "TOOLS".into(), "ROWS".into()]));
    for c in &cells {
        println!("{}", row(c));
    }
    Ok(ExitCode::SUCCESS)
}

fn cmd_material_add(cli: &Cli) -> Result<ExitCode, String> {
    let path = materials_file(cli);
    // A folder with no materials file gets one made with the starter set: a new materials
    // database is never empty (SolidCraft never re-seeds a file that is there).
    let (mut db, made) = if path.exists() { (load_materials(&path)?, false) } else { (camcarve_vault::materials::starter_materials(), true) };
    let s = material_spec(cli)?;
    let id = ops::mat_add(&mut db, &s)?;
    camcarve_vault::store::save_materials(&path, &db)?;
    if made {
        println!("made {} with the {} starter materials", path.display(), db.materials.len() - 1);
    }
    println!("added {id}");
    Ok(ExitCode::SUCCESS)
}

fn cmd_material_edit(cli: &Cli) -> Result<ExitCode, String> {
    let path = materials_file(cli);
    let mut db = load_materials(&path)?;
    let key = cli.positionals.first().ok_or("which material? give its id, name, or another name")?;
    let s = material_spec(cli)?;
    ops::mat_edit(&mut db, key, &s)?;
    camcarve_vault::store::save_materials(&path, &db)?;
    println!("updated {key}");
    Ok(ExitCode::SUCCESS)
}

fn cmd_material_copy(cli: &Cli) -> Result<ExitCode, String> {
    let path = materials_file(cli);
    let mut db = load_materials(&path)?;
    let key = cli.positionals.first().ok_or("which material? give its id, name, or another name")?;
    let new_id = ops::mat_copy(&mut db, key, cli.get("as"))?;
    camcarve_vault::store::save_materials(&path, &db)?;
    println!("copied {key} as {new_id}");
    Ok(ExitCode::SUCCESS)
}

fn cmd_material_delete(cli: &Cli) -> Result<ExitCode, String> {
    let path = materials_file(cli);
    let mut db = load_materials(&path)?;
    let key = cli.positionals.first().ok_or("which material? give its id, name, or another name")?;
    // Its names before it goes, to say what the folder's tool databases still hold.
    let (id, names): (String, Vec<String>) = db.find(key).map(|m| (m.id.clone(), m.names().map(str::to_string).collect())).unwrap_or_default();
    let unlinked = ops::mat_delete(&mut db, key)?;
    camcarve_vault::store::save_materials(&path, &db)?;
    println!("deleted {key}");
    if !unlinked.is_empty() {
        println!("no longer cut like: {}", unlinked.join(", "));
    }
    let (libs, _) = folder_libs(&path);
    let pairs: Vec<(&str, &camcarve_vault::db::Library)> = libs.iter().map(|(n, l)| (n.as_str(), l)).collect();
    let left = camcarve_vault::coherence::rows_naming(&pairs, &id, &names);
    let rows: usize = left.iter().map(|(_, n)| n).sum();
    if rows > 0 {
        let files: Vec<String> = left.iter().map(|(f, n)| format!("{f} ({n})")).collect();
        println!("note: {} cutting rows in the tool databases still name it — {} — `camcarve-vault check --materials {}` lists them; the web UI's Materials manager removes them", rows, files.join(", "), path.display());
    }
    Ok(ExitCode::SUCCESS)
}

fn cmd_material_restore(cli: &Cli) -> Result<ExitCode, String> {
    let path = materials_file(cli);
    // Making the file is restoring into it: a new materials database gets the starter set.
    let mut db = if path.exists() { load_materials(&path)? } else { camcarve_vault::materials::Materials::default() };
    let (added, skipped) = ops::mat_restore(&mut db);
    camcarve_vault::store::save_materials(&path, &db)?;
    if added.is_empty() {
        println!("every starter material is already in {}", path.display());
    } else {
        println!("added {} starter materials to {}", added.len(), path.display());
    }
    for (name, in_place) in &skipped {
        println!("left out '{name}' — '{in_place}' is in its place");
    }
    Ok(ExitCode::SUCCESS)
}

fn run_material(args: &[String]) -> Result<ExitCode, String> {
    let Some(sub) = args.first() else {
        eprint!("{USAGE}");
        return Ok(ExitCode::from(2));
    };
    if args[1..].iter().any(|a| a == "--help" || a == "-h") {
        print!("{USAGE}");
        return Ok(ExitCode::SUCCESS);
    }
    let Some(spec) = material_flags(sub) else {
        eprint!("camcarve-vault: 'material {sub}' is not a command; try list, add, edit, copy, delete or restore-starters\n\n{USAGE}");
        return Ok(ExitCode::from(2));
    };
    let cli = match Cli::parse(sub, &args[1..], &spec) {
        Ok(cli) => cli,
        Err(msg) => {
            eprintln!("camcarve-vault: material {sub}: {msg}\nrun `camcarve-vault --help` for usage");
            return Ok(ExitCode::from(2));
        }
    };
    match sub.as_str() {
        "list" => cmd_material_list(&cli),
        "add" => cmd_material_add(&cli),
        "edit" => cmd_material_edit(&cli),
        "copy" => cmd_material_copy(&cli),
        "delete" => cmd_material_delete(&cli),
        _ => cmd_material_restore(&cli),
    }
}

// ---------------------------------------------------------------- dispatch ----

fn run(args: &[String]) -> Result<ExitCode, String> {
    let Some(command) = args.first() else {
        eprint!("{USAGE}");
        return Ok(ExitCode::from(2));
    };
    if matches!(command.as_str(), "-h" | "--help" | "help") {
        print!("{USAGE}");
        return Ok(ExitCode::SUCCESS);
    }
    if command == "material" {
        return run_material(&args[1..]);
    }
    let Some(spec) = flags_for(command) else {
        eprint!("camcarve-vault: '{command}' is not a command\n\n{USAGE}");
        return Ok(ExitCode::from(2));
    };
    if args[1..].iter().any(|a| a == "--help" || a == "-h") {
        print!("{USAGE}");
        return Ok(ExitCode::SUCCESS);
    }
    let cli = match Cli::parse(command, &args[1..], &spec) {
        Ok(cli) => cli,
        Err(msg) => {
            eprintln!("camcarve-vault: {msg}\nrun `camcarve-vault --help` for usage");
            return Ok(ExitCode::from(2));
        }
    };
    match command.as_str() {
        "init" => cmd_init(&cli),
        "list" => cmd_list(&cli),
        "show" => cmd_show(&cli),
        "add" => cmd_add(&cli),
        "edit" => cmd_edit(&cli),
        "delete" | "rm" => cmd_delete(&cli),
        "copy" => cmd_copy(&cli),
        "import" => cmd_import(&cli),
        "export" => cmd_export(&cli),
        "check" => cmd_check(&cli),
        other => Err(format!("'{other}' is not a command")),
    }
}
