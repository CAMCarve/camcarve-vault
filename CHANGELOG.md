# Changelog

CAMCarve Vault (tooldb up to 0.2.0) manages SolidCraft Routing's tool libraries, machines and
materials (Carvepath's tool databases up to 0.3.0). Each release's notes are its section here: the
release workflow refuses a tag `vX.Y.Z` without a `## X.Y.Z` section.

## 0.4.1

- Two tools can no longer be saved with the same number on a machine that was renamed in SolidCraft
  (#38). The Vault compared the machines' names, and SolidCraft then refused to open the library. It
  now goes by the machine's hidden id, as SolidCraft Routing does, when a tool is added, edited,
  copied or imported, and in what `check` warns about.
- A new tool database has a hidden id from the start (#38): one made with `init` or **New**, or
  brought in with **Open…**. A machine that uses it keeps it when the file is renamed.

## 0.4.0

- The command line's default file is `./solidcraft-tools.json`, and `init` with no file makes it
  (#41). When only `./carvepath-tools.json`, the Carvepath plugins' old default, is there, every
  command uses that one, edits included, so your database is never left behind for a new empty one.
- The Vault now describes itself as the manager of SolidCraft Routing's files (#39). Carvepath is
  deprecated, and SolidCraft's ROUTING tab took over its format and checks. The README, `--help`,
  the web page and the messages name SolidCraft Routing, and say what it does:
  - a tool with no cutting data stops its G-code export;
  - a job's materials come from the material database, not a tool library's own list;
  - a library with two tools on one number on a machine won't open.

## 0.3.0

- A fresh starter set shows no warnings (#35). A material without cutting data, or missing from a tool
  database's Carvepath list, is no longer called something to fix; the material list still shows
  "no cutting data" beside it.
- Every id the Vault makes is a random GUID (#30), never made from the tool's or material's name.
  SolidCraft and the Vault add to the same files, and could give two different records one id.
  `add` and `copy` now print the name with the id: `added 6 mm upcut (1jjd15ax…)`.
  The starters have fixed GUIDs, the same ones SolidCraft ships. Ids in files you already have are
  left as they are.
- The tool editor lists the machines a tool is used on, each with its number, and shows the cutting
  data for one of them at a time (#25). Machines and materials are picked from your libraries and
  linked by id. A name that is none of yours is marked, and kept. Saving a tool sends back every row
  and number you didn't edit as it was; a tool number used to lose its machine's id.
- **Machines** in the web UI (#24): a list with search and a spindle or laser filter, and an editor for
  what the machine has, its limits, its G-code output, and its spindle and laser settings. It lists
  the tools on each machine. A machine name in a tool database that finds no machine, as the old
  starter set's "My router" does, is shown and can be linked to one. Machines files are imported by
  SolidCraft's rule and exported.
- The web UI has three equal sections, **Tools**, **Machines** and **Materials**, on a rail at the left
  (#23). The tool database picker is in Tools, with its groups and its Carvepath material list. Materials
  have a list with search and a category filter, a full editor, and a table of every tool's cutting
  data for the material that opens the tool. The gear menu is gone. The page works by keyboard and in
  a narrow window, where the list used to disappear.
- An empty folder offers SolidCraft's starter tools, machines and materials in one step (#27).
- Serving SolidCraft's data folder, or its `tool-libraries` folder, now finds the `materials.json` and
  `machines.json` SolidCraft keeps there.
- The Vault manages machines (#22): `camcarve-vault machine list`, `add`, `edit`, `copy`, `delete`
  and `restore-starters` read and write SolidCraft's `machines.json` with every setting it keeps. A
  machine has a hidden id that never changes, so renaming one keeps its tools' cutting data and
  numbers; those that go by the old name alone are linked first. Deleting one names the tools that
  have data for it. The web UI no longer takes `machines.json` for a broken tool database.
- The starters are SolidCraft's own files (#27), so both give a new user the same materials and
  tools. `init` and a new database now make SolidCraft's 14 tools, with a thread mill and with data
  for XPS foam and G10 / FR4, in place of Carvepath's 13. The bits are on Generic GRBL router and the
  laser on xTool D1 Pro, linked by id, where both were on "My router". A database you already have
  isn't changed, and Carvepath reads the new set.
- A tool added without a number takes its next free one on the machine its cutting data is for, or
  on the one that tools of its sort are numbered on, when the database has several machines.
- tooldb is now **CAMCarve Vault**, since it manages more than tools (#21). The command is
  `camcarve-vault` and the web UI's is `camcarve-vault-ui`; the wasm component and the release
  archives are named the same way. Scripts that call `tooldb` or `tooldb-ui` must call the new
  names. Your files keep their names: `carvepath-tools.json` and `materials.json`.
- Cutting rows and tool numbers link to their material and machine by id, as SolidCraft now writes
  them (`material_id`, `machine_id`; #17). The coherence report, `camcarve-vault check` and a material's
  removal count a row with an id as that material's whatever its name, so a material renamed in
  SolidCraft no longer turns its rows into orphans. Saving an edited database links rows and
  numbers by name to the folder's `materials.json` and `machines.json` (or the data folder's, for
  SolidCraft's `tool-libraries` folder), and brings renamed labels up to date.
- A copied database no longer keeps the hidden id SolidCraft gave the original (#18): an export
  carries none, and a file the page's **Open…** joins to the folder gives up an id another
  database of the folder already has. SolidCraft gives a database with no id a fresh one the next
  time it opens it. Picking the folder's own database again opens it whatever ids the two carry.

## 0.2.0

- Parity re-checked against Carvepath 0.5.0's engine, and the docs corrected to what it ships:
  the starter set — bits and laser — is byte for byte what the engine's own `starter()` writes
  (Carvepath's starter has carried its laser since 0.3.0), the schema mirrors its `library.rs`
  field for field, the Use section matches the CLI down to copy's `--machine`, and the Guarantees
  tell the truth about laser rows and about the material database.
- The starter set carries the laser group Carvepath's own starter has carried since 0.3.0:
  `tooldb init` and the page's new database make a starter with the router bits and the laser
  alike — the xTool D1 Pro 10 W at T90, its rows carrying power, passes and air assist — so a
  new database starts from Carvepath's lasers instead of adding them by hand.
- Tool numbers run 1 to 9999, the range the host's engine takes: the old 1–40 cap was Carvepath's
  panel range, stricter than the host's — the engine's own laser tool carries T90. `add`, `edit`
  and the page's number editor take the host's whole range and refuse what falls outside it (0 and
  anything above 9999), and the next-free-number search covers it too: a copy in a library whose
  numbers run to 40 takes 41.
- Materials management: a folder may hold `materials.json` beside its tool databases — the material
  database SolidCraft's routing keeps per user, with categories, other names, sheet thicknesses,
  notes, hazard warnings, the laser answer, and what each material cuts like. The CLI manages it
  (`tooldb material list/add/edit/copy/delete/restore-starters`, `--materials FILE`; a new file is
  made with the starter set, never empty), and the web UI's Materials manager edits it under the
  same unsaved-changes guards and ETag/409 discipline as the tool editor, with the open database's
  own material list below it. Removing a material in the manager takes its cutting rows and
  name-list entries with it in every tool database of the folder, and says how many went where.
  `tooldb check` reads the folder's material database when there is one and reports where the files
  disagree: cutting rows no database material answers, materials no tool holds cutting data for,
  and each database's material list against the database's entries. What Carvepath reads keeps
  its shape — the library's name list and cutting rows remain its interface; the material
  database is SolidCraft's, managed beside the tool databases.
- Laser tools: `laser` is the eighth kind, and a cutting row carries `power_pct`, `passes` and
  `air_assist` as Carvepath 0.3.0 and later write them. The web UI offers Laser as a kind, and
  its Save carries back the fields its form does not show — a laser's power, passes and air
  assist, and anything a newer version adds — so a laser no longer saves as an end mill. A
  laser's geometry needs no flutes, as Carvepath's check says.
- The editing surface carries the laser fields: `add` and `edit`'s `--cutting` takes a laser row's
  power, passes and air assist as three more fields after the router's, and `show` lists a laser
  row's speed, power, passes and air assist under the same `cutting data:` heading a cutter gets.
  The web UI's cutting form shows those fields for a laser tool and lets a laser have no flutes;
  a field the tool's kind hides keeps the file's number instead of being asked of the user. A row
  is now refused by the rules the engine applies to its kind: a laser row needs only its speed
  above 0 and its power above 0 and at most 100, where a router row still needs its speed, feed
  and pass depth.
- A laser's row takes the figures Carvepath gives a new laser's where a field was left empty:
  full power, one pass. A laser's speed has no such figure: a row left without its speed is
  refused, on the command line and over HTTP alike — the router's default feed is three to five
  times a laser's speed. Passes run from 1 to 100 in Carvepath's tool commands: a row newly given
  more is refused, one already in the file stays and earns a warning from `check`. The command
  line refuses a laser's power, passes and air assist on a cutter's row; the page keeps them when
  a laser becomes a cutter, so switching back restores them, and `edit --kind` on a laser says
  the rows kept its router numbers to check.
- A database file's numbers now survive a parse and a save unchanged: `serde_json` gained the
  `float_roundtrip` feature, which SolidCraft's own workspace already enables. Without it a
  number SolidCraft writes as `9.524999999999999` (0.375 in × 25.4 mm) parsed back one ULP off —
  as `9.525` — and a save that changed nothing in the database could still change the file's
  bytes.

## 0.1.4

- The source is formatted with rustfmt in SolidCraft's settings, and CI checks it. tooldb works
  exactly as in 0.1.3.

## 0.1.3

- Import Vectric tool databases (`.vtdb`, VCarve and Aspire 11 and later): **Open…** in the web
  UI converts one into a new database, and `tooldb import FILE TOOLS.vtdb [--machine M]` merges
  one in. Groups, names, geometry, cutting data and tool numbers come over, converted to
  Carvepath's units; form tools and diamond drags are left out and listed.
- The web UI's ⚙ Setup is a menu of managers, each its own dialog: Tool groups, and the new
  Materials, which adds a material or removes one with every tool's cutting data for it (the
  tools stay). The API has `material/add` and `material/delete`.

## 0.1.2

- The starter set has its own speeds and feeds for each tool and material, following Carvepath:
  from the bit makers' charts (Amana, Freud, SpeTool) scaled to a hobby router with a 1.5 kW spindle,
  instead of 18,000 rpm for everything. Drills run at 8,000 rpm; acrylic and aluminium are cut
  slower and shallower. `tooldb init` makes a database with them; existing files keep theirs.

## 0.1.1

- The starter set's 1/16 in tapered ball nose steps over 0.12, following Carvepath: a tapered
  ball nose's stepover is now a fraction of its ball tip's diameter, not of the taper's wide end
  (Carvepath 0.2.5 and later). The README, the web UI's Stepover heading and the format notes
  say so.

## 0.1.0

The first release.

- `tooldb`, a command line for Carvepath tool databases: `init`, `list`, `show`, `add`, `edit`,
  `delete`, `copy`, `import`, `export` and `check`. Native, and as a WASI component.
- `tooldb-ui`, a local web app for a folder of databases: open, create, rename and delete
  databases; add, edit, duplicate and delete tools; manage groups.
- Files are interchangeable with Carvepath's: same format, same ids, the same starter set byte
  for byte. Every write runs Carvepath's own checks first, and is atomic.
- Stricter than Carvepath about what it makes: no impossible geometry, no stepover outside
  (0, 1], no two tools under one name or one number on a machine. `check` lists such problems
  in existing files as warnings.
- Fields a newer Carvepath adds are kept when tooldb saves.
- The web UI answers only its own page, and refuses a save from a page whose copy is out of date.
