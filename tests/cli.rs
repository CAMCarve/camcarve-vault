//! End-to-end tests: the real binary, real files, real exit codes.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};

static COUNTER: AtomicU32 = AtomicU32::new(0);

fn tooldb(dir: &Path) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_tooldb"));
    c.current_dir(dir);
    c
}

/// A throwaway directory per test, removed when the test ends.
struct Temp(PathBuf);

impl Temp {
    fn new(tag: &str) -> Temp {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("tooldb-test-{}-{tag}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        Temp(dir)
    }

    fn run(&self, args: &[&str]) -> (bool, String, String) {
        let out = tooldb(&self.0).args(args).output().expect("run tooldb");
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
    assert!(out.contains("12 tools in 6 groups"), "{out}");

    let (ok, out, err) = t.run(&["check", "shop.json"]);
    assert!(ok, "{err}");
    assert!(out.starts_with("OK: 12 tools"), "{out}");

    let (ok, out, _) = t.run(&["list", "shop.json"]);
    assert!(ok);
    assert!(out.contains("1/4 in end mill"), "{out}");
    assert!(out.contains("60 deg V-bit"), "{out}");
    assert!(out.contains("V-Bits"), "{out}");

    // --json gives machine-readable rows that parse.
    let (ok, out, _) = t.run(&["list", "shop.json", "--json"]);
    assert!(ok);
    let rows: Vec<serde_json::Value> = serde_json::from_str(&out).expect("valid json");
    assert_eq!(rows.len(), 12);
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
        "MDF,My router,1.2,0.4,18000,2400,700",
    ]);
    assert!(ok, "{err}");
    assert!(out.contains("added 6-mm-upcut"), "{out}");

    // Auto-numbering: the starter set's one machine got the next free number, 13.
    let (_, out, _) = t.run(&["show", "shop.json", "6-mm-upcut"]);
    assert!(out.contains("My router: 13"), "{out}");

    // Editing by name works; the id never changes.
    let (ok, _, err) = t.run(&["edit", "shop.json", "6 mm upcut", "--units", "mm", "--angle", "0"]);
    assert!(ok, "{err}");
    let doc: serde_json::Value = serde_json::from_str(&t.read("shop.json")).expect("json");
    let tool = doc["groups"][0]["tools"].as_array().expect("array").iter().find(|t| t["name"] == "6 mm upcut").expect("tool");
    assert_eq!(tool["id"], "6-mm-upcut");
    assert_eq!(tool["units"], "mm");

    // A duplicate name is refused, and the file is untouched.
    let (ok, _, err) = t.run(&["add", "shop.json", "--name", "6 mm upcut"]);
    assert!(!ok);
    assert!(err.contains("already"), "{err}");

    let (ok, _, err) = t.run(&["delete", "shop.json", "6-mm-upcut"]);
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
    assert!(err.contains("tooldb init"), "{err}");

    t.run(&["init", "shop.json"]);
    // A bad flag value is refused and the database is unchanged.
    let (ok, _, err) = t.run(&["add", "shop.json", "--name", "x", "--diameter", "huge"]);
    assert!(!ok);
    assert!(err.contains("not a number"), "{err}");
    let (ok, out, _) = t.run(&["check", "shop.json"]);
    assert!(ok && out.contains("12 tools"), "{out}");

    // A bad tool kind lists the choices.
    let (ok, _, err) = t.run(&["add", "shop.json", "--name", "x", "--kind", "spade"]);
    assert!(!ok);
    assert!(err.contains("end_mill"), "{err}");

    // No command at all: usage, exit code 2.
    let out = tooldb(&t.0).output().expect("run");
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
    assert!(out.contains("imported 12 tools"), "{out}");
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
    assert!(t.0.join("carvepath-tools.json").exists());
    let (ok, out, err) = t.run(&["show", "T1"]);
    assert!(ok, "{err}");
    assert!(out.contains("1/8 in end mill"), "{out}");
}
// ------------------------------------------------------- review fixes, Dec 2026 ----

fn code(t: &Temp, args: &[&str]) -> (Option<i32>, String, String) {
    let out = tooldb(&t.0).args(args).output().expect("run tooldb");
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
    assert!(out.contains("6-mm-end-mill-copy"), "{out}");
    let (ok, out, _) = t.run(&["show", "shop.json", "6 mm end mill copy"]);
    assert!(ok && out.contains("group:   End Mills") && out.contains("My router: 13"), "{out}");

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
    assert!(out.contains("12 renamed") && out.contains("12 tool numbers left off"), "{out}");
    let (_, out, _) = t.run(&["check", "a.json"]);
    assert!(!out.contains("warning"), "{out}");
}

#[test]
fn import_a_vectric_database_onto_my_machine() {
    let t = Temp::new("vtdb");
    std::fs::write(t.0.join("tools.vtdb"), include_bytes!("data/vectric-sample.vtdb")).expect("write");
    let (ok, _, err) = t.run(&["init", "shop.json", "--empty"]);
    assert!(ok, "{err}");
    let (ok, out, err) = t.run(&["import", "shop.json", "tools.vtdb", "--machine", "My router"]);
    assert!(ok, "{err}");
    assert!(out.contains("imported 7 tools"), "{out}");
    assert!(err.contains("form tool"), "the left-out tool is reported: {err}");
    let (ok, out, _) = t.run(&["show", "shop.json", "T3", "--machine", "My router"]);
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
