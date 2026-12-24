//! End-to-end tests: the real binary, real files, real exit codes.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};

static COUNTER: AtomicU32 = AtomicU32::new(0);

fn vault(dir: &Path) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_camcarve-vault"));
    c.current_dir(dir);
    c
}

/// A throwaway directory per test, removed when the test ends.
struct Temp(PathBuf);

impl Temp {
    fn new(tag: &str) -> Temp {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("vault-test-{}-{tag}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        Temp(dir)
    }

    fn run(&self, args: &[&str]) -> (bool, String, String) {
        let out = vault(&self.0).args(args).output().expect("run the Vault");
        (out.status.success(), String::from_utf8_lossy(&out.stdout).into_owned(), String::from_utf8_lossy(&out.stderr).into_owned())
    }

    fn read(&self, name: &str) -> String {
        std::fs::read_to_string(self.0.join(name)).expect("file exists")
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn init_check_list_show() {
    let t = Temp::new("init");
    let (ok, out, err) = t.run(&["init", "shop.json"]);
    assert!(ok, "{err}");
    assert!(out.contains("14 tools in 8 groups"), "{out}");

    let (ok, out, err) = t.run(&["check", "shop.json"]);
    assert!(ok, "{err}");
    assert!(out.starts_with("OK: 14 tools"), "{out}");

    let (ok, out, _) = t.run(&["list", "shop.json"]);
    assert!(ok);
    assert!(out.contains("1/4 in end mill"), "{out}");
    assert!(out.contains("60 deg V-bit"), "{out}");
    assert!(out.contains("V-Bits"), "{out}");

    // --json gives machine-readable rows that parse.
    let (ok, out, _) = t.run(&["list", "shop.json", "--json"]);
    assert!(ok);
    let rows: Vec<serde_json::Value> = serde_json::from_str(&out).expect("valid json");
    assert_eq!(rows.len(), 14);
    assert_eq!(rows[0]["kind"], "end_mill");

    let (ok, out, _) = t.run(&["show", "shop.json", "T9"]);
    assert!(ok);
    // T9 is the second V-bit (numbers run in list order: end mills 1-3, balls 4-6, taper 7, V 8-9).
    assert!(out.contains("90 deg V-bit"), "{out}");
    assert!(out.contains("\"kind\": \"v_bit\""), "{out}");
    // The tool's own JSON, not the whole database.
    assert!(!out.contains("\"materials\""), "{out}");
}

#[test]
fn init_refuses_to_clobber_without_force() {
    let t = Temp::new("clobber");
    assert!(t.run(&["init", "shop.json"]).0);
    let (ok, _, err) = t.run(&["init", "shop.json"]);
    assert!(!ok);
    assert!(err.contains("already exists"), "{err}");
    let (ok, _, _) = t.run(&["init", "shop.json", "--force", "--empty"]);
    assert!(ok);
    assert!(t.read("shop.json").contains("\"groups\": []"), "empty init");
}

#[test]
fn add_edit_delete_by_key() {
    let t = Temp::new("add");
    t.run(&["init", "shop.json"]);
    let (ok, out, err) = t.run(&[
        "add",
        "shop.json",
        "--name",
        "6 mm upcut",
        "--group",
        "End Mills",
        "--diameter",
        "6",
        "--flutes",
        "2",
        "--cutting",
        "MDF,Generic GRBL router,1.2,0.4,18000,2400,700",
    ]);
    assert!(ok, "{err}");
    let id = out.trim().strip_prefix("added 6 mm upcut (").and_then(|s| s.strip_suffix(')')).expect("its name and id").to_string();
    assert!(camcarve_vault::ids::is_guid(&id), "{id}");

    // Auto-numbering: a bit goes on the router the starter's bits are numbered on, 14.
    let (_, out, _) = t.run(&["show", "shop.json", &id]);
    assert!(out.contains("Generic GRBL router: 14"), "{out}");

    // Editing by name works; the id never changes.
    let (ok, _, err) = t.run(&["edit", "shop.json", "6 mm upcut", "--units", "mm", "--angle", "0"]);
    assert!(ok, "{err}");
    let doc: serde_json::Value = serde_json::from_str(&t.read("shop.json")).expect("json");
    let tool = doc["groups"][0]["tools"].as_array().expect("array").iter().find(|t| t["name"] == "6 mm upcut").expect("tool");
    assert_eq!(tool["id"], id.as_str());
    assert_eq!(tool["units"], "mm");

    // A duplicate name is refused, and the file is untouched.
    let (ok, _, err) = t.run(&["add", "shop.json", "--name", "6 mm upcut"]);
    assert!(!ok);
    assert!(err.contains("already"), "{err}");

    let (ok, _, err) = t.run(&["delete", "shop.json", &id]);
    assert!(ok, "{err}");
    let (ok, out, _) = t.run(&["list", "shop.json"]);
    assert!(ok);
    assert!(!out.contains("6 mm upcut"), "{out}");
}

#[test]
fn errors_are_plain_and_files_survive() {
    let t = Temp::new("errors");
    // No file: says how to make one.
    let (ok, _, err) = t.run(&["list", "missing.json"]);
    assert!(!ok);
    assert!(err.contains("no such file"), "{err}");
    assert!(err.contains("camcarve-vault init"), "{err}");

    t.run(&["init", "shop.json"]);
    // A bad flag value is refused and the database is unchanged.
    let (ok, _, err) = t.run(&["add", "shop.json", "--name", "x", "--diameter", "huge"]);
    assert!(!ok);
    assert!(err.contains("not a number"), "{err}");
    let (ok, out, _) = t.run(&["check", "shop.json"]);
    assert!(ok && out.contains("14 tools"), "{out}");

    // A bad tool kind lists the choices.
    let (ok, _, err) = t.run(&["add", "shop.json", "--name", "x", "--kind", "spade"]);
    assert!(!ok);
    assert!(err.contains("end_mill"), "{err}");

    // No command at all: usage, exit code 2.
    let out = vault(&t.0).output().expect("run");
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("usage:"));
}

#[test]
fn import_export_round_trip() {
    let t = Temp::new("io");
    t.run(&["init", "shop.json"]);
    t.run(&["init", "other.json"]);

    // Export a filtered copy of the untouched database.
    let (ok, out, err) = t.run(&["export", "shop.json", "subset.json", "--group", "V-Bits"]);
    assert!(ok, "{err}");
    assert!(out.contains("2 tools"), "{out}");
    let subset: serde_json::Value = serde_json::from_str(&t.read("subset.json")).expect("json");
    assert_eq!(subset["groups"].as_array().expect("groups").len(), 1);
    assert_eq!(subset["groups"][0]["tools"].as_array().expect("tools").len(), 2);

    // Tool keys resolve like everywhere else: a bare number works with no --machine.
    let (ok, out, err) = t.run(&["export", "shop.json", "pair.json", "--tool", "T1", "--tool", "T2"]);
    assert!(ok, "{err}");
    assert!(out.contains("2 tools"), "{out}");
    let pair: serde_json::Value = serde_json::from_str(&t.read("pair.json")).expect("json");
    let names: Vec<String> =
        pair["groups"][0]["tools"].as_array().expect("tools").iter().map(|t| t["name"].as_str().expect("name").to_string()).collect();
    assert_eq!(names, vec!["1/8 in end mill", "1/4 in end mill"]);

    // Importing another database merges same-named groups; colliding ids get new ones.
    let (ok, out, err) = t.run(&["import", "shop.json", "other.json"]);
    assert!(ok, "{err}");
    assert!(out.contains("imported 14 tools"), "{out}");
    assert!(out.contains("given new ids"), "{out}");
    let (ok, out, _) = t.run(&["check", "shop.json"]);
    assert!(ok, "{out}");
    let (ok, out, _) = t.run(&["list", "shop.json", "--group", "V-Bits"]);
    assert!(ok);
    assert_eq!(out.lines().count(), 5, "header plus the 2 original and 2 imported tools");
}

#[test]
fn key_without_a_file_uses_the_default_name() {
    let t = Temp::new("default");
    // The default file name in the working directory.
    t.run(&["init"]);
    assert!(t.0.join("solidcraft-tools.json").exists());
    assert!(!t.0.join("carvepath-tools.json").exists());
    let (ok, out, err) = t.run(&["show", "T1"]);
    assert!(ok, "{err}");
    assert!(out.contains("1/8 in end mill"), "{out}");
}

#[test]
fn the_old_default_name_is_used_when_only_it_is_there() {
    let t = Temp::new("old-default");
    t.run(&["init", "carvepath-tools.json"]);
    // Reads and writes go to the old file; no new empty one is made beside it.
    let (ok, _, err) = t.run(&["delete", "T1"]);
    assert!(ok, "{err}");
    let (ok, out, err) = t.run(&["show", "T1"]);
    assert!(!ok, "T1 was deleted from the old file: {out}");
    assert!(!err.is_empty());
    assert!(!t.0.join("solidcraft-tools.json").exists());
    let (ok, _, err) = t.run(&["init"]);
    assert!(!ok, "init refuses to overwrite the old file without --force");
    assert!(!err.is_empty());
    assert!(!t.0.join("solidcraft-tools.json").exists());
    // Once the new file is there, it wins.
    let (ok, _, err) = t.run(&["init", "solidcraft-tools.json"]);
    assert!(ok, "{err}");
    let (ok, out, err) = t.run(&["show", "T1"]);
    assert!(ok, "{err}");
    assert!(out.contains("1/8 in end mill"), "{out}");
}
// ------------------------------------------------------- review fixes, Dec 2026 ----

fn code(t: &Temp, args: &[&str]) -> (Option<i32>, String, String) {
    let out = vault(&t.0).args(args).output().expect("run the Vault");
    (out.status.code(), String::from_utf8_lossy(&out.stdout).into_owned(), String::from_utf8_lossy(&out.stderr).into_owned())
}

#[test]
fn mistyped_and_empty_flags_are_usage_errors() {
    let t = Temp::new("flags");
    assert!(t.run(&["init", "shop.json"]).0);
    let before = t.read("shop.json");
    for args in [
        vec!["add", "shop.json", "--name", "Typo", "--diamter", "3"],
        vec!["add", "shop.json", "--name", "NoValue", "--diameter", "--flutes", "3"],
        vec!["add", "shop.json", "--name", "NoValue", "--diameter"],
        vec!["add", "shop.json", "--name", "6", "mm", "upcut"],
        vec!["add", "shop.json", "--name", "X", "--no-units"],
        vec!["init", "--empty=yes", "x.json"],
        vec!["frobnicate"],
    ] {
        let (c, _, err) = code(&t, &args);
        assert_eq!(c, Some(2), "{args:?}: {err}");
    }
    assert_eq!(t.read("shop.json"), before, "nothing was written");
    let (_, _, err) = code(&t, &["add", "shop.json", "--name", "Typo", "--diamter", "3"]);
    assert!(err.contains("--diamter"), "{err}");
    // A switch before the file no longer swallows it.
    let (c, _, err) = code(&t, &["init", "--force", "shop.json"]);
    assert_eq!(c, Some(0), "{err}");
}

#[test]
fn export_never_overwrites_by_surprise() {
    let t = Temp::new("export-safe");
    assert!(t.run(&["init", "shop.json"]).0);
    let before = t.read("shop.json");
    let (ok, _, err) = t.run(&["export", "shop.json", "shop.json", "--group", "Drills"]);
    assert!(!ok && err.contains("being exported"), "{err}");
    let (ok, _, err) = t.run(&["export", "shop.json", "./shop.json"]);
    assert!(!ok, "{err}");
    assert_eq!(t.read("shop.json"), before);
    assert!(t.run(&["export", "shop.json", "drills.json", "--group", "drills"]).0);
    let (ok, _, err) = t.run(&["export", "shop.json", "drills.json", "--group", "V-Bits"]);
    assert!(!ok && err.contains("--force"), "{err}");
    let (ok, _, err) = t.run(&["export", "shop.json", "drills.json", "--group", "V-Bits", "--force"]);
    assert!(ok, "{err}");
    assert!(t.read("drills.json").contains("60 deg V-bit"));
}

#[test]
fn copy_works_without_a_name_and_check_lists_warnings() {
    let t = Temp::new("copy-check");
    assert!(t.run(&["init", "shop.json"]).0);
    let (ok, out, err) = t.run(&["copy", "shop.json", "T3"]);
    assert!(ok, "{err}");
    assert!(out.contains("6 mm end mill copy"), "{out}");
    let (ok, out, _) = t.run(&["show", "shop.json", "6 mm end mill copy"]);
    assert!(ok && out.contains("group:   End Mills") && out.contains("Generic GRBL router: 14"), "{out}");

    // A file Carvepath would open but that has problems: check passes and says what they are.
    let text = t.read("shop.json").replacen("\"angle_deg\": 60.0", "\"angle_deg\": 0.0", 1);
    std::fs::write(t.0.join("shop.json"), text).expect("write");
    let (ok, out, _) = t.run(&["check", "shop.json"]);
    assert!(ok, "{out}");
    assert!(out.contains("warning: 60 deg V-bit"), "{out}");
}

#[test]
fn import_reports_what_it_changed() {
    let t = Temp::new("import-report");
    assert!(t.run(&["init", "a.json"]).0);
    assert!(t.run(&["init", "b.json"]).0);
    let (ok, out, err) = t.run(&["import", "a.json", "b.json"]);
    assert!(ok, "{err}");
    assert!(out.contains("14 renamed") && out.contains("14 tool numbers left off"), "{out}");
    let (_, out, _) = t.run(&["check", "a.json"]);
    assert!(!out.contains("warning"), "{out}");
}

#[test]
fn import_a_vectric_database_onto_my_machine() {
    let t = Temp::new("vtdb");
    std::fs::write(t.0.join("tools.vtdb"), include_bytes!("data/vectric-sample.vtdb")).expect("write");
    let (ok, _, err) = t.run(&["init", "shop.json", "--empty"]);
    assert!(ok, "{err}");
    let (ok, out, err) = t.run(&["import", "shop.json", "tools.vtdb", "--machine", "Generic GRBL router"]);
    assert!(ok, "{err}");
    assert!(out.contains("imported 7 tools"), "{out}");
    assert!(err.contains("form tool"), "the left-out tool is reported: {err}");
    let (ok, out, _) = t.run(&["show", "shop.json", "T3", "--machine", "Generic GRBL router"]);
    assert!(ok && out.contains("1/4\" Upcut"), "{out}");
    // --machine is only for a Vectric file.
    let (ok, _, err) = t.run(&["import", "shop.json", "shop.json", "--machine", "X"]);
    assert!(!ok && err.contains("--machine"), "{err}");
}

// --------------------------------------------------------------- lasers ----

#[test]
fn a_laser_tool_can_be_added_edited_and_shown() {
    let t = Temp::new("laser");
    t.run(&["init", "shop.json"]);

    // A laser's row: feed is its speed, and the three fields after the router's carry its
    // power, passes and air assist. A laser needs no flutes.
    let (ok, out, err) = t.run(&[
        "add",
        "shop.json",
        "--name",
        "10 W laser",
        "--kind",
        "laser",
        "--diameter",
        "0.1",
        "--flutes",
        "0",
        "--cutting",
        "MDF,My laser,,,,300,,100,2,yes",
    ]);
    assert!(ok, "{err}");
    assert!(out.contains("added"), "{out}");

    // A row with rpm and plunge at 0 — which Carvepath's laser branch accepts, needing only
    // the speed and the power — is accepted too.
    let (ok, _, err) =
        t.run(&["add", "shop.json", "--name", "diode", "--kind", "laser", "--diameter", "0.1", "--cutting", "MDF,My laser,,0.4,0,240,,80,3,no"]);
    assert!(ok, "{err}");

    // A row left without power or passes takes the figures Carvepath gives a new laser's:
    // full power, one pass. Speed has no such default — a row without it is still refused.
    let (ok, _, err) = t.run(&["add", "shop.json", "--name", "diode2", "--kind", "laser", "--diameter", "0.1", "--cutting", "MDF,My laser,,,,300"]);
    assert!(ok, "{err}");
    let (ok, out, err) = t.run(&["show", "shop.json", "diode2"]);
    assert!(ok, "{err}");
    assert!(out.contains("\"power_pct\": 100"), "{out}");
    assert!(out.contains("\"passes\": 1"), "{out}");
    let (ok, _, err) =
        t.run(&["add", "shop.json", "--name", "speedless", "--kind", "laser", "--diameter", "0.1", "--cutting", "MDF,My laser,,,18000,0"]);
    assert!(!ok);
    assert!(err.contains("a laser needs a speed above 0"), "{err}");

    // The same row on a router is still judged by the router's rules: rpm 0 is refused.
    let (ok, _, err) = t.run(&["add", "shop.json", "--name", "router", "--cutting", "MDF,M,,,0,1000,300"]);
    assert!(!ok);
    assert!(err.contains("feeds, speed and pass depth must be above 0"), "{err}");

    // show lists what a laser row carries: speed, power, passes and air assist — not the
    // rpm, plunge and pass depth a laser does not use (the JSON below the table carries the
    // row whole either way).
    let (ok, out, err) = t.run(&["show", "shop.json", "10 W laser"]);
    assert!(ok, "{err}");
    assert!(out.contains("cutting data:"), "the laser's rows get the same heading as a cutter's:\n{out}");
    assert!(out.contains("speed"), "{out}");
    assert!(out.contains("power %"), "{out}");
    assert!(out.contains("passes"), "{out}");
    assert!(out.contains("air"), "{out}");
    assert!(!out.contains("pass/mm"), "the table is the laser's, not the router's:\n{out}");
    assert!(out.contains("\"power_pct\": 100"), "{out}");
    assert!(out.contains("\"passes\": 2"), "{out}");
    assert!(out.contains("\"air_assist\": true"), "{out}");

    // edit replaces the rows with a new power; air assist off is omitted on save, as at
    // every level of the format.
    let (ok, _, err) = t.run(&["edit", "shop.json", "10 W laser", "--cutting", "MDF,My laser,,,,300,,60,1,no"]);
    assert!(ok, "{err}");
    let (ok, out, _) = t.run(&["show", "shop.json", "10 W laser"]);
    assert!(ok);
    assert!(out.contains("\"power_pct\": 60"), "{out}");
    assert!(out.contains("\"passes\": 1"), "{out}");
    assert!(!out.contains("air_assist"), "{out}");
}

#[test]
fn laser_fields_are_refused_on_a_cutter_and_the_switch_is_announced() {
    let t = Temp::new("laser-fields");
    t.run(&["init", "shop.json"]);

    // Power, passes and air assist are a laser's fields: the command line refuses them on a
    // cutter's row rather than saving numbers the tool can never use. The page keeps them
    // when a laser becomes a cutter — that save does not come through the command line.
    let (ok, _, err) = t.run(&["add", "shop.json", "--diameter", "6", "--cutting", "MDF,,1,0.4,18000,1000,300,80,3,yes"]);
    assert!(!ok);
    assert!(err.contains("a laser's row"), "{err}");
    let (ok, _, err) = t.run(&["edit", "shop.json", "1/4 in end mill", "--cutting", "MDF,,1,0.4,18000,1000,300,,2"]);
    assert!(!ok);
    assert!(err.contains("a laser's row"), "{err}");

    // Passes run from 1 to 100 in Carvepath's tool commands: a row newly given more is
    // refused here too, in the same words the server and the page use.
    let (ok, _, err) =
        t.run(&["add", "shop.json", "--name", "spin", "--kind", "laser", "--diameter", "0.1", "--cutting", "MDF,,,,,300,,100,4000000000"]);
    assert!(!ok);
    assert!(err.contains("passes run from 1 to 100"), "{err}");

    // Switching a laser to a cutter keeps the rows — their router numbers are the figures a
    // laser's row carries by default — and says so, for the user to check them.
    let (ok, _, err) =
        t.run(&["add", "shop.json", "--name", "hybrid", "--kind", "laser", "--diameter", "0.1", "--cutting", "MDF,,,,,300,,100,2,yes"]);
    assert!(ok, "{err}");
    let (ok, out, err) = t.run(&["edit", "shop.json", "hybrid", "--kind", "end_mill"]);
    assert!(ok, "{err}");
    assert!(out.contains("router numbers"), "{out}");
    let (ok, out, _) = t.run(&["show", "shop.json", "hybrid"]);
    assert!(ok);
    assert!(out.contains("pass/mm"), "the table is the cutter's now:\n{out}");
}

#[test]
fn a_lasers_power_and_passes_typed_as_zero_are_refused_not_given_the_figures() {
    let t = Temp::new("laser-zero");
    t.run(&["init", "shop.json"]);

    // The review's case: a power typed as 0 is the user's own number, and is refused — it is
    // not saved as the full power a field left empty takes. An entered value is never changed
    // without approval.
    let (ok, _, err) = t.run(&["add", "shop.json", "--name", "zero power", "--kind", "laser", "--diameter", "0.1", "--cutting", "MDF,,,,,300,,0,2"]);
    assert!(!ok);
    assert!(err.contains("power above 0"), "{err}");

    // Passes typed as 0 likewise — the tool commands take 1 to 100.
    let (ok, _, err) =
        t.run(&["add", "shop.json", "--name", "zero passes", "--kind", "laser", "--diameter", "0.1", "--cutting", "MDF,,,,,300,,80,0"]);
    assert!(!ok);
    assert!(err.contains("passes run from 1 to 100"), "{err}");

    // Neither refusal added anything.
    let db: serde_json::Value = serde_json::from_str(&t.read("shop.json")).expect("json");
    let names: Vec<&str> = db["groups"]
        .as_array()
        .expect("groups")
        .iter()
        .flat_map(|g| g["tools"].as_array().expect("tools").iter())
        .map(|t| t["name"].as_str().expect("name"))
        .collect();
    assert!(!names.contains(&"zero power") && !names.contains(&"zero passes"), "{names:?}");

    // The figures typed are kept as typed…
    let (ok, _, err) = t.run(&["add", "shop.json", "--name", "typed", "--kind", "laser", "--diameter", "0.1", "--cutting", "MDF,,,,,300,,80,5"]);
    assert!(ok, "{err}");
    let (ok, out, _) = t.run(&["show", "shop.json", "typed"]);
    assert!(ok);
    assert!(out.contains("\"power_pct\": 80") && out.contains("\"passes\": 5"), "{out}");

    // …and an edit without --kind still gives the fields left empty the figures Carvepath
    // gives — the tool's kind before the edit says the tool is a laser's.
    let (ok, _, err) = t.run(&["edit", "shop.json", "typed", "--cutting", "Birch,,,,,250,,,"]);
    assert!(ok, "{err}");
    let (ok, out, _) = t.run(&["show", "shop.json", "typed"]);
    assert!(ok);
    assert!(out.contains("\"power_pct\": 100") && out.contains("\"passes\": 1"), "{out}");
}

#[test]
fn a_laser_row_left_without_a_speed_is_refused_not_given_the_routers_default() {
    let t = Temp::new("laser-nospeed");
    t.run(&["init", "shop.json"]);

    // The review's case: the speed field left empty, power and passes given. A cutter's row
    // takes Carvepath's default feed there, but a laser's is refused — the router's default is
    // three to five times a laser's speed, and a row saved at it would cut wrong.
    let (ok, _, err) = t.run(&["add", "shop.json", "--name", "a", "--kind", "laser", "--diameter", "0.1", "--cutting", "MDF,,,,,,,50,1"]);
    assert!(!ok);
    assert!(err.contains("needs its speed"), "{err}");

    // `edit` refuses it too: the tool's kind before the edit says the tool is a laser's.
    let (ok, _, err) =
        t.run(&["add", "shop.json", "--name", "b", "--kind", "laser", "--diameter", "0.1", "--cutting", "MDF,My laser,,,,300,,100,2,yes"]);
    assert!(ok, "{err}");
    let (ok, _, err) = t.run(&["edit", "shop.json", "b", "--cutting", "MDF,,,,,,,50,1"]);
    assert!(!ok);
    assert!(err.contains("needs its speed"), "{err}");

    // A cutter's row left without its feed still takes the default — the refusal is a laser's.
    let (ok, _, err) = t.run(&["add", "shop.json", "--name", "cutter", "--cutting", "MDF"]);
    assert!(ok, "{err}");
    let (ok, out, _) = t.run(&["show", "shop.json", "cutter"]);
    assert!(ok);
    assert!(out.contains("\"feed\": 1000"), "{out}");

    // The refusals added and changed nothing: "b" still holds the row it was given.
    let db: serde_json::Value = serde_json::from_str(&t.read("shop.json")).expect("json");
    let names: Vec<&str> = db["groups"]
        .as_array()
        .expect("groups")
        .iter()
        .flat_map(|g| g["tools"].as_array().expect("tools").iter())
        .map(|t| t["name"].as_str().expect("name"))
        .collect();
    assert!(!names.contains(&"a"), "{names:?}");
    let (ok, out, _) = t.run(&["show", "shop.json", "b"]);
    assert!(ok);
    assert!(out.contains("\"feed\": 300"), "{out}");
}

// ------------------------------------------------------------- materials ----

#[test]
fn material_restore_starters_makes_the_file_never_empty() {
    let t = Temp::new("matrestore");
    // With no file, `list` says how to make one.
    let (ok, _, err) = t.run(&["material", "list"]);
    assert!(!ok);
    assert!(err.contains("restore-starters"), "{err}");

    let (ok, out, err) = t.run(&["material", "restore-starters"]);
    assert!(ok, "{err}");
    assert!(out.contains("added 19 starter materials"), "{out}");
    let db: serde_json::Value = serde_json::from_str(&t.read("materials.json")).expect("json");
    assert!(db["materials"].as_array().expect("materials").len() >= 10, "a new database is never empty");

    // Again: nothing to add.
    let (ok, out, err) = t.run(&["material", "restore-starters"]);
    assert!(ok, "{err}");
    assert!(out.contains("already in"), "{out}");
}

#[test]
fn material_add_edit_copy_delete() {
    let t = Temp::new("matcrud");
    // Adding to a folder with no materials file makes one — with the starter set.
    let (ok, out, err) = t.run(&["material", "add", "--name", "Zelcore", "--category", "foam", "--thickness", "3/4in", "--thickness", "12"]);
    assert!(ok, "{err}");
    assert!(out.contains("made materials.json"), "{out}");
    let db: serde_json::Value = serde_json::from_str(&t.read("materials.json")).expect("json");
    let all = db["materials"].as_array().expect("materials").clone();
    assert!(all.len() > 10, "the starter set is in it too");
    let added = all.iter().find(|m| m["name"] == "Zelcore").expect("the new material");
    assert_eq!(added["category"], "foam");
    let th = added["thicknesses"].as_array().expect("thicknesses");
    assert!((th[0].as_f64().expect("f") - 19.05).abs() < 1e-9, "3/4 in is kept as mm: {th:?}");
    assert!((th[1].as_f64().expect("f") - 12.0).abs() < 1e-9);

    // A name clash is refused, in any case.
    let (ok, _, err) = t.run(&["material", "add", "--name", "zelcore"]);
    assert!(!ok);
    assert!(err.contains("already in the database"), "{err}");

    // Edit by name: rename, a warning, and a cuts_like by another material's name.
    let (ok, out, err) =
        t.run(&["material", "edit", "Zelcore", "--name", "Zelcore HDU", "--warning", "dust is an irritant", "--cuts-like", "HDU sign foam"]);
    assert!(ok, "{err}");
    assert!(out.contains("updated"), "{out}");
    let db: serde_json::Value = serde_json::from_str(&t.read("materials.json")).expect("json");
    let m = db["materials"].as_array().expect("materials").iter().find(|m| m["name"] == "Zelcore HDU").expect("renamed");
    assert_eq!(m["warning"], "dust is an irritant");
    assert!(m["cuts_like"].is_string(), "{m}");
    let like_id = m["cuts_like"].as_str().expect("id").to_string();
    assert!(db["materials"].as_array().expect("materials").iter().any(|x| x["id"] == like_id && x["name"] == "HDU sign foam"));

    // --no-cuts-like takes the answer away.
    let (ok, _, err) = t.run(&["material", "edit", "Zelcore HDU", "--no-cuts-like"]);
    assert!(ok, "{err}");
    let db: serde_json::Value = serde_json::from_str(&t.read("materials.json")).expect("json");
    let m = db["materials"].as_array().expect("materials").iter().find(|m| m["name"] == "Zelcore HDU").expect("still there");
    assert!(m.get("cuts_like").is_none(), "{m}");

    // Copy under a name, then delete it.
    let (ok, out, err) = t.run(&["material", "copy", "zelcore hdu", "--as", "Zelcore spare"]);
    assert!(ok, "{err}");
    assert!(out.contains("copied zelcore hdu as"), "{out}");
    let (ok, _, err) = t.run(&["material", "delete", "Zelcore spare"]);
    assert!(ok, "{err}");
    let db: serde_json::Value = serde_json::from_str(&t.read("materials.json")).expect("json");
    assert!(!db["materials"].as_array().expect("materials").iter().any(|m| m["name"] == "Zelcore spare"));

    // A bad thickness and a bad category are plain errors.
    let (ok, _, err) = t.run(&["material", "edit", "Zelcore HDU", "--thickness", "soon"]);
    assert!(!ok);
    assert!(err.contains("not a thickness"), "{err}");
    // A fraction with no unit is refused: it would read as a fraction of a millimetre.
    let (ok, _, err) = t.run(&["material", "edit", "Zelcore HDU", "--thickness", "3/4"]);
    assert!(!ok);
    assert!(err.contains("not a thickness"), "{err}");
    let (ok, _, err) = t.run(&["material", "edit", "Zelcore HDU", "--category", "cheese"]);
    assert!(!ok);
    assert!(err.contains("not a category"), "{err}");
}

#[test]
fn a_copy_does_not_carry_other_names() {
    let t = Temp::new("matcopy");
    t.run(&["material", "restore-starters"]);
    // The review's case: copying Softwood, whose other names include Pine. A copy that carried
    // them over would name two materials the same — a name finds one material, as in the host's
    // copy — so the copy gets none of them, and the original keeps its own.
    let (ok, out, err) = t.run(&["material", "copy", "Softwood"]);
    assert!(ok, "{err}");
    assert!(out.contains("copied Softwood as"), "{out}");
    let db: serde_json::Value = serde_json::from_str(&t.read("materials.json")).expect("json");
    let all = db["materials"].as_array().expect("materials");
    let copy = all.iter().find(|m| m["name"] == "Softwood copy").expect("the copy");
    assert!(copy.get("other_names").is_none() || copy["other_names"].as_array().expect("names").is_empty(), "{copy}");
    let orig = all.iter().find(|m| m["name"] == "Softwood").expect("the original");
    assert_eq!(orig["other_names"].as_array().expect("names").len(), 4, "{orig}");
}

/// A folder with deliberate gaps in it: a cutting row no database entry answers, a material no
/// tool holds data for, a lender (`cuts_like`) whose rows are counted for both, and a name-list
/// gap in both directions. The report must find all of them — and only those.
fn gapped_folder(t: &Temp) {
    let shop = serde_json::json!({
        "version": 1,
        "materials": ["MDF", "Unobtainium"],
        "machines": ["M"],
        "groups": [{
            "name": "G",
            "tools": [{
                "id": "t1", "name": "bit",
                "geometry": {"kind": "end_mill", "diameter": 6.0, "angle_deg": 90.0, "flutes": 2},
                "cutting": [
                    {"material": "MDF", "machine": "M", "pass_depth": 1.0, "stepover": 0.4, "rpm": 18000.0, "feed": 2000.0, "plunge_feed": 600.0},
                    {"material": "Birch plywood", "machine": "M", "pass_depth": 1.0, "stepover": 0.4, "rpm": 18000.0, "feed": 2000.0, "plunge_feed": 600.0},
                    {"material": "Unobtainium", "machine": "M", "pass_depth": 1.0, "stepover": 0.4, "rpm": 18000.0, "feed": 2000.0, "plunge_feed": 600.0},
                    {"material": "", "machine": "M", "pass_depth": 1.0, "stepover": 0.4, "rpm": 18000.0, "feed": 2000.0, "plunge_feed": 600.0},
                ],
                "numbers": [],
            }],
        }],
    });
    std::fs::write(t.0.join("shop.json"), serde_json::to_string_pretty(&shop).expect("json")).expect("write");
    let mats = serde_json::json!({
        "version": 1,
        "materials": [
            {"id": "mdf", "name": "MDF", "category": "wood"},
            {"id": "birch", "name": "Birch", "category": "wood", "other_names": ["Birch plywood"], "cuts_like": "mdf"},
            {"id": "ply", "name": "Plywood", "category": "wood"},
        ],
    });
    std::fs::write(t.0.join("materials.json"), serde_json::to_string_pretty(&mats).expect("json")).expect("write");
}

/// What a new user has before changing anything is nothing to be warned about.
#[test]
fn a_fresh_starter_set_has_no_warnings() {
    let t = Temp::new("freshstarters");
    for make in [&["init", "shop.json"][..], &["machine", "restore-starters"], &["material", "restore-starters"]] {
        let (ok, _, err) = t.run(make);
        assert!(ok, "{err}");
    }
    let (ok, out, err) = t.run(&["check", "shop.json"]);
    assert!(ok, "{err}");
    assert_eq!((out.lines().count(), err.as_str()), (1, ""), "{out}");
    assert!(out.starts_with("OK: 14 tools"), "{out}");
    // The two starters no tool cuts still say so in the list.
    let (_, out, _) = t.run(&["material", "list", "--json"]);
    let rows: Vec<serde_json::Value> = serde_json::from_str(&out).expect("json");
    let uncut: Vec<&str> = rows.iter().filter(|m| m["rows"] == 0).map(|m| m["name"].as_str().expect("name")).collect();
    assert_eq!(uncut, ["ABS", "Carbon fibre"]);
}

#[test]
fn check_and_list_report_coherence_on_a_gapped_folder() {
    let t = Temp::new("matcoherence");
    gapped_folder(&t);

    let (ok, out, err) = t.run(&["check", "shop.json"]);
    assert!(ok, "{err}");
    // The orphan row: named by no database material, and no lender's either.
    assert!(out.contains("cutting data names 'Unobtainium'"), "{out}");
    assert!(out.contains("'Unobtainium' is in its material list but the database has no entry"), "{out}");
    // A material without cutting data, or left out of Carvepath's list, is nothing to fix.
    assert!(!out.contains("Birch") && !out.contains("Plywood"), "{out}");
    // What is right is not warned about: MDF is listed and backed; the empty row serves any job.
    assert!(!out.contains("'MDF' is in its material list but"), "{out}");
    assert!(!out.contains("names ''"), "{out}");

    // The usage counts fold names and reach the lender's rows: Birch serves its own row and
    // MDF's (it cuts like MDF); MDF serves its own.
    let (ok, out, err) = t.run(&["material", "list", "--json"]);
    assert!(ok, "{err}");
    let rows: Vec<serde_json::Value> = serde_json::from_str(&out).expect("json");
    let usage = |id: &str| rows.iter().find(|m| m["id"] == id).expect("material");
    assert_eq!(usage("mdf")["rows"], 1, "{rows:?}");
    assert_eq!(usage("mdf")["tools"], 1);
    assert_eq!(usage("birch")["rows"], 2, "{rows:?}");
    assert_eq!(usage("ply")["rows"], 0);

    // And the text table shows the same.
    let (ok, out, _) = t.run(&["material", "list"]);
    assert!(ok);
    assert!(out.contains("Birch"), "{out}");
    assert!(out.contains("cuts like") || out.contains("MDF"), "{out}");
}

#[test]
fn material_delete_says_what_the_tool_databases_still_hold() {
    let t = Temp::new("matdelete");
    gapped_folder(&t);
    let (ok, out, err) = t.run(&["material", "delete", "MDF"]);
    assert!(ok, "{err}");
    assert!(out.contains("deleted MDF"), "{out}");
    assert!(out.contains("still name it"), "{out}");
    assert!(out.contains("shop.json (1)"), "{out}");
    // The material is gone from the database, and the lenders no longer name one.
    let db: serde_json::Value = serde_json::from_str(&t.read("materials.json")).expect("json");
    let all = db["materials"].as_array().expect("materials");
    assert!(!all.iter().any(|m| m["name"] == "MDF"));
    assert!(!all.iter().any(|m| m.get("cuts_like").is_some()), "{all:?}");
    // The tool database is untouched: the CLI leaves its rows for `check` to find.
    let shop: serde_json::Value = serde_json::from_str(&t.read("shop.json")).expect("json");
    let rows = &shop["groups"][0]["tools"][0]["cutting"];
    assert_eq!(rows.as_array().expect("cutting").len(), 4);
}

#[test]
fn material_commands_take_an_explicit_file() {
    let t = Temp::new("matfile");
    let (ok, out, err) = t.run(&["material", "restore-starters", "--materials", "elsewhere.json"]);
    assert!(ok, "{err}");
    assert!(out.contains("elsewhere.json"), "{out}");
    assert!(t.0.join("elsewhere.json").exists());
    assert!(!t.0.join("materials.json").exists(), "the default file is not touched");
    // The folder beside the file is scanned for usage, not the cwd's.
    let (ok, out, err) = t.run(&["material", "list", "--materials", "elsewhere.json"]);
    assert!(ok, "{err}");
    assert!(out.contains("Softwood"), "{out}");
}

#[test]
fn check_notes_a_materials_file_it_cannot_read_without_failing() {
    let t = Temp::new("matbrokenmats");
    let (ok, _, err) = t.run(&["init", "shop.json"]);
    assert!(ok, "{err}");
    // A materials.json that cannot be read beside the file: a note, not a failed check — the
    // tool file is fine, and the report was never meant to change the exit code.
    std::fs::write(t.0.join("materials.json"), [0xff, 0xfe, 0xfd]).expect("write");
    let (ok, out, err) = t.run(&["check", "shop.json"]);
    assert!(ok, "the check must still pass: {out}{err}");
    assert!(err.contains("materials.json"), "{err}");
    assert!(err.contains("can't be read"), "{err}");
    // Given explicitly with --materials, reading it is the question — and it fails.
    let (ok, _, err) = t.run(&["check", "shop.json", "--materials", "materials.json"]);
    assert!(!ok);
    assert!(err.contains("materials.json"), "{err}");
}

#[test]
fn material_list_says_when_the_folder_holds_no_tool_databases() {
    let t = Temp::new("matnolib");
    t.run(&["material", "restore-starters"]);
    // A folder with materials.json and no tool database beside it — SolidCraft keeps its
    // materials.json beside the tool-libraries folder, not inside it. Every material would
    // count as unused; instead the note says there is nothing to count against, and the table
    // is still there.
    let (ok, out, err) = t.run(&["material", "list"]);
    assert!(ok, "{err}");
    assert!(err.contains("no tool databases"), "{err}");
    assert!(out.contains("Softwood"), "{out}");
}

#[test]
fn names_are_counted_the_way_the_host_counts_them() {
    let t = Temp::new("matfolded");
    // A folder where a cutting row is named " mdf " — trimmed and lowercased, the host counts
    // it as MDF — and a list entry "MDF".
    let shop = serde_json::json!({
        "version": 1,
        "materials": ["MDF"],
        "machines": ["M"],
        "groups": [{
            "name": "G",
            "tools": [{
                "id": "t1", "name": "bit",
                "geometry": {"kind": "end_mill", "diameter": 6.0, "angle_deg": 90.0, "flutes": 2},
                "cutting": [
                    {"material": " mdf ", "machine": "M", "pass_depth": 1.0, "stepover": 0.4, "rpm": 18000.0, "feed": 2000.0, "plunge_feed": 600.0},
                ],
                "numbers": [],
            }],
        }],
    });
    std::fs::write(t.0.join("shop.json"), serde_json::to_string_pretty(&shop).expect("json")).expect("write");
    let mats = serde_json::json!({
        "version": 1,
        "materials": [
            {"id": "mdf", "name": "MDF", "category": "wood"},
            {"id": "ply", "name": "Plywood", "category": "wood"},
        ],
    });
    std::fs::write(t.0.join("materials.json"), serde_json::to_string_pretty(&mats).expect("json")).expect("write");

    // The report's usage counts the folded row for MDF.
    let (ok, out, err) = t.run(&["material", "list", "--json"]);
    assert!(ok, "{err}");
    let rows: Vec<serde_json::Value> = serde_json::from_str(&out).expect("json");
    let mdf = rows.iter().find(|m| m["id"] == "mdf").expect("mdf");
    assert_eq!(mdf["rows"], 1, "{rows:?}");

    // And the CLI's delete note counts it too: the rows a delete leaves behind are counted as
    // the host counts them.
    let (ok, out, err) = t.run(&["material", "delete", "MDF"]);
    assert!(ok, "{err}");
    assert!(out.contains("shop.json (1)"), "{out}");
}

#[test]
fn tool_numbers_run_to_the_hosts_range() {
    let t = Temp::new("numbers");
    t.run(&["init", "shop.json"]);

    // The host's engine takes numbers 1 to 9999, so a number above the old 40 cap is one the
    // tool may take — past the old cap's edge and at the range's top alike. (Not 90: the
    // starter's laser holds T90, and a clash is refused on its own terms.)
    let (ok, _, err) = t.run(&["add", "shop.json", "--name", "big t", "--diameter", "6", "--number", "Generic GRBL router,45"]);
    assert!(ok, "{err}");
    let (ok, out, _) = t.run(&["show", "shop.json", "big t"]);
    assert!(ok && out.contains("Generic GRBL router: 45"), "{out}");
    let (ok, _, err) = t.run(&["add", "shop.json", "--name", "top", "--diameter", "6", "--number", "Generic GRBL router,9999"]);
    assert!(ok, "{err}");

    // edit takes a new number inside the range, replacing the machine's row.
    let (ok, _, err) = t.run(&["edit", "shop.json", "big t", "--number", "Generic GRBL router,1234"]);
    assert!(ok, "{err}");
    let (ok, out, _) = t.run(&["show", "shop.json", "big t"]);
    assert!(ok && out.contains("Generic GRBL router: 1234"), "{out}");

    // Outside the range — 0 and anything above 9999 — is refused in the range's own words, and
    // the database is unchanged.
    let (ok, _, err) = t.run(&["add", "shop.json", "--name", "zero", "--diameter", "6", "--number", "Generic GRBL router,0"]);
    assert!(!ok);
    assert!(err.contains("1 to 9999"), "{err}");
    let (ok, _, err) = t.run(&["add", "shop.json", "--name", "over", "--diameter", "6", "--number", "Generic GRBL router,10000"]);
    assert!(!ok);
    assert!(err.contains("1 to 9999"), "{err}");
    let (ok, out, _) = t.run(&["check", "shop.json"]);
    assert!(ok && out.contains("16 tools"), "{out}");
}

#[test]
fn a_copy_takes_the_next_free_number_past_the_old_cap() {
    let t = Temp::new("copy-41");
    t.run(&["init", "shop.json"]);

    // Fill the machine's numbers to the old cap: 28 more tools at 13..=40, cloned from the
    // starter's first tool with their own ids and names.
    let mut doc: serde_json::Value = serde_json::from_str(&t.read("shop.json")).expect("json");
    let tools = doc["groups"][0]["tools"].as_array_mut().expect("tools");
    let proto = tools[0].clone();
    for (i, n) in (13..=40).enumerate() {
        let mut c = proto.clone();
        c["id"] = serde_json::json!(format!("fill-{}", i + 1));
        c["name"] = serde_json::json!(format!("Fill bit {}", i + 1));
        c["numbers"] = serde_json::json!([{ "machine": "Generic GRBL router", "number": n }]);
        tools.push(c);
    }
    std::fs::write(t.0.join("shop.json"), serde_json::to_string(&doc).expect("json")).expect("write");

    // Every number from 1 to 40 is taken; the copy's next free number is 41, where the old
    // cap's search would have found none.
    let (ok, _, err) = t.run(&["copy", "shop.json", "T3"]);
    assert!(ok, "{err}");
    let (ok, out, _) = t.run(&["show", "shop.json", "6 mm end mill copy"]);
    assert!(ok && out.contains("Generic GRBL router: 41"), "{out}");
}

#[test]
fn an_import_keeps_a_number_above_the_old_cap() {
    let t = Temp::new("import-90");
    // An empty library, so the engine's laser file arrives whole: its T90 is kept, not dropped.
    t.run(&["init", "shop.json", "--empty"]);

    // The engine's own laser file, at its T90: an import keeps a number the library does not
    // already use, whatever its size — the cap never touched imports, and the next-free search
    // behind copy and auto-numbering now reaches past 40 too.
    std::fs::write(t.0.join("other.json"), include_str!("data/carvepath-laser.json")).expect("seed");
    let (ok, _, err) = t.run(&["import", "shop.json", "other.json"]);
    assert!(ok, "{err}");

    let doc: serde_json::Value = serde_json::from_str(&t.read("shop.json")).expect("json");
    let laser = doc["groups"]
        .as_array()
        .expect("groups")
        .iter()
        .flat_map(|g| g["tools"].as_array().expect("tools"))
        .find(|t| t["id"] == "xtool-d1-pro-10-w-laser")
        .expect("the imported laser");
    assert_eq!(laser["numbers"], serde_json::json!([{ "machine": "My router", "number": 90 }]));
}

#[test]
fn machine_commands_end_to_end() {
    let t = Temp::new("machines");
    let (ok, out, err) = t.run(&["machine", "add", "--name", "Shop", "--travel-x", "810", "--home", "0,-5,20", "--units", "in"]);
    assert!(ok, "{err}");
    assert!(out.contains("2 starter machines"), "{out}");
    let db: serde_json::Value = serde_json::from_str(&t.read("machines.json")).expect("json");
    let shop = &db["machines"][2];
    assert_eq!((&shop["name"], &shop["spindle"], &shop["laser"]), (&"Shop".into(), &true.into(), &false.into()));
    assert_eq!((&shop["travel_x"], &shop["home_y"], &shop["units"]), (&810.0.into(), &(-5.0).into(), &"inch".into()));

    let (ok, _, err) = t.run(&["machine", "edit", "shop", "--travel-x", "none", "--controller", "marlin"]);
    assert!(ok, "{err}");
    assert!(!t.read("machines.json").contains("travel_x"));
    // Refused changes and typing mistakes leave the file alone.
    let before = t.read("machines.json");
    for args in [
        &["machine", "edit", "shop", "--tool-change", "m6"][..],
        &["machine", "edit", "shop", "--spindle", "no"],
        &["machine", "edit", "shop", "--home", "0,0"],
        &["machine", "edit", "shop", "--name", " "],
        &["machine", "edit", "shop", "--travle-x", "3"],
        &["machine", "add", "--name", "SHOP"],
        &["machine", "delete", "nothing"],
    ] {
        assert!(!t.run(args).0, "{args:?}");
    }
    assert_eq!(t.read("machines.json"), before);
    let (ok, out, err) = t.run(&["machine", "list"]);
    assert!(ok, "{err}");
    assert!(out.contains("xTool D1 Pro") && out.contains("Marlin"), "{out}");
    assert!(!err.contains("machines.json"), "the library is no broken tool database: {err}");
}

#[test]
fn a_machines_file_that_cannot_be_read_is_never_written_over() {
    let t = Temp::new("machinesbroken");
    for text in ["not json", r#"{"version": 99, "machines": []}"#] {
        std::fs::write(t.0.join("machines.json"), text).expect("write");
        for args in [&["machine", "restore-starters"][..], &["machine", "add", "--name", "Shop"], &["machine", "delete", "Shop"]] {
            let (ok, _, err) = t.run(args);
            assert!(!ok && err.contains("machines.json"), "{args:?}: {err}");
        }
        assert_eq!(t.read("machines.json"), text);
    }
}

/// SolidCraft's data folder: machines.json, with the tool databases in a folder below it.
#[test]
fn renaming_a_machine_keeps_its_tools_and_deleting_it_names_them() {
    let t = Temp::new("machinetools");
    std::fs::create_dir(t.0.join("tool-libraries")).expect("folder");
    let shop = "tool-libraries/shop.json";
    assert!(t.run(&["init", shop, "--empty"]).0);
    let (ok, _, err) = t.run(&["add", shop, "--name", "Old bit", "--diameter", "6", "--cutting", "MDF,Mill,1,0.4,18000,2000,600"]);
    assert!(ok, "{err}");
    assert!(!t.read(shop).contains("machine_id"), "made before the library: linked by name alone");
    assert!(t.run(&["machine", "add", "--name", "Mill"]).0);

    let (ok, out, err) = t.run(&["machine", "edit", "mill", "--name", "Big mill", "--library", "shop"]);
    assert!(ok, "{err}");
    assert!(out.contains("linked"), "{out}");
    assert!(t.read(shop).contains("machine_id"));
    let (_, out, _) = t.run(&["machine", "list", "--json"]);
    let list: serde_json::Value = serde_json::from_str(&out).expect("json");
    assert_eq!((&list[2]["name"], &list[2]["tools"], &list[2]["library"]), (&"Big mill".into(), &1.into(), &"shop".into()));

    let before = t.read(shop);
    let (ok, out, err) = t.run(&["machine", "delete", "Big mill"]);
    assert!(ok, "{err}");
    assert!(out.contains("Old bit") && out.contains("shop.json"), "{out}");
    assert_eq!(t.read(shop), before, "the tools are left as they are");
}

/// SolidCraft renames a machine in the machine library alone: the tools go by its id. A number a
/// tool has there is still taken under the new name, and a new database has an id of its own.
#[test]
fn a_renamed_machine_keeps_its_numbers_taken() {
    let t = Temp::new("renamed-machine");
    let machines = |name: &str| {
        let text = camcarve_vault::starter::MACHINES.replace("Generic GRBL router", name);
        std::fs::write(t.0.join("machines.json"), text).expect("write");
    };
    machines("Generic GRBL router");
    assert!(t.run(&["init", "shop.json"]).0);
    let made: serde_json::Value = serde_json::from_str(&t.read("shop.json")).expect("json");
    assert!(made["id"].as_str().is_some_and(camcarve_vault::ids::is_guid), "init gives the database its id: {}", made["id"]);

    machines("Shop router");
    let before = t.read("shop.json");
    let (ok, _, err) = t.run(&["add", "shop.json", "--name", "New bit", "--diameter", "6", "--number", "Shop router,1"]);
    assert!(!ok && err.contains("T1 on Shop router is already '1/8 in end mill'"), "{err}");
    let (ok, _, err) = t.run(&["edit", "shop.json", "1/4 in end mill", "--number", "Shop router,1"]);
    assert!(!ok && err.contains("already"), "{err}");
    assert_eq!(t.read("shop.json"), before, "a refused change writes nothing");

    // A number given under the new name replaces the tool's own there; a copy takes a free one.
    let (ok, _, err) = t.run(&["edit", "shop.json", "1/8 in end mill", "--number", "Shop router,77"]);
    assert!(ok, "{err}");
    let (ok, _, err) = t.run(&["copy", "shop.json", "1/8 in end mill"]);
    assert!(ok, "{err}");
    let lib: serde_json::Value = serde_json::from_str(&t.read("shop.json")).expect("json");
    let mut numbers: Vec<u64> = Vec::new();
    for tool in lib["groups"].as_array().expect("groups").iter().flat_map(|g| g["tools"].as_array().expect("tools")) {
        let on: Vec<&serde_json::Value> = tool["numbers"].as_array().into_iter().flatten().filter(|n| n["machine"] == "Shop router").collect();
        assert!(on.len() <= 1, "one number a machine: {tool}");
        numbers.extend(on.iter().filter_map(|n| n["number"].as_u64()));
    }
    let all = numbers.len();
    numbers.sort_unstable();
    numbers.dedup();
    assert!(all > 5 && numbers.len() == all && numbers.contains(&77), "{numbers:?}");
    assert!(!t.read("shop.json").contains("Generic GRBL router"), "the names follow the rename, the name list too");
}
