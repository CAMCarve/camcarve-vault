-- A made-up Vectric tool database (.vtdb) for tests/vectric.rs, in Vectric's schema (version 12
-- tables, the ones the Vault reads). Rebuild with:
--   rm -f tests/data/vectric-sample.vtdb && sqlite3 tests/data/vectric-sample.vtdb < tests/data/vectric-sample.sql
-- It exercises: every tool type the Vault maps or skips, inch and mm tools, feed-rate codes, name
-- templates, a stepover-less row, an incomplete row, a duplicate name, a note long enough for
-- overflow pages, a table spanning several pages (materials), and rows written before ALTER TABLE
-- added a column (length_units, tool_number), which SQLite stores short.
PRAGMA page_size = 1024;

CREATE TABLE IF NOT EXISTS "machine" (
	"id"	TEXT NOT NULL UNIQUE,
	"name"	TEXT NOT NULL UNIQUE,
	"make"	TEXT,
	"model"	TEXT,
	"controller_type"	TEXT,
	"dimensions_units"	INTEGER,
	"max_width"	REAL,
	"max_height"	REAL,
	"support_rotary"	INTEGER,
	"support_tool_change"	INTEGER,
	PRIMARY KEY("id")
);
CREATE TABLE IF NOT EXISTS "material" (
	"id"	TEXT NOT NULL UNIQUE,
	"name"	TEXT NOT NULL UNIQUE,
	PRIMARY KEY("id")
);
CREATE TABLE IF NOT EXISTS "tool_tree_entry" (
	"id"	TEXT NOT NULL UNIQUE,
	"parent_group_id"	TEXT,
	"sibling_order"	INTEGER NOT NULL,
	"tool_geometry_id"	TEXT UNIQUE,
	"name"	TEXT,
	"notes"	TEXT,
	"expanded"	INTEGER,
	PRIMARY KEY("id","parent_group_id","sibling_order")
);
CREATE TABLE IF NOT EXISTS "tool_cutting_data" (
	"id"	TEXT NOT NULL UNIQUE,
	"rate_units"	INTEGER NOT NULL,
	"feed_rate"	REAL,
	"plunge_rate"	REAL,
	"spindle_speed"	INTEGER,
	"spindle_dir"	INTEGER,
	"stepdown"	REAL,
	"stepover"	REAL,
	"clear_stepover"	REAL,
	"thread_depth"	REAL,
	"thread_step_in"	REAL,
	"laser_power"	REAL,
	"laser_passes"	INTEGER,
	"laser_burn_rate"	REAL,
	"line_width"	REAL,
	PRIMARY KEY("id")
);
CREATE TABLE IF NOT EXISTS "tool_entity" (
	"id"	TEXT NOT NULL UNIQUE,
	"material_id"	TEXT,
	"machine_id"	TEXT,
	"tool_geometry_id"	TEXT,
	"tool_cutting_data_id"	TEXT NOT NULL,
	PRIMARY KEY("tool_geometry_id","material_id","machine_id")
);
CREATE TABLE IF NOT EXISTS "tool_geometry" (
   "id"	TEXT NOT NULL UNIQUE,
   "name_format"	TEXT NOT NULL,
   "notes"	TEXT,
   "tool_type"	INTEGER NOT NULL,
   "units"	INTEGER NOT NULL,
   "diameter"	REAL,
   "included_angle"	REAL,
   "flat_diameter"	REAL,
   "num_flutes"	INTEGER,
   "flute_length"	REAL,
   "thread_pitch"	REAL,
   "outline"	BLOB,
   "tip_radius" REAL,
   PRIMARY KEY("id")
);

INSERT INTO machine (id, name) VALUES ('mc1', 'Test Router'), ('mc2', 'New Machine');
INSERT INTO material (id, name) VALUES ('m-mdf', 'MDF'), ('m-hard', 'Hardwood'), ('m-acr', 'Acrylic');
-- 300 more materials: the table spans several 1 KiB pages, so it has interior pages.
WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 300)
INSERT INTO material (id, name) SELECT 'bulk-' || i, 'Bulk material ' || printf('%03d', i) FROM n;

-- The tree: Mine / {End Mills, Carving, Odd}. Out of sibling order on purpose.
INSERT INTO tool_tree_entry (id, parent_group_id, sibling_order, tool_geometry_id, name) VALUES
  ('root', NULL, 0, NULL, 'Mine'),
  ('f-carve', 'root', 1, NULL, 'Carving'),
  ('f-mills', 'root', 0, NULL, 'End Mills'),
  ('f-odd', 'root', 2, NULL, 'Odd'),
  ('t-upcut', 'f-mills', 0, 'g-upcut', '1/4" Upcut'),
  ('t-upcut2', 'f-mills', 1, 'g-upcut2', '1/4" Upcut'),
  ('t-ball', 'f-mills', 2, 'g-ball', NULL),
  ('t-engr', 'f-carve', 0, 'g-engr', NULL),
  ('t-tbn', 'f-carve', 1, 'g-tbn', 'Tapered 1/16" tip'),
  ('t-vbit', 'f-carve', 2, 'g-vbit', NULL),
  ('t-form', 'f-odd', 0, 'g-form', 'Roundover 1/4" R'),
  ('t-drill', 'f-odd', 1, 'g-drill', NULL);

