//! The machine library, without a process involved.

use camcarve_vault::machines::{starter_machines, Dialect, Machine, Machines, ToolChange};
use camcarve_vault::ops::{machine_add, machine_copy, machine_delete, machine_edit, MachineSpec};
use camcarve_vault::starter::MACHINES;

fn named(name: &str) -> MachineSpec {
    MachineSpec { name: Some(name.into()), spindle: Some(true), ..MachineSpec::default() }
}

#[test]
fn solidcrafts_file_saves_byte_for_byte() {
    assert_eq!(starter_machines().to_text().expect("text"), MACHINES);
    assert_eq!(Machines::parse(MACHINES).expect("parse").to_text().expect("text"), MACHINES);
}

/// Every field set, in the order SolidCraft writes them, and fields no version knows yet.
#[test]
fn a_full_machine_saves_byte_for_byte() {
    let text = r#"{
  "version": 1,
  "machines": [
    {
      "id": "7zzk3v0a5n4p2q8r9s1t6w0x3y",
      "name": "Shop CNC",
      "notes": "By the door",
      "spindle": true,
      "laser": true,
      "dialect": "linux_cnc",
      "units": "inch",
      "tool_change": "m6",
      "spindle_start": "none",
      "spindle_delay_s": 2.5,
      "safe_z": 6.35,
      "plunge_gap": 1.0,
      "home_x": -10.0,
      "home_y": 5.0,
      "home_z": 25.0,
      "return_home": false,
      "laser_setup": {
        "s_max": 255.0,
        "dynamic_power": false,
        "enable_steppers": false,
        "air_assist_codes": true,
        "return_home": false,
        "later": "kept"
      },
      "travel_x": 810.0,
      "travel_y": 812.8,
      "travel_z": 120.0,
      "max_rpm": 24000.0,
      "max_feed": 5000.0,
      "library": "Shop",
      "library_id": "lib-1",
      "probe": {
        "z": 1
      }
    }
  ],
  "later": [
    1
  ]
}"#;
    assert_eq!(Machines::parse(text).expect("parse").to_text().expect("text"), text);
}

#[test]
fn unreadable_and_newer_files_are_refused() {
    assert!(Machines::parse("").is_err());
    assert!(Machines::parse(r#"{"version": 2, "machines": []}"#).expect_err("newer").contains("newer"));
    // A controller this version has never heard of is not turned into another one.
    let text = MACHINES.replacen("\"dialect\": \"grbl\"", "\"dialect\": \"heidenhain\"", 1);
    assert!(Machines::parse(&text).is_err());
}

#[test]
fn the_rules_are_solidcrafts() {
    type Break = (&'static str, fn(&mut Machine));
    let broken: [Break; 14] = [
        ("needs an id", |m| m.id.clear()),
        ("needs a name", |m| m.name = " ".into()),
        ("at most 64", |m| m.name = "x".repeat(65)),
        ("a spindle, a laser or both", |m| m.spindle = false),
        ("safe Z", |m| m.safe_z = 0.0),
        ("(Z2) must not be above", |m| m.plunge_gap = Some(5.1)),
        ("home Z", |m| m.home_z = 0.0),
        ("home position", |m| m.home_x = f64::NAN),
        ("Marlin has no tool change", |m| (m.dialect, m.tool_change) = (Dialect::Marlin, ToolChange::M6)),
        ("0 to 600", |m| m.spindle_delay_s = f64::NAN),
        ("full-power S", |m| m.laser_setup.s_max = 0.5),
        ("X travel", |m| m.travel_x = Some(0.0)),
        ("not a path", |m| m.library = Some("a/b".into())),
        ("without .json", |m| m.library = Some("Shop.JSON".into())),
    ];
    for (message, breaks) in broken {
        let mut db = starter_machines();
        breaks(&mut db.machines[0]);
        let e = db.check().expect_err(message);
        assert!(e.contains(message), "{message}: {e}");
    }
}

#[test]
fn names_are_one_machines_each_in_any_case() {
    let mut db = starter_machines();
    assert!(machine_add(&mut db, &named(" generic grbl ROUTER ")).is_err());
    assert!(machine_edit(&mut db, "xTool D1 Pro", &named("Generic GRBL Router")).is_err());
    assert!(machine_copy(&mut db, "xTool D1 Pro", Some("xtool d1 pro")).is_err());
    assert_eq!(db, starter_machines(), "a refused change leaves the library as it was");
    // Its own name in another case is no clash.
    machine_edit(&mut db, "xtool d1 pro", &MachineSpec { name: Some("XTool D1 Pro".into()), ..MachineSpec::default() }).expect("edit");
    assert_eq!(db.machines[1].name, "XTool D1 Pro");
}

/// A machine made again under an old name is another machine: it must not take over the old
/// one's cutting data.
#[test]
fn ids_are_never_used_again() {
    let mut db = starter_machines();
    let first = machine_add(&mut db, &named("Shop")).expect("add");
    // A version 4 GUID, in 26 base-32 digits.
    let bits = first.bytes().fold(0u128, |n, b| n << 5 | b"0123456789abcdefghjkmnpqrstvwxyz".iter().position(|d| *d == b).expect("digit") as u128);
    assert_eq!((first.len(), bits >> 76 & 0xf, bits >> 62 & 3), (26, 4, 2));
    machine_edit(&mut db, "shop", &named("Garage")).expect("rename");
    assert_eq!(db.find("Garage").expect("found").id, first);
    machine_delete(&mut db, "garage").expect("delete");
    assert_ne!(machine_add(&mut db, &named("Shop")).expect("add"), first);
    let copy = machine_copy(&mut db, "Shop", None).expect("copy");
    assert_eq!(db.find("Shop copy").expect("found").id, copy);
    machine_copy(&mut db, "Shop", None).expect("copy");
    assert!(db.find("Shop copy 2").is_some());
}

#[test]
fn a_spec_clears_with_null_and_leaves_what_it_does_not_name() {
    let mut db = starter_machines();
    let spec = |json: &str| serde_json::from_str::<MachineSpec>(json).expect("spec");
    machine_edit(&mut db, "generic-grbl-router", &spec(r#"{"travel_x": 800, "max_rpm": 24000, "library": "Shop"}"#)).expect("edit");
    db.machines[0].library_id = Some("lib-1".into());
    machine_edit(&mut db, "generic-grbl-router", &spec(r#"{"travel_x": null, "library": "Shop"}"#)).expect("edit");
    let m = &db.machines[0];
    assert_eq!((m.travel_x, m.max_rpm, m.library_id.as_deref()), (None, Some(24000.0), Some("lib-1")));
    machine_edit(&mut db, "generic-grbl-router", &spec(r#"{"library": null}"#)).expect("edit");
    assert_eq!((&db.machines[0].library, &db.machines[0].library_id), (&None, &None));
}

#[test]
fn restoring_starters_leaves_what_is_there() {
    let mut db = Machines::default();
    machine_add(&mut db, &named("GENERIC GRBL ROUTER")).expect("add");
    let (added, skipped) = db.restore_starters();
    assert_eq!(added, ["xTool D1 Pro"]);
    assert_eq!(skipped, [("Generic GRBL router".to_string(), "GENERIC GRBL ROUTER".to_string())]);
    assert_eq!(db.restore_starters().0, Vec::<String>::new());
}
