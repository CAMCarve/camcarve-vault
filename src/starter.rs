//! The starting database: a common set of router bits with cutting data for a hobby router
//! (1.5 kW, 24,000 rpm spindle), plus the laser group Carvepath's starter carries — exactly the
//! set Carvepath's Tool Database panel offers when you make a new database from the starter set,
//! mirroring `carvepath` 0.5.0's `carvepath_engine::library::starter()` tool for tool and number
//! for number, byte for byte (Carvepath's starter has carried its laser since 0.3.0). A database
//! made here is the one Carvepath would have made.
//!
//! Feeds come from the bit makers' chip loads (Amana, Freud, SpeTool) at or below the low end of their
//! ranges, with shallower passes and lower speeds for acrylic and aluminium, and drills at
//! 8,000 rpm. They are starting points: check them against the bit maker's figures and a cut in
//! scrap before cutting anything precious.

use crate::db::{Cutting, Extra, Geometry, Group, LibTool, Library, Number, ToolKind, Units, VERSION};

const MACHINE: &str = "My router";
const MATERIALS: [&str; 5] = ["Softwood", "Hardwood", "MDF", "Acrylic", "Aluminium"];

/// Per material, in `MATERIALS`' order: (pass depth mm, stepover, rpm, feed, plunge feed mm/min).
type Rows = [(f64, f64, f64, f64, f64); 5];

const END_MILL_18: Rows = [
    (1.6, 0.4, 18000.0, 2740.0, 800.0),
    (1.2, 0.4, 18000.0, 2290.0, 640.0),
    (1.6, 0.4, 18000.0, 3200.0, 960.0),
    (1.0, 0.4, 16000.0, 2030.0, 500.0),
    (0.5, 0.3, 12000.0, 610.0, 150.0),
];
const END_MILL_14: Rows = [
    (3.2, 0.4, 16000.0, 3660.0, 1000.0),
    (2.5, 0.4, 16000.0, 3250.0, 900.0),
    (3.2, 0.4, 16000.0, 4060.0, 1000.0),
    (2.0, 0.4, 14000.0, 2840.0, 700.0),
    (0.5, 0.25, 12000.0, 1100.0, 200.0),
];
const END_MILL_6MM: Rows = [
    (3.0, 0.4, 16000.0, 3500.0, 1000.0),
    (2.4, 0.4, 16000.0, 3100.0, 900.0),
    (3.0, 0.4, 16000.0, 3900.0, 1000.0),
    (1.9, 0.4, 14000.0, 2700.0, 700.0),
    (0.5, 0.25, 12000.0, 1050.0, 200.0),
];
const BALL_18: Rows = [
    (1.6, 0.1, 18000.0, 3200.0, 1000.0),
    (1.2, 0.1, 18000.0, 2740.0, 800.0),
    (1.6, 0.1, 18000.0, 3200.0, 1000.0),
    (0.8, 0.1, 16000.0, 2030.0, 600.0),
    (0.3, 0.1, 14000.0, 710.0, 200.0),
];
const BALL_14: Rows = [
    (3.2, 0.1, 16000.0, 4060.0, 1000.0),
    (2.5, 0.1, 16000.0, 3250.0, 900.0),
    (3.2, 0.1, 16000.0, 4060.0, 1000.0),
    (1.6, 0.1, 14000.0, 2840.0, 700.0),
    (0.4, 0.1, 12000.0, 910.0, 200.0),
];
const BULL_14: Rows = [
    (3.2, 0.2, 16000.0, 3660.0, 1000.0),
    (2.5, 0.2, 16000.0, 3250.0, 900.0),
    (3.2, 0.2, 16000.0, 4060.0, 1000.0),
    (2.0, 0.2, 14000.0, 2840.0, 700.0),
    (0.5, 0.2, 12000.0, 1100.0, 200.0),
];
const TAPERED: Rows = [
    (1.5, 0.12, 18000.0, 1370.0, 450.0),
    (1.0, 0.12, 18000.0, 1200.0, 400.0),
    (1.5, 0.12, 18000.0, 1370.0, 450.0),
    (0.5, 0.12, 18000.0, 1000.0, 300.0),
    (0.2, 0.12, 18000.0, 730.0, 200.0),
];
const V_BIT: Rows = [
    (3.0, 0.2, 18000.0, 1830.0, 600.0),
    (2.0, 0.2, 18000.0, 1650.0, 550.0),
    (3.0, 0.2, 18000.0, 3000.0, 1000.0),
    (1.0, 0.2, 16000.0, 1630.0, 500.0),
    (0.2, 0.2, 12000.0, 610.0, 150.0),
];
const ENGRAVER: Rows = [
    (0.5, 0.2, 18000.0, 910.0, 300.0),
    (0.4, 0.2, 18000.0, 690.0, 230.0),
    (0.5, 0.2, 18000.0, 910.0, 300.0),
    (0.3, 0.2, 16000.0, 610.0, 200.0),
    (0.1, 0.2, 12000.0, 400.0, 100.0),
];
// A drill only plunges; its pass depth is a peck: twice the diameter in wood, once in the rest.
const DRILL_3: Rows = [
    (6.0, 0.4, 8000.0, 810.0, 810.0),
    (6.0, 0.4, 8000.0, 610.0, 610.0),
    (6.0, 0.4, 8000.0, 810.0, 810.0),
    (3.0, 0.4, 8000.0, 610.0, 610.0),
    (3.0, 0.4, 8000.0, 410.0, 410.0),
];
const DRILL_6: Rows = [
    (12.0, 0.4, 8000.0, 1220.0, 1220.0),
    (12.0, 0.4, 8000.0, 1020.0, 1020.0),
    (12.0, 0.4, 8000.0, 1220.0, 1220.0),
    (6.0, 0.4, 8000.0, 810.0, 810.0),
    (6.0, 0.4, 8000.0, 410.0, 410.0),
];