INSERT INTO tool_geometry (id, name_format, notes, tool_type, units, diameter, included_angle, flat_diameter, num_flutes, flute_length, tip_radius) VALUES
  ('g-upcut', 'unused', 'Long note: ' || hex(zeroblob(2000)), 1, 1, 0.25, NULL, NULL, 2, 1.0, NULL),
  ('g-upcut2', 'unused', NULL, 1, 1, 0.25, NULL, NULL, 3, NULL, NULL),
  ('g-ball', '{Tool Type} ({Diameter|F}{Units Short})', NULL, 0, 0, 6.0, NULL, NULL, 2, 20.0, NULL),
  ('g-engr', '{Tool Type} ({Side Angle|.0}°, Tip {Flat Diameter} - {Diameter|F}{Units Short})', NULL, 4, 0, 3.0, 15.0, 0.2, 1, NULL, NULL),
  ('g-tbn', 'unused', NULL, 5, 1, 0.25, 3.5, NULL, 2, NULL, 0.03125),
  ('g-vbit', '{Tool Type} ({Included Angle|.0}° - {Diameter|F}{Units Short})', NULL, 3, 1, 0.5, 90.0, NULL, 2, NULL, NULL),
  ('g-form', 'unused', NULL, 8, 1, 1.0, NULL, NULL, 2, NULL, NULL),
  ('g-drill', 'Drill {Diameter}{Units Short}', NULL, 6, 0, 3.0, NULL, NULL, 2, NULL, NULL);

-- Written before length_units and tool_number existed: these rows are stored short (mm).
INSERT INTO tool_cutting_data (id, rate_units, feed_rate, plunge_rate, spindle_speed, stepdown, stepover) VALUES
  ('c-ball-mdf', 1, 2000, 500, 16000, 3.0, 0.6),
  ('c-ball-hard', 0, 20, 5, 15000, 1.5, 0.6);
ALTER TABLE tool_cutting_data ADD COLUMN "length_units" INTEGER NOT NULL DEFAULT 0;
ALTER TABLE tool_cutting_data ADD COLUMN "tool_number" INTEGER;
INSERT INTO tool_cutting_data (id, rate_units, feed_rate, plunge_rate, spindle_speed, stepdown, stepover, length_units, tool_number) VALUES
  ('c-upcut-num', 4, NULL, NULL, NULL, NULL, NULL, 0, 3),
  ('c-upcut-mdf', 4, 100, 30, 18000, 0.125, 0.1, 1, NULL),
  ('c-upcut2-num', 4, NULL, NULL, NULL, NULL, NULL, 0, 3),
  ('c-ball-acr', 1, NULL, 400, 16000, 2.0, 0.6, 0, NULL),
  ('c-engr-any', 1, 1500, 300, 18000, 0.5, 0.3, 0, NULL),
  ('c-tbn-mdf', 4, 80, 20, 18000, 0.05, 0.00625, 1, 7),
  ('c-vbit-mdf', 3, 2, 0.5, 18000, 0.2, NULL, 1, NULL),
  ('c-drill-mdf', 2, 1.0, 0.3, 8000, 2.0, NULL, 0, 9);

INSERT INTO tool_entity (id, material_id, machine_id, tool_geometry_id, tool_cutting_data_id) VALUES
  ('e1', NULL, 'mc1', 'g-upcut', 'c-upcut-num'),
  ('e2', 'm-mdf', 'mc1', 'g-upcut', 'c-upcut-mdf'),
  ('e3', NULL, 'mc1', 'g-upcut2', 'c-upcut2-num'),
  ('e4', 'm-mdf', 'mc1', 'g-ball', 'c-ball-mdf'),
  ('e5', 'm-hard', 'mc1', 'g-ball', 'c-ball-hard'),
  ('e6', 'm-acr', 'mc1', 'g-ball', 'c-ball-acr'),
  ('e7', NULL, 'mc1', 'g-engr', 'c-engr-any'),
  ('e8', 'm-mdf', 'mc1', 'g-tbn', 'c-tbn-mdf'),
  ('e9', 'm-mdf', 'mc1', 'g-vbit', 'c-vbit-mdf'),
  ('e10', 'm-mdf', 'mc1', 'g-drill', 'c-drill-mdf');
