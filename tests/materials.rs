//! Unit tests for the material database, without a file or a process involved.

use camcarve_vault::materials::{starter_materials, Material, Materials, MATERIALS_VERSION, MAX_MATERIALS};
use camcarve_vault::starter::starter;

/// SolidCraft's starter materials, written by the host's `starter_materials().to_text()`
/// (CAMCarve/routing-solidcraft, `crates/feature-routing/src/material.rs`). Regenerate it from the
/// host when its starter set changes; this pins the Vault's copy byte for byte.
const SOLIDCRAFT_STARTER: &str = camcarve_vault::starter::MATERIALS;

#[test]
fn starter_is_byte_identical_to_solidcrafts() {
    let db = starter_materials();
    assert_eq!(db.to_text().expect("text"), SOLIDCRAFT_STARTER);
    let back = Materials::parse(SOLIDCRAFT_STARTER).expect("parse");
    assert_eq!(back.to_text().expect("text"), SOLIDCRAFT_STARTER, "SolidCraft's file round-trips unchanged");
    assert_eq!(back, db);
}

#[test]
fn the_starter_set_passes_its_own_checks() {
    let db = starter_materials();
    db.check().expect("check");
    assert_eq!(db.materials.len(), 19);
}

/// Designs made before the database name the starter tools' materials: every name their cutting
/// data uses must find one, or SolidCraft refuses the export.
#[test]
fn every_material_the_starter_tools_cut_is_in_the_database() {
    let db = starter_materials();
    let lib = starter();
    for name in &lib.materials {
        assert!(db.find(name).is_some(), "the library names {name}, the database doesn't hold it");
    }
    for (_, t) in lib.tools() {
        for c in &t.cutting {
            assert!(db.find(&c.material).is_some(), "{} on {}: the row names {}, the database doesn't hold it", t.name, c.machine, c.material);
        }
    }
}

#[test]
fn a_material_is_found_by_any_of_its_names_in_any_case() {
    let db = starter_materials();
    let acrylic = db.find("Cast acrylic").expect("a starter").id.clone();
    for (key, name) in
        [("acrylic", "Cast acrylic"), (" PLEXIGLASS ", "Cast acrylic"), ("Aluminum", "Aluminium"), ("mdf", "MDF"), (&acrylic, "Cast acrylic")]
    {
        assert_eq!(db.find(key).map(|m| m.name.as_str()), Some(name), "{key}");
    }
    assert!(db.find("Unobtainium").is_none());
}

#[test]
fn a_new_materials_id_is_a_guid_whatever_its_name() {
    let mut db = starter_materials();
    let spec = camcarve_vault::ops::MaterialSpec { name: Some("Walnut slab".into()), ..Default::default() };
    let first = camcarve_vault::ops::mat_add(&mut db, &spec).expect("add");
    let copy = camcarve_vault::ops::mat_copy(&mut db, &first, None).expect("copy");
    camcarve_vault::ops::mat_delete(&mut db, &first).expect("delete");
    let again = camcarve_vault::ops::mat_add(&mut db, &spec).expect("add again");
    assert!(first != again && first != copy);
    assert!([&first, &copy, &again].iter().all(|id| camcarve_vault::ids::is_guid(id)));
}

#[test]
fn the_version_gate_refuses_newer_and_normalizes_older() {
    let text = starter_materials().to_text().expect("text");
    let newer = text.replacen("\"version\": 1,", "\"version\": 2,", 1);
    let err = Materials::parse(&newer).unwrap_err();
    assert!(err.contains("newer"), "{err}");
    // An older file reads, and its version becomes the one the Vault writes.
    let older = text.replacen("\"version\": 1,", "\"version\": 0,", 1);
    let back = Materials::parse(&older).expect("parse");
    assert_eq!(back.version, MATERIALS_VERSION);
    assert_eq!(back.materials.len(), 19);
}

#[test]
fn an_empty_file_is_a_broken_one() {
    assert!(Materials::parse("").is_err(), "an empty file is a broken one, not an empty database");
    assert!(Materials::parse("   ").is_err());
}

