//! Vectric .vtdb import, against a made-up database built by `tests/data/vectric-sample.sql`.

use camcarve_vault::db::{Library, ToolKind, Units};
use camcarve_vault::ops;
use camcarve_vault::sqlite::Db;
use camcarve_vault::vectric;

const VTDB: &[u8] = include_bytes!("data/vectric-sample.vtdb");

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}

#[test]
fn sqlite_reads_short_rows_overflow_and_multi_page_tables() {
    let db = Db::open(VTDB).expect("open");
    let materials = db.table("material").expect("material");
    assert_eq!(materials.rows.len(), 303, "every row of a table spanning several pages");
    let cutting = db.table("tool_cutting_data").expect("cutting");
    let ball = cutting.rows.iter().find(|r| cutting.get(r, "id").as_str() == Some("c-ball-mdf")).expect("row");
    assert_eq!(cutting.get(ball, "tool_number").as_i64(), None, "a row written before the column was added");
    let geometry = db.table("tool_geometry").expect("geometry");
    let upcut = geometry.rows.iter().find(|r| geometry.get(r, "id").as_str() == Some("g-upcut")).expect("row");
    let notes = geometry.get(upcut, "notes").as_str().expect("notes");
    assert_eq!(notes.len(), "Long note: ".len() + 4000, "a value continued on overflow pages");
    assert!(db.table("nope").is_err());
}

#[test]
fn vectric_tools_convert_to_carvepath() {
    let v = vectric::read(VTDB).expect("read");
    let lib = &v.library;
    let groups: Vec<&str> = lib.groups.iter().map(|g| g.name.as_str()).collect();
    assert_eq!(groups, ["Mine / End Mills", "Mine / Carving", "Mine / Odd"], "folders in sibling order");
    assert_eq!(lib.machines, ["Test Router"], "only the machines the tools use");
    assert_eq!(lib.materials.len(), 303, "every material, used or not");
    let tool = |name: &str| lib.tools().map(|(_, t)| t).find(|t| t.name == name).unwrap_or_else(|| panic!("no tool '{name}'"));

    // An inch end mill: sizes and feeds in mm and mm/min, stepover a fraction, its number.
    let upcut = tool("1/4\" Upcut");
    assert_eq!(upcut.geometry.kind, ToolKind::EndMill);
    assert!(close(upcut.geometry.diameter, 6.35) && close(upcut.geometry.flute_length, 25.4));
    assert_eq!(upcut.units, Some(Units::In));
    assert_eq!(upcut.number_on("Test Router"), Some(3));
    assert!(upcut.notes.starts_with("Long note: "));
    let c = upcut.cutting_for("MDF", "Test Router");
    assert_eq!(c.material, "MDF");
    assert!(close(c.feed, 2540.0) && close(c.plunge_feed, 762.0) && close(c.pass_depth, 3.175) && close(c.stepover, 0.4), "{c:?}");

    // The same name again gets "(2)"; its repeated number is left off.
    let second = tool("1/4\" Upcut (2)");
    assert_eq!(second.geometry.flutes, 3);
    assert_eq!(second.number_on("Test Router"), None);

    // A name template, mm/min and mm/s feeds; the incomplete Acrylic row is left out.
    let ball = tool("Ball Nose (6mm)");
    assert_eq!(ball.geometry.kind, ToolKind::BallNose);
    assert_eq!(ball.cutting.len(), 2);
    let hard = ball.cutting_for("Hardwood", "Test Router");
    assert!(close(hard.feed, 1200.0) && close(hard.plunge_feed, 300.0) && close(hard.stepover, 0.1), "{hard:?}");

    // Engraving: a half angle, so a V-bit of twice it, with its flat tip. Cutting data for any
    // material.
    let engr = tool("Engraving (15°, Tip 0.2 - 3mm)");
    assert_eq!(engr.geometry.kind, ToolKind::VBit);
    assert!(close(engr.geometry.angle_deg, 30.0) && close(engr.geometry.tip_diameter, 0.2));
    assert_eq!(engr.cutting[0].material, "");

    // Tapered ball nose: half angle doubled, stepover a fraction of the ball tip.
    let tbn = tool("Tapered 1/16\" tip");
    assert_eq!(tbn.geometry.kind, ToolKind::TaperedBallNose);
    assert!(close(tbn.geometry.angle_deg, 7.0) && close(tbn.geometry.tip_radius, 0.79375));
    assert!(close(tbn.cutting[0].stepover, 0.1), "{:?}", tbn.cutting[0]);
    assert_eq!(tbn.number_on("Test Router"), Some(7), "a number on a material's row");

    // V-bit: included angle as is; in/s feeds; no stepover in the file gets 0.4.
    let vbit = tool("V-Bit (90° - 1/2\")");
    assert!(close(vbit.geometry.diameter, 12.7) && close(vbit.geometry.angle_deg, 90.0));
    assert!(close(vbit.cutting[0].feed, 3048.0) && close(vbit.cutting[0].stepover, 0.4));

    // Drill: no angle in the file is 118°; m/min feeds.
    let drill = tool("Drill 3mm");
    assert!(close(drill.geometry.angle_deg, 118.0) && close(drill.cutting[0].feed, 1000.0));

    // What was left out, and said so.
    assert_eq!(v.skipped, ["Roundover 1/4\" R: a form tool"]);
    assert_eq!(v.rows_skipped, 1);
    assert_eq!(v.stepovers_filled, 1, "the V-bit; a drill's isn't counted");
    assert_eq!(v.numbers_dropped, 1);
    assert_eq!(v.notes().len(), 4);

    // The result is a database Carvepath reads: it checks, and round-trips.
    lib.check().expect("check");
    let text = lib.to_text().expect("text");
    assert_eq!(&Library::parse(&text).expect("parse"), lib);
}

#[test]
fn vectric_tools_merge_onto_my_machine() {
    let mut v = vectric::read(VTDB).expect("read");
    v.rename_machines("My router");
    let mut lib = Library::default();
    let report = ops::import(&mut lib, &v.library, None).expect("import");
    assert_eq!(report.added, 7);
    assert_eq!(lib.machines, ["My router"]);
    let upcut = lib.tools().map(|(_, t)| t).find(|t| t.name == "1/4\" Upcut").expect("tool");
    assert_eq!(upcut.number_on("My router"), Some(3));
    assert_eq!(upcut.cutting[0].machine, "My router");
}

#[test]
fn not_a_vectric_database() {
    let e = vectric::read(b"{\"version\": 1}").expect_err("JSON");
    assert!(e.contains("isn't an SQLite"), "{e}");
    // A cut-short file is an error, not a panic.
    assert!(vectric::read(&VTDB[..3000]).is_err());
}