fn cutting(rows: Rows) -> Vec<Cutting> {
    MATERIALS
        .iter()
        .zip(rows)
        .map(|(m, (pass_depth, stepover, rpm, feed, plunge_feed))| Cutting {
            material: m.to_string(),
            machine: MACHINE.to_string(),
            material_id: None,
            machine_id: None,
            pass_depth,
            stepover,
            rpm,
            feed,
            plunge_feed,
            // Router rows carry no laser fields, and they are omitted on save at these
            // defaults.
            power_pct: 0.0,
            passes: 0,
            air_assist: false,
            extra: Extra::new(),
        })
        .collect()
}

/// The starter laser's rows: one per material it cuts, at the engine's figures — full power,
/// air assist on, and the speed and passes each material takes.
fn laser_rows() -> Vec<Cutting> {
    [("Softwood", 300.0, 2), ("Hardwood", 200.0, 3), ("MDF", 240.0, 3)]
        .iter()
        .map(|(material, feed, passes)| Cutting {
            material: material.to_string(),
            machine: MACHINE.to_string(),
            material_id: None,
            machine_id: None,
            pass_depth: 1.5,
            stepover: 0.4,
            rpm: 18000.0,
            feed: *feed,
            plunge_feed: 300.0,
            power_pct: 100.0,
            passes: *passes,
            air_assist: true,
            extra: Extra::new(),
        })
        .collect()
}