#[test]
fn a_broken_database_is_refused_with_the_reason() {
    let refused = |change: &dyn Fn(&mut Materials)| {
        let mut db = starter_materials();
        change(&mut db);
        Materials::parse(&db.to_text().expect("text")).unwrap_err()
    };
    assert!(refused(&|d| d.materials[0].name = "plexiglass".into()).contains("used twice"));
    assert!(refused(&|d| d.materials[1].id = d.materials[0].id.clone()).contains("share the id"));
    assert!(refused(&|d| d.materials[0].cuts_like = Some(d.materials[0].id.clone())).contains("like itself"));
    assert!(refused(&|d| d.materials[0].cuts_like = Some("gone".into())).contains("doesn't have"));
    assert!(refused(&|d| d.materials[0].thicknesses = vec![0.0]).contains("thickness"));
    assert!(refused(&|d| d.materials[0].thicknesses = vec![1001.0]).contains("at most 1000"));
    assert!(refused(&|d| d.materials[0].thicknesses = vec![1.0; 65]).contains("at most 64 thicknesses"));
    assert!(refused(&|d| d.materials[0].other_names = (0..33).map(|i| format!("n{i}")).collect()).contains("at most 32 other names"));
    assert!(refused(&|d| d.materials[0].other_names.push(" ".into())).contains("another name is empty"));
    assert!(refused(&|d| d.materials[0].name = "x".repeat(65)).contains("at most 64 characters"));
    assert!(refused(&|d| d.materials[0].notes = "x".repeat(4001)).contains("at most 4000 characters"));
    assert!(refused(&|d| d.materials[0].warning = "x".repeat(4001)).contains("at most 4000 characters"));
    assert!(refused(&|d| d.materials[0].name = " ".into()).contains("needs a name"));
    assert!(refused(&|d| d.materials[0].id = " ".into()).contains("needs an id"));
}

#[test]
fn the_database_keeps_at_most_a_thousand_materials() {
    let mut db = Materials::default();
    for i in 0..=MAX_MATERIALS {
        db.materials.push(Material { id: format!("m{i}"), name: format!("M{i}"), ..Material::default() });
    }
    let err = db.check().unwrap_err();
    assert!(err.contains("at most 1000"), "{err}");
    db.materials.pop();
    db.check().expect("check");
}

#[test]
fn removing_a_material_unlinks_the_ones_that_cut_like_it() {
    let mut db = starter_materials();
    let acrylic = db.find("Cast acrylic").expect("a starter").id.clone();
    assert_eq!(db.remove(&acrylic), ["Extruded acrylic", "HDPE", "Polycarbonate", "PVC foam board", "Solid surface"]);
    db.check().expect("check");
}

#[test]
fn restoring_adds_only_what_is_missing_and_changes_nothing_else() {
    let mut db = starter_materials();
    let id = |db: &Materials, name: &str| db.find(name).expect("a starter").id.clone();
    let (brass, mdf) = (id(&db, "Brass"), id(&db, "MDF"));
    db.remove(&brass);
    db.remove(&mdf);
    db.materials[0].notes = "mine".into();
    db.materials.push(Material { id: "shop-mdf".into(), name: "mdf".into(), ..Material::default() });
    let (added, skipped) = db.restore_starters();
    assert_eq!(added, ["Brass"]);
    assert_eq!(skipped, [("MDF".to_string(), "mdf".to_string())], "its name is the user's material's");
    assert_eq!(db.materials[0].notes, "mine");
    // The materials that cut like the skipped starter name none now, and the database still checks.
    db.check().expect("check");
    assert!(db.materials.iter().all(|m| m.cuts_like.as_deref() != Some(mdf.as_str())));
    assert_eq!(db.restore_starters().0, Vec::<String>::new());
}

#[test]
fn unknown_fields_survive_a_save() {
    // A newer SolidCraft might add fields at any level without bumping the format version.
    let first = format!("\"id\": \"{}\",", starter_materials().materials[0].id);
    let text = SOLIDCRAFT_STARTER.replacen("\"version\": 1,", "\"version\": 1, \"database_note\": \"keep me\",", 1).replacen(
        &first,
        &format!("{first} \"supplier\": \"Acme\","),
        1,
    );
    let db = Materials::parse(&text).expect("parse");
    assert_eq!(db.extra.get("database_note").and_then(|v| v.as_str()), Some("keep me"));
    assert_eq!(db.materials[0].extra.get("supplier").and_then(|v| v.as_str()), Some("Acme"));
    let out = db.to_text().expect("text");
    assert!(out.contains("\"database_note\": \"keep me\""), "{out}");
    assert!(out.contains("\"supplier\": \"Acme\""), "{out}");
}

