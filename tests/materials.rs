//! Unit tests for the material database, without a file or a process involved.

use tooldb::materials::{starter_materials, Material, Materials, MATERIALS_VERSION, MAX_MATERIALS};
use tooldb::starter::starter;

/// SolidCraft's starter materials, written by the host's `starter_materials().to_text()`
/// (CAMCarve/routing-solidcraft, `crates/feature-routing/src/material.rs`). Regenerate it from the
/// host when its starter set changes; this pins tooldb's copy byte for byte.
const SOLIDCRAFT_STARTER: &str = include_str!("data/materials-starter.json");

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
    for (key, id) in
        [("acrylic", "cast-acrylic"), (" PLEXIGLASS ", "cast-acrylic"), ("Aluminum", "aluminium"), ("mdf", "mdf"), ("cast-acrylic", "cast-acrylic")]
    {
        assert_eq!(db.find(key).map(|m| m.id.as_str()), Some(id), "{key}");
    }
    assert!(db.find("Unobtainium").is_none());
}

#[test]
fn fresh_ids_follow_the_same_scheme_the_tools_use() {
    let db = starter_materials();
    assert_eq!(db.fresh_id("PVC foam board"), "pvc-foam-board-2", "the starter already holds the bare id");
    assert_eq!(db.fresh_id("Sintra XL"), "sintra-xl");
    assert_eq!(db.fresh_id("  "), "material", "a name with no letters falls back to 'material'");
}

#[test]
fn the_version_gate_refuses_newer_and_normalizes_older() {
    let text = starter_materials().to_text().expect("text");
    let newer = text.replacen("\"version\": 1,", "\"version\": 2,", 1);
    let err = Materials::parse(&newer).unwrap_err();
    assert!(err.contains("newer"), "{err}");
    // An older file reads, and its version becomes the one tooldb writes.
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
    assert!(refused(&|d| d.materials[1].id = "softwood".into()).contains("share the id"));
    assert!(refused(&|d| d.materials[0].cuts_like = Some("softwood".into())).contains("like itself"));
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
    assert_eq!(db.remove("cast-acrylic"), ["Extruded acrylic", "HDPE", "Polycarbonate", "PVC foam board", "Solid surface"]);
    db.check().expect("check");
}

#[test]
fn restoring_adds_only_what_is_missing_and_changes_nothing_else() {
    let mut db = starter_materials();
    db.remove("brass");
    db.remove("mdf");
    db.materials[0].notes = "mine".into();
    db.materials.push(Material { id: "shop-mdf".into(), name: "mdf".into(), ..Material::default() });
    let (added, skipped) = db.restore_starters();
    assert_eq!(added, ["Brass"]);
    assert_eq!(skipped, [("MDF".to_string(), "mdf".to_string())], "its name is the user's material's");
    assert_eq!(db.materials[0].notes, "mine");
    // The materials that cut like the skipped starter name none now, and the database still checks.
    db.check().expect("check");
    assert!(db.materials.iter().all(|m| m.cuts_like.as_deref() != Some("mdf")));
    assert_eq!(db.restore_starters().0, Vec::<String>::new());
}

#[test]
fn unknown_fields_survive_a_save() {
    // A newer SolidCraft might add fields at any level without bumping the format version.
    let text = SOLIDCRAFT_STARTER.replacen("\"version\": 1,", "\"version\": 1, \"database_note\": \"keep me\",", 1).replacen(
        "\"id\": \"softwood\",",
        "\"id\": \"softwood\", \"supplier\": \"Acme\",",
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