/// A new database with the starter set: the router bits and the laser group Carvepath's starter carries.
pub fn starter() -> Library {
    let mut lib = Library {
        version: VERSION,
        materials: MATERIALS.iter().map(|m| m.to_string()).collect(),
        machines: vec![MACHINE.to_string()],
        groups: Vec::new(),
        extra: Extra::new(),
    };

    let em = |d: f64, fl: f64| Geometry { kind: ToolKind::EndMill, diameter: d, flutes: 2, flute_length: fl, ..Geometry::default() };
    type Starter = (&'static str, Geometry, Rows, &'static str);
    let set: [(&str, Vec<Starter>); 6] = [
        (
            "End Mills",
            vec![
                ("1/8 in end mill", em(3.175, 12.7), END_MILL_18, "2-flute upcut"),
                ("1/4 in end mill", em(6.35, 25.4), END_MILL_14, "2-flute upcut"),
                ("6 mm end mill", em(6.0, 22.0), END_MILL_6MM, "2-flute upcut"),
            ],
        ),
        (
            "Ball Nose",
            vec![
                (
                    "1/8 in ball nose",
                    Geometry { kind: ToolKind::BallNose, diameter: 3.175, flutes: 2, flute_length: 12.7, ..Geometry::default() },
                    BALL_18,
                    "",
                ),
                (
                    "1/4 in ball nose",
                    Geometry { kind: ToolKind::BallNose, diameter: 6.35, flutes: 2, flute_length: 25.4, ..Geometry::default() },
                    BALL_14,
                    "",
                ),
                (
                    "1/4 in bull nose r1",
                    Geometry { kind: ToolKind::BullNose, diameter: 6.35, corner_radius: 1.0, flutes: 2, flute_length: 19.0, ..Geometry::default() },
                    BULL_14,
                    "corner radius 1 mm",
                ),
            ],
        ),
        (
            "Tapered Ball Nose",
            vec![(
                "1/16 in tapered ball nose",
                Geometry {
                    kind: ToolKind::TaperedBallNose,
                    diameter: 6.35,
                    angle_deg: 7.2,
                    tip_radius: 0.79375,
                    flutes: 2,
                    flute_length: 25.4,
                    ..Geometry::default()
                },
                TAPERED,
                "1/32 in tip radius, 3.6 degrees per side, 1/4 in shank",
            )],
        ),
        (
            "V-Bits",
            vec![
                (
                    "60 deg V-bit",
                    Geometry { kind: ToolKind::VBit, diameter: 12.7, angle_deg: 60.0, flutes: 2, flute_length: 11.0, ..Geometry::default() },
                    V_BIT,
                    "1/2 in",
                ),
                (
                    "90 deg V-bit",
                    Geometry { kind: ToolKind::VBit, diameter: 12.7, angle_deg: 90.0, flutes: 2, flute_length: 6.35, ..Geometry::default() },
                    V_BIT,
                    "1/2 in",
                ),
            ],
        ),
        (
            "Engraving",
            vec![(
                "30 deg engraver 0.2 mm tip",
                Geometry {
                    kind: ToolKind::VBit,
                    diameter: 3.175,
                    angle_deg: 30.0,
                    tip_diameter: 0.2,
                    flutes: 1,
                    flute_length: 5.5,
                    ..Geometry::default()
                },
                ENGRAVER,
                "",
            )],
        ),
        (
            "Drills",
            vec![
                (
                    "3 mm drill",
                    Geometry { kind: ToolKind::Drill, diameter: 3.0, angle_deg: 118.0, flutes: 2, flute_length: 30.0, ..Geometry::default() },
                    DRILL_3,
                    "",
                ),
                (
                    "6 mm drill",
                    Geometry { kind: ToolKind::Drill, diameter: 6.0, angle_deg: 118.0, flutes: 2, flute_length: 50.0, ..Geometry::default() },
                    DRILL_6,
                    "",
                ),
            ],
        ),
    ];

    let mut number = 0;
    for (group, tools) in set {
        let mut g = Group { name: group.to_string(), ..Group::default() };
        for (name, geometry, rows, notes) in tools {
            number += 1;
            let mut t = LibTool {
                id: String::new(),
                name: name.to_string(),
                notes: notes.to_string(),
                cutting: cutting(rows),
                geometry,
                numbers: vec![Number::new(MACHINE, number)],
                units: None,
                extra: Extra::new(),
            };
            t.id = lib.fresh_id(name);
            g.tools.push(t);
        }
        lib.groups.push(g);
    }

    // The laser group Carvepath's starter carries, after the bits: the engine's laser tool with
    // its number and rows as the engine writes them (its starter has carried the laser since
    // 0.3.0). Its number, T90, sits inside the range the host takes.
    let mut laser = LibTool {
        id: String::new(),
        name: "xTool D1 Pro 10 W laser".to_string(),
        notes: "Kerf about 0.1 mm. Speeds for 3 mm sheet at full power: check on scrap. Diode lasers don't cut clear acrylic or metal".to_string(),
        cutting: laser_rows(),
        geometry: Geometry { kind: ToolKind::Laser, diameter: 0.1, flutes: 1, ..Geometry::default() },
        numbers: vec![Number::new(MACHINE, 90)],
        units: Some(Units::Mm),
        extra: Extra::new(),
    };
    laser.id = lib.fresh_id(&laser.name);
    let mut lasers = Group { name: "Lasers".to_string(), ..Group::default() };
    lasers.tools.push(laser);
    lib.groups.push(lasers);
    lib
}
