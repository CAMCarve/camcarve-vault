//! Unit tests for the format and the operations, without a file or a process involved.

use camcarve_vault::db::{Cutting, Library, Number, ToolKind, Units, VERSION};
use camcarve_vault::ops::{self, ToolSpec};
use camcarve_vault::starter::starter;

/// A database exactly as Carvepath writes it, field names and all: this is the compatibility
/// contract. If Carvepath changes the format, this fixture and db.rs change together.
const CARVEPATH_FILE: &str = r#"{
  "version": 1,
  "materials": ["MDF"],
  "machines": ["Shapeoko"],
  "groups": [
    {
      "name": "V-Bits",
      "tools": [
        {
          "id": "60-deg-v-bit",
          "name": "60 deg V-bit",
          "notes": "1/2 in",
          "geometry": {
            "kind": "v_bit",
            "diameter": 12.7,
            "angle_deg": 60.0,
            "tip_diameter": 0.0,
            "tip_radius": 0.0,
            "corner_radius": 0.0,
            "flutes": 2,
            "flute_length": 11.0
          },
          "cutting": [
            {
              "material": "MDF",
              "machine": "Shapeoko",
              "pass_depth": 1.0,
              "stepover": 0.2,
              "rpm": 18000.0,
              "feed": 1500.0,
              "plunge_feed": 450.0
            }
          ],
          "numbers": [{ "machine": "Shapeoko", "number": 3 }],
          "units": "in"
        }
      ]
    }
  ]
}"#;

#[test]
fn reads_a_file_carvepath_writes() {
    let lib = Library::parse(CARVEPATH_FILE).expect("a carvepath file must parse");
    assert_eq!(lib.version, VERSION);
    let (_, t) = lib.tools().next().expect("one tool");
    assert_eq!(t.id, "60-deg-v-bit");
    assert_eq!(t.geometry.kind, ToolKind::VBit);
    assert_eq!(t.units, Some(Units::In));
    assert_eq!(t.number_on("shapeoko"), Some(3)); // machines compare without case
    assert_eq!(t.cutting_for("MDF", "Shapeoko").feed, 1500.0);
}

#[test]
fn round_trip_keeps_the_document() {
    let lib = Library::parse(CARVEPATH_FILE).expect("parse");
    let text = lib.to_text().expect("serialize");
    let again = Library::parse(&text).expect("re-parse");
    assert_eq!(lib, again);
    // Pretty JSON, no trailing newline — what carvepath writes.
    assert!(!text.ends_with('\n'));
    assert!(text.contains("\n  \"version\": 1,"));
}