#[test]
fn optional_fields_are_omitted_when_empty() {
    let mut db = Materials::default();
    db.materials.push(Material { id: "x".into(), name: "X".into(), ..Material::default() });
    let text = db.to_text().expect("text");
    assert!(
        !text.contains("other_names")
            && !text.contains("thicknesses")
            && !text.contains("notes")
            && !text.contains("warning")
            && !text.contains("cuts_like"),
        "{text}"
    );
    assert!(text.contains("\"category\": \"other\""), "{text}");
    assert!(text.contains("\"laser\": \"unknown\""), "{text}");
    assert_eq!(Materials::parse(&text).expect("parse"), db);
}

// ------------------------------------------------- links by id (#17) ----

/// A tool database with one tool whose rows are given as JSON.
fn lib_with_rows(rows: &str, numbers: &str, materials: &str) -> camcarve_vault::db::Library {
    let text = format!(
        r#"{{"version": 1, "materials": [{materials}], "machines": ["Shop router"], "groups": [{{"name": "G", "tools": [
            {{"id": "t1", "name": "6 mm", "geometry": {{"kind": "end_mill", "diameter": 6.0, "flutes": 2}},
              "cutting": [{rows}], "numbers": [{numbers}]}}]}}]}}"#
    );
    camcarve_vault::db::Library::parse(&text).expect("a tool database")
}

fn mdf_board() -> Materials {
    // The starter's MDF, renamed in SolidCraft: its id stays. The id is "mdf" here, so the rows
    // below can name it.
    let mut db = starter_materials();
    let id = db.find("MDF").expect("the starter has MDF").id.clone();
    for m in db.materials.iter_mut().filter(|m| m.cuts_like.as_ref() == Some(&id)) {
        m.cuts_like = Some("mdf".into());
    }
    let mdf = db.materials.iter_mut().find(|m| m.id == id).expect("the starter has MDF");
    mdf.id = "mdf".into();
    mdf.name = "MDF board".into();
    db
}

const ROUTERS: &str = r#"{"version": 1, "machines": [{"id": "shop-router", "name": "Shop router"}, {"id": "cnc-2", "name": "Garage CNC"}]}"#;

#[test]
fn a_renamed_materials_rows_linked_by_id_still_count_for_it() {
    let db = mdf_board();
    let lib = lib_with_rows(r#"{"material": "MDF", "material_id": "mdf", "machine": "Shop router", "feed": 1000}"#, "", r#""MDF""#);
    let report = camcarve_vault::coherence::report(&[("shop.json", &lib)], &db);
    let mdf = report.usage.iter().find(|u| u.id == "mdf").expect("MDF's usage");
    assert_eq!((mdf.tools, mdf.rows), (1, 1), "the row is MDF board's by its id");
    assert!(report.orphans.is_empty(), "not an orphan: {:?}", report.orphans);
    // The same row without its id goes by its name, which no material has now.
    let by_name = lib_with_rows(r#"{"material": "Old stock", "machine": "Shop router", "feed": 1000}"#, "", "");
    assert_eq!(camcarve_vault::coherence::report(&[("shop.json", &by_name)], &db).orphans.len(), 1);
}

#[test]
fn deleting_a_material_takes_its_rows_linked_by_id_and_by_name() {
    let mut lib = lib_with_rows(
        r#"{"material": "MDF", "material_id": "mdf", "feed": 1000},
           {"material": "mdf ", "feed": 1100},
           {"material": "MDF", "material_id": "hdf", "feed": 1200},
           {"material": "Oak", "feed": 900}"#,
        "",
        r#""MDF", "Oak""#,
    );
    let names = vec!["MDF board".to_string(), "MDF".to_string()];
    let (gone, listed) = camcarve_vault::ops::drop_material(&mut lib, "mdf", &names);
    assert_eq!(gone, 2, "its id's row and the row by its name; a row linked to another material stays");
    assert_eq!(listed, vec!["MDF".to_string()]);
    let feeds: Vec<f64> = lib.tools().flat_map(|(_, t)| t.cutting.iter().map(|c| c.feed)).collect();
    assert_eq!(feeds, vec![1200.0, 900.0]);
}

/// The review of #19: a row linked by id under a name from before a rename takes that name out
/// of the list with it, unless a row that stays still uses the name.
#[test]
fn deleting_a_renamed_material_takes_its_old_listed_name_too() {
    let mut lib = lib_with_rows(r#"{"material": "MDF", "material_id": "mdf", "feed": 1000}"#, "", r#""MDF", "Oak""#);
    let (gone, listed) = camcarve_vault::ops::drop_material(&mut lib, "mdf", &["MDF board".to_string()]);
    assert_eq!((gone, listed), (1, vec!["MDF".to_string()]));
    assert_eq!(lib.materials, vec!["Oak".to_string()]);
    // The old name stays listed while another row still goes by it.
    let mut kept = lib_with_rows(
        r#"{"material": "MDF", "material_id": "mdf", "feed": 1000}, {"material": "MDF", "material_id": "hdf", "feed": 1100}"#,
        "",
        r#""MDF""#,
    );
    let (_, listed) = camcarve_vault::ops::drop_material(&mut kept, "mdf", &["MDF board".to_string()]);
    assert!(listed.is_empty() && kept.materials == vec!["MDF".to_string()], "{listed:?}");
}

#[test]
fn a_save_links_rows_and_numbers_by_id_and_brings_renamed_labels_up_to_date() {
    let db = mdf_board();
    let known = camcarve_vault::links::Known::new(Some(&db), Some(ROUTERS));
    let mut lib = lib_with_rows(
        r#"{"material": "MDF", "material_id": "mdf", "machine": "shop router", "feed": 1000},
           {"material": "Plywood", "machine": "Nowhere", "feed": 1100}"#,
        r#"{"machine": "Garage CNC", "number": 3}"#,
        r#""MDF", "Plywood""#,
    );
    let linked = camcarve_vault::links::link(&mut lib, &known);
    let t = lib.tools().next().expect("the tool").1;
    let (a, b) = (&t.cutting[0], &t.cutting[1]);
    assert_eq!((a.material.as_str(), a.material_id.as_deref()), ("MDF board", Some("mdf")), "renamed by its id");
    assert_eq!(
        (a.machine.as_str(), a.machine_id.as_deref()),
        ("shop router", Some("shop-router")),
        "found by its name in any case; the label stays as written"
    );
    assert_eq!(b.material_id.as_deref(), db.find("Softwood plywood").map(|m| m.id.as_str()), "linked by its name");
    assert_eq!(b.machine_id, None, "no such machine: left going by its name");
    assert_eq!(t.numbers[0].machine_id.as_deref(), Some("cnc-2"));
    assert_eq!(lib.materials, vec!["MDF board".to_string(), "Plywood".to_string()], "the name list follows the rename");
    assert!(linked.ids >= 3, "{linked:?}");
    // Linking again changes nothing.
    let again = lib.clone();
    assert_eq!(camcarve_vault::links::link(&mut lib, &known), camcarve_vault::links::Linked::default());
    assert_eq!(lib, again);
}

#[test]
fn a_name_two_records_share_is_left_without_an_id() {
    let two = r#"{"machines": [{"id": "a", "name": "Router"}, {"id": "b", "name": "router"}]}"#;
    let known = camcarve_vault::links::Known::new(None, Some(two));
    let mut lib = lib_with_rows(r#"{"material": "MDF", "machine": "Router", "feed": 1000}"#, "", "");
    camcarve_vault::links::link(&mut lib, &known);
    assert_eq!(lib.tools().next().expect("the tool").1.cutting[0].machine_id, None);
}

#[test]
fn an_edited_database_in_solidcrafts_folder_links_to_the_data_folder_above_it() {
    let data = std::env::temp_dir().join(format!("vault-links-{}", std::process::id()));
    let libs = data.join("tool-libraries");
    std::fs::create_dir_all(&libs).expect("folders");
    std::fs::write(data.join("materials.json"), mdf_board().to_text().expect("text")).expect("materials");
    std::fs::write(data.join("machines.json"), ROUTERS).expect("machines");
    let file = libs.join("shop.json");
    let lib = lib_with_rows(r#"{"material": "MDF board", "machine": "Shop router", "feed": 1000}"#, "", r#""MDF board""#);
    camcarve_vault::store::save_edited(&file, &lib).expect("saved");
    let text = std::fs::read_to_string(&file).expect("read back");
    assert!(text.contains(r#""material_id": "mdf""#) && text.contains(r#""machine_id": "shop-router""#), "{text}");
    // A new database is saved as it is: SolidCraft's starter bytes, whatever the folder holds.
    let fresh = libs.join("new.json");
    camcarve_vault::store::save(&fresh, &starter()).expect("saved");
    assert_eq!(std::fs::read_to_string(&fresh).expect("read back"), camcarve_vault::starter::TOOLS);
    let _ = std::fs::remove_dir_all(&data);
}