#[test]
fn empty_and_partial_files_are_empty_libraries() {
    assert_eq!(Library::parse("").expect("empty"), Library::default());
    assert_eq!(Library::parse("   \n ").expect("blank"), Library::default());
    // A file with only some fields: the rest take their defaults, as in carvepath.
    let lib = Library::parse(r#"{"groups":[]}"#).expect("partial");
    assert_eq!(lib.version, VERSION);
}

#[test]
fn a_newer_format_is_refused_not_mangled() {
    let err = Library::parse(r#"{"version": 2}"#).expect_err("must refuse");
    assert!(err.contains("newer"), "{err}");
}

#[test]
fn garbage_is_an_error_not_a_default() {
    assert!(Library::parse("{ not json").is_err());
}

#[test]
fn check_catches_what_carvepath_would_refuse() {
    let mut lib = starter();
    assert!(lib.check().is_ok());
    // Duplicate id.
    lib.groups[0].tools[1].id = lib.groups[0].tools[0].id.clone();
    assert!(lib.check().is_err());
    lib = starter();
    // Empty name.
    lib.groups[0].tools[0].name = "  ".into();
    assert!(lib.check().is_err());
    lib = starter();
    // Zero diameter, and NaN, which a plain <= comparison would let through.
    lib.groups[0].tools[0].geometry.diameter = 0.0;
    assert!(lib.check().is_err());
    lib.groups[0].tools[0].geometry.diameter = f64::NAN;
    assert!(lib.check().is_err());
    lib = starter();
    // A cutting row with a zero feed.
    lib.groups[0].tools[0].cutting[0].feed = 0.0;
    assert!(lib.check().is_err());
}

#[test]
fn the_starter_set_holds_the_bits_and_a_laser() {
    let lib = starter();
    assert!(lib.check().is_ok(), "the starter set must pass its own checks");
    assert_eq!(lib.tool_count(), 14);
    assert_eq!(lib.machines, ["Generic GRBL router", "xTool D1 Pro"]);
    assert_eq!(lib.materials.len(), 7);
    // Ids follow carvepath's scheme: lower-case, dashes, unique.
    let ids: Vec<String> = lib.tools().map(|(_, t)| t.id.clone()).collect();
    assert!(ids.iter().all(|id| id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')));
    let unique: std::collections::BTreeSet<_> = ids.iter().collect();
    assert_eq!(unique.len(), ids.len());
    // Numbers run 1..=13 on the router, in list order, and the laser is T90 on its own machine.
    let numbers: Vec<u32> = lib.tools().filter_map(|(_, t)| t.number_on("Generic GRBL router")).collect();
    assert_eq!(numbers, (1..=13).collect::<Vec<_>>());
    assert_eq!(lib.find("T90", "xTool D1 Pro").expect("the laser").geometry.kind, ToolKind::Laser);
    // The tapered ball nose keeps its exact tip radius.
    let tbn = lib.find("1/16 in tapered ball nose", "").expect("found");
    assert!((tbn.geometry.tip_radius - 0.79375).abs() < 1e-12);
}

#[test]
fn a_laser_tool_carvepath_wrote_reads_and_saves_unchanged() {
    let golden = Library::parse(CARVEPATH_LASER).expect("parse");
    let (_, laser) = golden.tools().next().expect("the golden's one tool");
    // The starter's laser is the same tool, on the machine that runs it.
    let lib = starter();
    let ours = lib.find("xTool D1 Pro 10 W laser", "").expect("the starter's laser");
    assert_eq!((&ours.name, &ours.geometry), (&laser.name, &laser.geometry));
    assert!(ours.number_on("xTool D1 Pro").expect("numbered") <= ops::MAX_TOOL_NUMBER);
}

/// A new tool with no number given goes on the machine its sort of tool is on, never on the other.
#[test]
fn a_new_tool_is_numbered_on_the_machine_it_belongs_to() {
    let mut lib = starter();
    let bit = ops::add(&mut lib, &ToolSpec { name: Some("Bit".into()), ..ToolSpec::default() }).expect("a bit");
    let laser = ToolSpec { name: Some("Diode".into()), kind: Some(ToolKind::Laser), diameter: Some(0.1), ..ToolSpec::default() };
    let laser = ops::add(&mut lib, &laser).expect("a laser");
    let numbers = |id: &str| lib.find(id, "").expect("found").numbers.iter().map(|n| (n.machine.clone(), n.number)).collect::<Vec<_>>();
    assert_eq!(numbers(&bit), [("Generic GRBL router".to_string(), 14)]);
    assert_eq!(numbers(&laser).iter().map(|n| n.0.as_str()).collect::<Vec<_>>(), ["xTool D1 Pro"]);
    // Its own cutting data says it plainer; two machines there leave a choice, and none is made.
    let row = |m: &str| Cutting { material: "MDF".into(), machine: m.into(), feed: 1000.0, ..Cutting::default() };
    let on = |name: &str, rows: &[&str]| ToolSpec { name: Some(name.into()), cutting: rows.iter().map(|m| row(m)).collect(), ..ToolSpec::default() };
    let shop = ops::add(&mut lib, &on("Shop bit", &["Shop"])).expect("a shop bit");
    assert_eq!(lib.find(&shop, "").expect("found").number_on("Shop"), Some(1));
    let both = ops::add(&mut lib, &on("Both", &["Shop", "Generic GRBL router"])).expect("a bit for both");
    assert!(lib.find(&both, "").expect("found").numbers.is_empty());
}

#[test]
fn find_resolves_id_name_and_number_like_carvepath() {
    let lib = starter();
    let by_name = lib.find("60 DEG V-BIT", "").expect("by name, any case");
    let by_id = lib.find(&by_name.id, "").expect("by id");
    let by_number = lib.find("T8", "Generic GRBL router").expect("by number");
    assert_eq!(by_id.id, by_name.id);
    assert_eq!(by_id.id, by_number.id);
    assert!(lib.find("no such tool", "").is_none());
    // A number with no machine given, or the wrong machine: not found.
    assert!(lib.find("9", "").is_none());
}

#[test]
fn cutting_specs_take_defaults_for_empty_fields() {
    let full = ops::parse_cutting("MDF,Shop,1.2,0.4,18000,2400,700").expect("full");
    assert_eq!(full.row.material, "MDF");
    assert_eq!(full.row.plunge_feed, 700.0);
    // A spec without the laser's fields does not give them: the tool's kind takes it from
    // there — full power, one pass on a laser's row.
    assert!(!full.power_given && !full.passes_given);
    let partial = ops::parse_cutting("MDF").expect("material only");
    assert_eq!(partial.row, Cutting { material: "MDF".into(), ..Cutting::default() });
    let machine_only = ops::parse_cutting(",Shop").expect("machine only");
    assert_eq!(machine_only.row.machine, "Shop");
    assert!(ops::parse_cutting("MDF,Shop,abc").is_err());
    assert!(ops::parse_cutting("a,b,c,d,e,f,g,h,i,j,k").is_err());
    // A laser's row carries its power, passes and air assist after the router fields — and the
    // spec gives the power and passes it holds, 0 and all: a given 0 is the user's own number,
    // for the kind's check to refuse, not a figure to change silently.
    let laser = ops::parse_cutting("MDF,Shop,,,,300,,100,2,yes").expect("laser row");
    assert_eq!(laser.row.feed, 300.0);
    assert_eq!(laser.row.power_pct, 100.0);
    assert_eq!(laser.row.passes, 2);
    assert!(laser.row.air_assist);
    assert!(laser.power_given && laser.passes_given);
    let zeroed = ops::parse_cutting("MDF,Shop,,,,300,,0,0").expect("given as 0");
    assert!(zeroed.power_given && zeroed.passes_given, "a 0 given is given");
    let empty = ops::parse_cutting("MDF,Shop,,,,300,,,").expect("fields left empty");
    assert!(!empty.power_given && !empty.passes_given, "a field left empty is not given");
    assert!(ops::parse_cutting("MDF,Shop,,,,300,,100,2,soon").is_err());
    assert!(ops::parse_cutting("MDF,Shop,,,,300,,100,x,yes").is_err());
}

#[test]
fn a_laser_row_is_judged_as_the_engine_judges_it() {
    // Carvepath's laser branch: a row needs its speed above 0 and a power above 0 and at most
    // 100% — nothing spins or plunges, so rpm, plunge and pass depth mean nothing for a laser
    // and a row with them at 0 is accepted, where the same row on a router is refused.
    let zeroed = Cutting { rpm: 0.0, plunge_feed: 0.0, pass_depth: 0.0, feed: 300.0, power_pct: 80.0, ..Cutting::default() };
    assert!(zeroed.validate(ToolKind::Laser).is_ok(), "the engine accepts a laser row with rpm 0");
    assert!(zeroed.validate(ToolKind::EndMill).is_err(), "a router row still needs its speed and pass depth");
    let no_power = Cutting { feed: 300.0, ..Cutting::default() };
    assert!(no_power.validate(ToolKind::Laser).is_err(), "a laser needs a power above 0");
    let over = Cutting { feed: 300.0, power_pct: 101.0, ..Cutting::default() };
    assert!(over.validate(ToolKind::Laser).is_err(), "and at most 100%");
    let no_speed = Cutting { feed: 0.0, power_pct: 80.0, ..Cutting::default() };
    assert!(no_speed.validate(ToolKind::Laser).is_err(), "a laser needs a speed above 0");
    assert!(Cutting { stepover: -2.0, ..Cutting::default() }.validate(ToolKind::EndMill).is_err());
}

#[test]
fn a_typed_zero_on_a_new_laser_row_is_refused_not_changed() {
    // An entered value is never changed without approval: a new laser row whose power is 0 is
    // refused — the engine's laser branch needs a power above 0 — and passes of 0 likewise, for
    // the tool commands take 1 to 100. The figures for fields left empty are given at the door,
    // where the typing says so (the CLI's `laser_figures`, the server's `laser_defaults`), not
    // here: what reaches `add` as a 0 was typed.
    let mut lib = starter();
    let spec = |cutting: &str| ToolSpec {
        name: Some("diode".into()),
        kind: Some(ToolKind::Laser),
        diameter: Some(0.1),
        cutting: vec![ops::parse_cutting(cutting).expect("row").row],
        ..Default::default()
    };
    let err = ops::add(&mut lib, &spec("MDF,,,,,300,,0,2")).expect_err("a typed 0 power is refused");
    assert!(err.contains("power above 0"), "{err}");
    let err = ops::add(&mut lib, &spec("MDF,,,,,300,,80,0")).expect_err("a typed 0 passes is refused");
    assert!(err.contains("passes run from 1 to 100"), "{err}");
    let err = ops::add(&mut lib, &spec("MDF,,,,,300,,100,4000000000")).expect_err("passes beyond 100 are refused");
    assert!(err.contains("passes run from 1 to 100"), "{err}");
    // The figures typed are kept as typed.
    let id = ops::add(&mut lib, &spec("MDF,,,,,300,,80,5")).expect("add");
    let t = lib.find(&id, "").expect("tool");
    assert_eq!(t.cutting[0].power_pct, 80.0);
    assert_eq!(t.cutting[0].passes, 5);

    // A row the file already carries with passes above the range is left untouched by an
    // unrelated edit, and `warnings` reports it for the user to put right.
    lib.find_mut(&id).expect("tool").cutting[0].passes = 5000;
    ops::edit(&mut lib, &id, "", &ToolSpec { notes: Some("n".into()), ..Default::default() }).expect("a notes-only edit");
    assert_eq!(lib.find(&id, "").expect("tool").cutting[0].passes, 5000, "the old row stays");
    assert!(lib.warnings().iter().any(|w| w.contains("passes run from 1 to 100")), "{:?}", lib.warnings());
}

#[test]
fn a_cutter_is_not_judged_for_the_passes_it_holds_from_its_laser_days() {
    // A cutter that holds more than 100 passes from its time as a laser — the page keeps a
    // laser's fields when a laser becomes a cutter — can still have its cutting data edited:
    // changing the feed is not refused for passes the page does not show for a cutter.
    let mut lib = starter();
    let row = Cutting { material: "MDF".into(), machine: "My router".into(), feed: 1000.0, passes: 150, ..Cutting::default() };
    let id = ops::add(
        &mut lib,
        &ToolSpec {
            name: Some("old laser".into()),
            kind: Some(ToolKind::EndMill),
            diameter: Some(6.0),
            cutting: vec![row.clone()],
            ..Default::default()
        },
    )
    .expect("a cutter's row with the passes it holds");
    let edited = Cutting { feed: 1200.0, ..row };
    ops::edit(&mut lib, &id, "", &ToolSpec { cutting: vec![edited], replace_cutting: true, ..Default::default() }).expect("the feed edit");
    let t = lib.find(&id, "").expect("tool");
    assert_eq!(t.cutting[0].feed, 1200.0);
    assert_eq!(t.cutting[0].passes, 150, "the passes ride through, unjudged");
}

#[test]
fn an_end_mills_rows_on_a_laser_are_refused_and_never_get_the_hosts_power() {
    // The page switches an end mill with cutting data to a laser: its rows have power 0. Saved
    // as they are, they are refused — the engine's laser branch needs a power above 0 — which
    // is right; and a row whose speed was also edited counts as new, and is refused too, rather
    // than getting the full power a field left empty takes.
    let rows = || vec![Cutting { material: "MDF".into(), machine: "M".into(), feed: 1000.0, ..Cutting::default() }];
    let mut lib = starter();
    let id = ops::add(
        &mut lib,
        &ToolSpec { name: Some("hybrid".into()), kind: Some(ToolKind::EndMill), diameter: Some(6.0), cutting: rows(), ..Default::default() },
    )
    .expect("an end mill's row");

    // Saved as they are: the rows ride through the judgement untouched, and the file's own
    // check refuses them — a laser's row needs a power above 0.
    let err = ops::edit(&mut lib, &id, "", &ToolSpec { kind: Some(ToolKind::Laser), cutting: rows(), replace_cutting: true, ..Default::default() })
        .expect_err("saved as they are, they are refused");
    assert!(err.contains("power above 0"), "{err}");

    // A row whose speed was also edited counts as new — and is refused for its power, not given
    // the host's 100%, and the file keeps its rows.
    let mut lib = starter();
    let id = ops::add(
        &mut lib,
        &ToolSpec { name: Some("hybrid".into()), kind: Some(ToolKind::EndMill), diameter: Some(6.0), cutting: rows(), ..Default::default() },
    )
    .expect("an end mill's row");
    let edited = vec![Cutting { material: "MDF".into(), machine: "M".into(), feed: 1200.0, ..Cutting::default() }];
    let err = ops::edit(&mut lib, &id, "", &ToolSpec { kind: Some(ToolKind::Laser), cutting: edited, replace_cutting: true, ..Default::default() })
        .expect_err("the edited row is new, and still refused for its power");
    assert!(err.contains("power above 0"), "{err}");
    assert_eq!(lib.find(&id, "").expect("tool").cutting[0].power_pct, 0.0, "nothing was changed to 100");
}

#[test]
fn a_laser_becoming_a_cutter_keeps_its_rows_untouched() {
    // The page switches a laser to a cutter and saves the rows back as they are — power,
    // passes and air assist and all — so switching the kind back restores them. The rows
    // ride through the save unchanged, exactly as any row sent back as the file has it.
    let mut lib = Library::parse(CARVEPATH_LASER).expect("parse");
    let id = lib.groups[0].tools[0].id.clone();
    let rows = lib.find(&id, "").expect("tool").cutting.clone();
    ops::edit(&mut lib, &id, "", &ToolSpec { kind: Some(ToolKind::EndMill), cutting: rows.clone(), replace_cutting: true, ..Default::default() })
        .expect("the switch");
    let t = lib.find(&id, "").expect("tool");
    assert_eq!(t.geometry.kind, ToolKind::EndMill);
    assert_eq!(t.cutting, rows, "the laser fields rode through, so switching back restores them");
}

#[test]
fn number_specs_are_a_machine_and_a_number() {
    // The spec's own form; the range belongs to add and edit, which know the tool's numbers.
    assert_eq!(ops::parse_number("Shop,7").expect("ok"), Number::new("Shop", 7));
    assert!(ops::parse_number(",7").is_err());
    assert!(ops::parse_number("Shop").is_err());
}

#[test]
fn a_number_outside_the_range_is_refused_only_when_the_tool_does_not_already_have_it() {
    // The host's engine takes 1..=9999 — the starter laser's T90 sits inside it now, where the
    // old 40 cap put it outside. A number a tool would newly take stays within the range; a
    // number outside the range the tool already had is let through, as a file from elsewhere
    // can hold one.
    let mut lib = Library::parse(CARVEPATH_LASER).expect("parse");
    let id = lib.groups[0].tools[0].id.clone();
    ops::edit(&mut lib, &id, "", &ToolSpec { notes: Some("edited".into()), ..Default::default() }).expect("an edit that names no numbers");
    ops::edit(
        &mut lib,
        &id,
        "",
        &ToolSpec { numbers: vec![ops::parse_number("My router,9999").expect("n")], replace_numbers: true, ..Default::default() },
    )
    .expect("a number the host takes");
    let err = ops::edit(
        &mut lib,
        &id,
        "",
        &ToolSpec { numbers: vec![ops::parse_number("My router,10000").expect("n")], replace_numbers: true, ..Default::default() },
    )
    .unwrap_err();
    assert!(err.contains("1 to 9999"), "{err}");
    // A tool newly taking a number outside the range is refused, laser or not.
    let err = ops::add(
        &mut lib,
        &ToolSpec {
            name: Some("Diode laser".into()),
            kind: Some(ToolKind::Laser),
            numbers: vec![ops::parse_number("My router,0").expect("n")],
            ..Default::default()
        },
    )
    .unwrap_err();
    assert!(err.contains("1 to 9999"), "{err}");
    // A number outside the range a tool already had is let through: editing a file that holds
    // one must not force the tool to re-earn its number.
    let held = CARVEPATH_LASER.replace("\"number\": 90", "\"number\": 10000");
    let mut lib = Library::parse(&held).expect("parse the held-outside-range file");
    let id = lib.groups[0].tools[0].id.clone();
    ops::edit(
        &mut lib,
        &id,
        "",
        &ToolSpec { numbers: vec![ops::parse_number("My router,10000").expect("n")], replace_numbers: true, ..Default::default() },
    )
    .expect("a number it already had");
}

#[test]
fn add_edit_delete_copy_work_on_a_live_library() {
    let mut lib = Library::default();
    lib.machines.push("Shop".into());
    let s = ToolSpec {
        name: Some("6 mm upcut".into()),
        diameter: Some(6.0),
        flutes: Some(2),
        cutting: vec![ops::parse_cutting("MDF,Shop,1.2,0.4,18000,2400,700").expect("cutting").row],
        ..Default::default()
    };
    let id = ops::add(&mut lib, &s).expect("add");
    assert!(camcarve_vault::ids::is_guid(&id), "{id}");
    // The one known machine gets the next free number automatically.
    assert_eq!(lib.find(&id, "").and_then(|t| t.number_on("Shop")), Some(1));
    assert_eq!(lib.materials, vec!["MDF".to_string()]);

    // A second tool with the same name is refused.
    let clash = ToolSpec { name: Some("6 mm upcut".into()), ..Default::default() };
    assert!(ops::add(&mut lib, &clash).is_err());

    // Edit by name: rename keeps the id; geometry and units change.
    ops::edit(&mut lib, "6 mm upcut", "", &ToolSpec { name: Some("6 mm upcut 2FL".into()), units: Some(Units::Mm), ..Default::default() })
        .expect("edit");
    let t = lib.find(&id, "").expect("still there");
    assert_eq!(t.name, "6 mm upcut 2FL");
    assert_eq!(t.units, Some(Units::Mm));

    // Cutting rows given replace all of them.
    ops::edit(&mut lib, &id, "", &ToolSpec { cutting: vec![Cutting::default()], ..Default::default() }).expect("replace cutting");
    assert_eq!(lib.find(&id, "").expect("found").cutting, vec![Cutting::default()]);

    // Copy gets a fresh id and a new name.
    let copy = ops::copy(&mut lib, &id, "", Some("6 mm upcut spare"), Some("Spares")).expect("copy");
    assert!(camcarve_vault::ids::is_guid(&copy) && copy != id, "{copy}");
    assert_eq!(lib.tool_count(), 2);

    ops::delete(&mut lib, "6 mm upcut spare", "").expect("delete");
    assert_eq!(lib.tool_count(), 1);
    assert!(lib.check().is_ok());
}

#[test]
fn edit_can_move_a_tool_between_groups_and_replace_numbers() {
    let mut lib = Library::default();
    lib.machines.push("Shop".into());
    let id = ops::add(&mut lib, &ToolSpec { name: Some("Bit".into()), ..Default::default() }).expect("add");
    assert_eq!(lib.find(&id, "").and_then(|t| t.number_on("Shop")), Some(1));

    // Move to a new group: the tool leaves the old one, the id stays.
    ops::edit(&mut lib, &id, "", &ToolSpec { group: Some("Spares".into()), ..Default::default() }).expect("move");
    let moved = lib.tools().find(|(_, t)| t.id == id).expect("still there");
    assert_eq!(moved.0.name, "Spares");
    assert_eq!(lib.groups.len(), 2);
    assert_eq!(lib.groups[0].tools.len(), 0, "the old group keeps its name but loses the tool");

    // Moving to the group it is already in is a no-op, not a duplicate.
    ops::edit(&mut lib, &id, "", &ToolSpec { group: Some("Spares".into()), ..Default::default() }).expect("stay");
    assert_eq!(lib.tool_count(), 1);

    // replace_numbers swaps the whole set; without it, rows merge per machine.
    ops::edit(&mut lib, &id, "", &ToolSpec { numbers: vec![ops::parse_number("Shop,5").expect("n")], replace_numbers: true, ..Default::default() })
        .expect("replace");
    assert_eq!(lib.find(&id, "").and_then(|t| t.number_on("Shop")), Some(5));
    ops::edit(&mut lib, &id, "", &ToolSpec { numbers: vec![ops::parse_number("Shop,6").expect("n")], ..Default::default() }).expect("merge");
    assert_eq!(lib.find(&id, "").and_then(|t| t.number_on("Shop")), Some(6));
    assert!(lib.check().is_ok());
}

#[test]
fn add_refuses_geometry_carvepath_would_refuse() {
    let mut lib = Library::default();
    assert!(ops::add(&mut lib, &ToolSpec { name: Some("x".into()), diameter: Some(0.0), ..Default::default() }).is_err());
    assert!(ops::add(&mut lib, &ToolSpec { name: Some("x".into()), flutes: Some(0), ..Default::default() }).is_err());
    assert!(ops::add(&mut lib, &ToolSpec::default()).is_err(), "no name");
    assert_eq!(lib.tool_count(), 0, "a refused add changes nothing that gets saved");
}

#[test]
fn import_gives_colliding_tools_new_ids() {
    let mut target = starter();
    let source = starter();
    let report = ops::import(&mut target, &source, None).expect("import");
    assert_eq!(report.added, 14);
    assert_eq!(report.renamed, 14, "every starter id is already taken");
    assert_eq!(target.tool_count(), 28);
    assert!(target.check().is_ok());
    // Materials and machines merge without duplicates.
    assert_eq!(target.machines, ["Generic GRBL router", "xTool D1 Pro"]);
}

#[test]
fn export_filters_by_group_and_key() {
    let lib = starter();
    let all = ops::export(&lib, "", &[], &[]).expect("whole");
    assert_eq!(all.tool_count(), 14);
    let by_group = ops::export(&lib, "", &["V-Bits".to_string()], &[]).expect("group");
    assert_eq!(by_group.tool_count(), 2);
    let by_key = ops::export(&lib, "Generic GRBL router", &[], &["T1".to_string()]).expect("key");
    assert_eq!(by_key.tool_count(), 1);
    assert!(by_key.groups[0].tools[0].name.contains("end mill"));
    assert!(ops::export(&lib, "", &["Nope".to_string()], &[]).is_err());
    assert!(ops::export(&lib, "", &[], &["nope".to_string()]).is_err());
}

/// An export is another database: it never carries the hidden id SolidCraft gave the original (#18).
#[test]
fn an_export_carries_no_hidden_id() {
    let mut lib = starter();
    lib.extra.insert(camcarve_vault::db::LIBRARY_ID.to_string(), serde_json::json!("AAAA"));
    assert_eq!(lib.hidden_id(), Some("AAAA"));
    for out in [ops::export(&lib, "", &[], &[]), ops::export(&lib, "", &["V-Bits".to_string()], &[])] {
        let out = out.expect("exported");
        assert_eq!(out.hidden_id(), None);
        assert!(!out.to_text().expect("text").contains("AAAA"));
    }
}

#[test]
fn group_manager_add_and_remove() {
    let mut lib = Library::parse(CARVEPATH_FILE).expect("parse");

    // Adding a group creates it empty, and it survives a write/read round trip.
    ops::add_group(&mut lib, "Spares").expect("add");
    let text = lib.to_text().expect("to_text");
    let mut lib = Library::parse(&text).expect("reparse");
    assert!(lib.groups.iter().any(|g| g.name == "Spares" && g.tools.is_empty()));

    // A duplicate in any case, and a blank name, are refused.
    assert!(ops::add_group(&mut lib, "spares").is_err(), "a case-insensitive duplicate");
    assert!(ops::add_group(&mut lib, "   ").is_err(), "a blank name");

    // Removing an empty group is clean.
    ops::remove_group(&mut lib, "Spares").expect("remove");
    assert!(!lib.groups.iter().any(|g| g.name == "Spares"));

    // Removing a group that holds tools moves them to "Ungrouped" — no cutter is lost.
    let before = lib.tool_count();
    ops::remove_group(&mut lib, "V-Bits").expect("remove");
    assert_eq!(lib.tool_count(), before, "no tool was lost");
    assert!(!lib.groups.iter().any(|g| g.name == "V-Bits"));
    let ungrouped = lib.groups.iter().find(|g| g.name == "Ungrouped").expect("Ungrouped appeared");
    assert_eq!(ungrouped.tools.len(), 1);

    // "Ungrouped" is the landing spot, so it can only go away while empty; unknown names error.
    assert!(ops::remove_group(&mut lib, "Ungrouped").is_err());
    assert!(ops::remove_group(&mut lib, "Nope").is_err());
}

#[test]
fn material_manager_add_and_remove() {
    let mut lib = Library::parse(CARVEPATH_FILE).expect("parse");
    let tools = lib.tool_count();
    let rows = ops::material_uses(&lib, "MDF");
    assert!(rows > 0, "the fixture has MDF cutting data");

    // Adding a material lists it with no cutting data, and it survives a round trip.
    ops::add_material(&mut lib, " Acrylic ").expect("add");
    let mut lib = Library::parse(&lib.to_text().expect("to_text")).expect("reparse");
    assert_eq!(lib.materials, ["MDF", "Acrylic"]);
    assert_eq!(ops::material_uses(&lib, "Acrylic"), 0);

    // A duplicate in any case, and a blank name, are refused.
    assert!(ops::add_material(&mut lib, "mdf").is_err(), "a case-insensitive duplicate");
    assert!(ops::add_material(&mut lib, "  ").is_err(), "a blank name");

    // Removing an unused material is clean; removing a used one takes its cutting data with it,
    // in any case, but never a tool.
    assert_eq!(ops::remove_material(&mut lib, "Acrylic").expect("remove"), 0);
    assert_eq!(ops::remove_material(&mut lib, "mdf").expect("remove"), rows);
    assert!(lib.materials.is_empty());
    assert_eq!(ops::material_uses(&lib, "MDF"), 0);
    assert_eq!(lib.tool_count(), tools, "no tool was lost");
    assert!(ops::remove_material(&mut lib, "Nope").is_err());
}
// ------------------------------------------------------- review fixes, Dec 2026 ----

/// Carvepath's own starter, as its engine writes it: a file of its making reads and saves unchanged.
const CARVEPATH_STARTER: &str = include_str!("data/carvepath-starter.json");

#[test]
fn a_file_carvepath_wrote_saves_unchanged() {
    let back = Library::parse(CARVEPATH_STARTER).expect("parse");
    assert_eq!(back.to_text().expect("text"), CARVEPATH_STARTER);
}

/// The starters are SolidCraft's own files, and the Vault writes them back byte for byte.
#[test]
fn the_starters_are_solidcrafts_files() {
    use camcarve_vault::starter::{MATERIALS, TOOLS};
    assert_eq!(starter().to_text().expect("text"), TOOLS);
    assert_eq!(camcarve_vault::materials::starter_materials().to_text().expect("text"), MATERIALS);
}

/// Every machine and material a starter tool names is a starter, linked by its id, so a new
/// user's tools belong to what they have: linking them again changes nothing.
#[test]
fn the_starter_tools_belong_to_the_starter_machines_and_materials() {
    let materials = camcarve_vault::materials::starter_materials();
    let known = camcarve_vault::links::Known::new(Some(&materials), Some(camcarve_vault::starter::MACHINES));
    let mut lib = starter();
    for (_, t) in lib.tools() {
        assert!(!t.cutting.is_empty() && !t.numbers.is_empty(), "{}", t.name);
        for c in &t.cutting {
            assert!(known.materials.iter().any(|m| Some(&m.id) == c.material_id.as_ref()), "{}: {}", t.name, c.material);
            assert!(known.machines.iter().any(|m| Some(&m.id) == c.machine_id.as_ref()), "{}: {}", t.name, c.machine);
        }
        assert!(t.numbers.iter().all(|n| known.machines.iter().any(|m| Some(&m.id) == n.machine_id.as_ref())), "{}", t.name);
    }
    assert_eq!(camcarve_vault::links::link(&mut lib, &known), camcarve_vault::links::Linked::default());
    assert!(camcarve_vault::coherence::report(&[("Starter tools.json", &lib)], &materials).orphans.is_empty());
}

#[test]
fn unknown_fields_survive_a_save() {
    // A newer Carvepath might add fields at any level without bumping the format version.
    let text = CARVEPATH_FILE
        .replacen("\"version\": 1,", "\"version\": 1, \"library_note\": \"keep me\",", 1)
        .replacen("\"name\": \"V-Bits\",", "\"name\": \"V-Bits\", \"colour\": \"#f80\",", 1)
        .replacen("\"notes\": \"1/2 in\",", "\"notes\": \"1/2 in\", \"maker\": {\"name\": \"Acme\", \"sku\": 42},", 1)
        .replacen("\"flutes\": 2,", "\"flutes\": 2, \"shank\": 6.35,", 1)
        .replacen("\"plunge_feed\": 450.0", "\"plunge_feed\": 450.0, \"coolant\": true", 1)
        .replacen("\"number\": 3 }", "\"number\": 3, \"pocket\": 7 }", 1);
    let mut lib = Library::parse(&text).expect("parse");
    ops::edit(&mut lib, "60-deg-v-bit", "", &ToolSpec { notes: Some("edited".into()), ..ToolSpec::default() }).expect("edit");
    let out: serde_json::Value = serde_json::from_str(&lib.to_text().expect("text")).expect("json");
    assert_eq!(out["library_note"], "keep me");
    let g = &out["groups"][0];
    assert_eq!(g["colour"], "#f80");
    let t = &g["tools"][0];
    assert_eq!(t["notes"], "edited");
    assert_eq!(t["maker"]["sku"], 42);
    assert_eq!(t["geometry"]["shank"], 6.35);
    assert_eq!(t["cutting"][0]["coolant"], true);
    assert_eq!(t["numbers"][0]["pocket"], 7);
}

fn spec(name: &str) -> ToolSpec {
    ToolSpec { name: Some(name.into()), ..ToolSpec::default() }
}

#[test]
fn impossible_geometry_and_cutting_are_refused() {
    let mut lib = starter();
    let bad = [
        ToolSpec { kind: Some(ToolKind::VBit), angle_deg: Some(0.0), ..spec("a") },
        ToolSpec { kind: Some(ToolKind::VBit), angle_deg: Some(180.0), ..spec("b") },
        ToolSpec { kind: Some(ToolKind::VBit), diameter: Some(6.0), tip_diameter: Some(6.0), ..spec("c") },
        ToolSpec { kind: Some(ToolKind::TaperedBallNose), diameter: Some(6.0), tip_radius: Some(3.0), ..spec("d") },
        ToolSpec { kind: Some(ToolKind::BullNose), diameter: Some(6.0), corner_radius: Some(3.5), ..spec("e") },
        ToolSpec { kind: Some(ToolKind::Drill), angle_deg: Some(200.0), ..spec("f") },
        ToolSpec { flutes: Some(0), ..spec("g") },
        ToolSpec { cutting: vec![Cutting { stepover: -2.0, ..Cutting::default() }], ..spec("h") },
        ToolSpec { cutting: vec![Cutting { stepover: 1.5, ..Cutting::default() }], ..spec("i") },
        ToolSpec { cutting: vec![Cutting { stepover: 0.0, ..Cutting::default() }], ..spec("j") },
    ];
    let before = lib.clone();
    for s in &bad {
        assert!(ops::add(&mut lib, s).is_err(), "{s:?} should be refused");
        lib = before.clone();
    }
    // The edges that are fine: a bull nose at a full half-diameter corner, a flat 180° drill.
    ops::add(&mut lib, &ToolSpec { kind: Some(ToolKind::BullNose), diameter: Some(6.0), corner_radius: Some(3.0), ..spec("ok1") }).expect("ok1");
    ops::add(&mut lib, &ToolSpec { kind: Some(ToolKind::Drill), angle_deg: Some(180.0), ..spec("ok2") }).expect("ok2");
    // The CLI's spec is checked where the tool's kind is known: a router row with a bad
    // stepover is refused by add, and a laser row is judged by the laser branch instead.
    assert!(ops::parse_cutting("MDF,R,1,-2").is_ok());
    assert!(ops::add(&mut lib, &ToolSpec { cutting: vec![ops::parse_cutting("MDF,R,1,-2").expect("parses").row], ..spec("k") }).is_err());
    let laser_row = ops::parse_cutting("MDF,R,,,,300,,100,2,yes").expect("laser row").row;
    ops::add(&mut lib, &ToolSpec { kind: Some(ToolKind::Laser), diameter: Some(0.1), cutting: vec![laser_row], ..spec("l") }).expect("laser row");
}

#[test]
fn an_old_problem_does_not_block_an_unrelated_edit() {
    // Carvepath accepts a 0° V-bit and twin names; the Vault mustn't make them uneditable.
    let mut lib = starter();
    let id = lib.find("60 deg V-bit", "").expect("v").id.clone();
    lib.find_mut(&id).expect("v").geometry.angle_deg = 0.0;
    let twin = lib.find("1/4 in end mill", "").expect("t").clone();
    lib.groups[0].tools.push(camcarve_vault::db::LibTool { id: "twin".into(), numbers: vec![], ..twin });
    ops::edit(&mut lib, &id, "", &ToolSpec { notes: Some("n".into()), ..ToolSpec::default() }).expect("notes edit");
    // The UI sends every field, the unchanged name included.
    ops::edit(&mut lib, "twin", "", &ToolSpec { name: Some("1/4 in end mill".into()), notes: Some("n".into()), ..ToolSpec::default() })
        .expect("saving a twin unchanged");
    // But changing the bad geometry must fix it, and renaming onto a taken name is refused.
    assert!(ops::edit(&mut lib, &id, "", &ToolSpec { diameter: Some(10.0), ..ToolSpec::default() }).is_err());
    assert!(ops::edit(&mut lib, "twin", "", &spec("6 mm end mill")).is_err());
    let w = lib.warnings();
    assert!(w.iter().any(|w| w.contains("included angle")), "{w:?}");
    assert!(w.iter().any(|w| w.contains("share a name")), "{w:?}");
}

#[test]
fn tool_numbers_stay_one_tool_per_number() {
    let mut lib = starter();
    // T3 on Generic GRBL router is the 6 mm end mill.
    let taken = ToolSpec { numbers: vec![Number::new("Generic GRBL router", 3)], ..spec("new") };
    let err = ops::add(&mut lib, &taken).expect_err("taken");
    assert!(err.contains("T3 on Generic GRBL router"), "{err}");
    let two = ToolSpec { numbers: vec![Number::new("Generic GRBL router", 20), Number::new("generic grbl router", 21)], ..spec("new") };
    assert!(ops::add(&mut lib, &two).is_err(), "one number per machine");
    let mut ok = ToolSpec { numbers: vec![Number::new("Generic GRBL router", 20)], ..spec("new") };
    ops::add(&mut lib, &ok).expect("free number");
    ok.numbers = vec![Number::new("Generic GRBL router", 1)];
    ok.name = None;
    assert!(ops::edit(&mut lib, "new", "", &ok).is_err(), "edit can't take a taken number either");
    // Another machine's T3 is fine.
    ops::edit(&mut lib, "new", "", &ToolSpec { numbers: vec![Number::new("Shapeoko", 3)], ..ToolSpec::default() }).expect("other machine");
    assert!(lib.warnings().is_empty(), "{:?}", lib.warnings());
}

#[test]
fn copy_names_numbers_and_groups_itself() {
    let mut lib = starter();
    let id = ops::copy(&mut lib, "T3", "Generic GRBL router", None, None).expect("copy");
    let c = lib.find(&id, "").expect("copy").clone();
    assert_eq!(c.name, "6 mm end mill copy");
    assert_eq!(
        c.numbers,
        vec![Number {
            machine_id: lib.find("T3", "Generic GRBL router").expect("T3").numbers[0].machine_id.clone(),
            ..Number::new("Generic GRBL router", 14)
        }],
        "the next free number, not T3 again"
    );
    let group = lib.tools().find(|(_, t)| t.id == id).map(|(g, _)| g.name.clone());
    assert_eq!(group.as_deref(), Some("End Mills"), "stays in the original's group");
    let id2 = ops::copy(&mut lib, "T3", "Generic GRBL router", None, Some("spares")).expect("copy 2");
    assert_eq!(lib.find(&id2, "").expect("c2").name, "6 mm end mill copy 2");
    assert!(lib.warnings().is_empty(), "{:?}", lib.warnings());
}

#[test]
fn import_keeps_names_and_numbers_unique() {
    let mut lib = starter();
    let report = ops::import(&mut lib, &starter(), None).expect("import");
    assert_eq!(report.added, 14);
    assert_eq!(report.renamed, 14);
    assert_eq!(report.renamed_names, 14);
    assert_eq!(report.numbers_dropped, 14);
    assert!(lib.find("1/4 in end mill (imported)", "").is_some());
    ops::import(&mut lib, &starter(), None).expect("again");
    assert!(lib.find("1/4 in end mill (imported 2)", "").is_some());
    assert!(lib.warnings().is_empty(), "{:?}", lib.warnings());
}

#[test]
fn groups_match_in_any_case() {
    let mut lib = starter();
    ops::add(&mut lib, &ToolSpec { group: Some("end mills".into()), ..spec("x") }).expect("add");
    assert_eq!(lib.groups.iter().filter(|g| g.name.eq_ignore_ascii_case("end mills")).count(), 1);
    let out = ops::export(&lib, "", &["END MILLS".into()], &[]).expect("export");
    assert_eq!(out.tool_count(), 4);
}

#[test]
fn the_editor_can_clear_every_cutting_row() {
    let mut lib = starter();
    let s = ToolSpec { cutting: vec![], replace_cutting: true, ..ToolSpec::default() };
    ops::edit(&mut lib, "T1", "Generic GRBL router", &s).expect("edit");
    assert!(lib.find("T1", "Generic GRBL router").expect("t").cutting.is_empty());
    // Without the flag, no rows means "leave them" (the CLI).
    let mut lib = starter();
    ops::edit(&mut lib, "T1", "Generic GRBL router", &ToolSpec::default()).expect("edit");
    assert_eq!(lib.find("T1", "Generic GRBL router").expect("t").cutting.len(), 7);
}

// ------------------------------------------------------------- laser tools, issue #1 ----

/// The engine's starter laser, exactly as Carvepath 0.3.0 and later write it: the Lasers group,
/// T90, its rows carrying power, passes and air assist. It changes with the starter golden when
/// the engine's starter set changes.
const CARVEPATH_LASER: &str = include_str!("data/carvepath-laser.json");

#[test]
fn a_laser_tool_opens_and_round_trips() {
    let lib = Library::parse(CARVEPATH_LASER).expect("a current carvepath file must parse");
    lib.check().expect("the engine's own starter laser must pass the checks");
    let (_, t) = lib.tools().next().expect("one tool");
    assert_eq!(t.id, "xtool-d1-pro-10-w-laser");
    assert_eq!(t.geometry.kind, ToolKind::Laser);
    assert_eq!(t.units, Some(Units::Mm));
    assert_eq!(t.cutting.len(), 3);
    assert_eq!(t.cutting[0].feed, 300.0);
    assert_eq!(t.cutting[0].power_pct, 100.0);
    assert_eq!(t.cutting[0].passes, 2);
    assert!(t.cutting[0].air_assist);
    assert_eq!(t.number_on("My router"), Some(90));
    // What it writes back keeps the laser fields, and re-parsing gives the same database.
    let text = lib.to_text().expect("text");
    assert!(text.contains("\"kind\": \"laser\""), "{text}");
    assert!(text.contains("\"power_pct\": 100.0"), "{text}");
    assert!(text.contains("\"passes\": 2"), "{text}");
    assert!(text.contains("\"air_assist\": true"), "{text}");
    assert_eq!(Library::parse(&text).expect("re-parse"), lib);
    // A router tool's rows gain no laser keys at their defaults.
    let plain = Library::parse(CARVEPATH_FILE).expect("parse");
    assert!(!plain.to_text().expect("text").contains("power_pct"));
}

#[test]
fn the_laser_kind_is_a_word_of_the_format() {
    assert_eq!(ToolKind::parse("laser").expect("laser"), ToolKind::Laser);
    assert_eq!(ToolKind::Laser.word(), "laser");
    assert!(ToolKind::WORDS.contains(&"laser"));
    assert_eq!(ToolKind::ALL.len(), 8);
}

#[test]
fn check_treats_laser_rows_as_carvepath_does() {
    // A laser row needs its speed and power; rpm, plunge and pass depth mean nothing to it.
    let mut lib = Library::parse(CARVEPATH_LASER).expect("parse");
    let row = &mut lib.groups[0].tools[0].cutting[0];
    row.rpm = 0.0;
    row.plunge_feed = 0.0;
    row.pass_depth = 0.0;
    lib.check().expect("carvepath accepts a laser row without the router fields");
    // The same zeros on a router tool are still refused.
    let mut router = Library::parse(CARVEPATH_FILE).expect("parse");
    router.groups[0].tools[0].cutting[0].rpm = 0.0;
    assert!(router.check().is_err());
    // The laser's own rules: speed above 0, power above 0 and at most 100%.
    for (feed, power, ok) in [(300.0, 100.0, true), (0.0, 100.0, false), (300.0, 0.0, false), (300.0, 100.5, false)] {
        let mut lib = Library::parse(CARVEPATH_LASER).expect("parse");
        let row = &mut lib.groups[0].tools[0].cutting[0];
        row.feed = feed;
        row.power_pct = power;
        match lib.check() {
            Ok(()) => assert!(ok, "feed {feed}, power {power} should be refused"),
            Err(e) => {
                assert!(!ok, "feed {feed}, power {power} should pass: {e}");
                assert!(e.contains("a laser needs a speed above 0"), "{e}");
            }
        }
    }
    // A laser needs no flutes: carvepath's laser branch skips the flute rule.
    let mut lib = Library::parse(CARVEPATH_LASER).expect("parse");
    lib.groups[0].tools[0].geometry.flutes = 0;
    lib.check().expect("carvepath's laser branch skips the flute rule");
}

#[test]
fn laser_fields_are_omitted_at_their_defaults() {
    let mut lib = Library::parse(CARVEPATH_LASER).expect("parse");
    for row in &mut lib.groups[0].tools[0].cutting {
        row.power_pct = 0.0;
        row.passes = 0;
        row.air_assist = false;
    }
    let text = lib.to_text().expect("text");
    assert!(!text.contains("power_pct") && !text.contains("passes") && !text.contains("air_assist"), "{text}");
}

#[test]
fn warnings_leave_a_laser_rows_router_fields_alone() {
    let mut lib = Library::parse(CARVEPATH_LASER).expect("parse");
    lib.groups[0].tools[0].cutting[0].rpm = 0.0;
    let warns = lib.warnings();
    assert!(warns.is_empty(), "a laser row's rpm means nothing: {warns:?}");
    // The router strictness stays where it belongs.
    let mut router = Library::parse(CARVEPATH_FILE).expect("parse");
    router.groups[0].tools[0].cutting[0].rpm = 0.0;
    assert!(router.warnings().iter().any(|w| w.contains("above 0")), "{:?}", router.warnings());
}

/// No id comes from a name: a tool made again under a deleted one's name is another tool, and so
/// is the same name in another database.
#[test]
fn a_tools_id_says_nothing_of_its_name() {
    let mut lib = Library::default();
    let bit = ToolSpec { name: Some("Bit".into()), ..Default::default() };
    let first = ops::add(&mut lib, &bit).expect("add");
    let copy = ops::copy(&mut lib, &first, "", None, None).expect("copy");
    ops::delete(&mut lib, &first, "").expect("delete");
    let again = ops::add(&mut lib, &bit).expect("add again");
    let mut other = Library::default();
    let elsewhere = ops::add(&mut other, &bit).expect("add");
    let ids = std::collections::BTreeSet::from([&first, &copy, &again, &elsewhere]);
    assert_eq!(ids.len(), 4);
    assert!(ids.iter().all(|id| camcarve_vault::ids::is_guid(id)), "{ids:?}");
    // One brought in from another file under an id that is taken gets a new one of its own.
    let mut clash = other.clone();
    ops::import(&mut clash, &other, None).expect("import");
    assert!(clash.tools().all(|(_, t)| camcarve_vault::ids::is_guid(&t.id)));
}

/// The starters' ids are fixed, and GUIDs like every other: SolidCraft ships the same ones.
#[test]
fn every_starter_id_is_a_guid() {
    let lib = starter();
    let machines = camcarve_vault::machines::starter_machines();
    let materials = camcarve_vault::materials::starter_materials();
    let ids: Vec<&str> = (lib.tools().map(|(_, t)| t.id.as_str()))
        .chain(machines.machines.iter().map(|m| m.id.as_str()))
        .chain(materials.materials.iter().map(|m| m.id.as_str()))
        .collect();
    assert_eq!(ids.iter().collect::<std::collections::BTreeSet<_>>().len(), ids.len());
    for id in ids {
        assert!(camcarve_vault::ids::is_guid(id), "{id}");
    }
}
