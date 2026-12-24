//! The web API, driven over real sockets against a real folder: start the server on port 0,
//! then exercise every endpoint the UI uses.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

static COUNTER: AtomicU32 = AtomicU32::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("vault-srv-{}-{tag}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    dir
}

/// Start the server on an ephemeral port; returns its port. The thread lives for the test run.
fn start(dir: PathBuf) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    std::thread::spawn(move || camcarve_vault::server::serve(listener, dir));
    port
}

/// Standard base64, as the page's `btoa` writes it.
fn base64(bytes: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = chunk.iter().enumerate().fold(0u32, |n, (i, b)| n | (u32::from(*b) << (16 - 8 * i)));
        for i in 0..4 {
            out.push(if i <= chunk.len() { A[(n >> (18 - 6 * i)) as usize & 63] as char } else { '=' });
        }
    }
    out
}

fn req(port: u16, method: &str, path: &str, body: Option<&str>) -> (u16, String) {
    use std::net::TcpStream;
    let mut s = TcpStream::connect(("127.0.0.1", port)).expect("connect");
    let mut msg = format!("{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n");
    match body {
        Some(b) => msg += &format!("Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{b}", b.len()),
        None => msg += "\r\n",
    }
    s.write_all(msg.as_bytes()).expect("write");
    let mut out = String::new();
    s.read_to_string(&mut out).expect("read");
    let (head, body) = out.split_once("\r\n\r\n").unwrap_or((&out, ""));
    let status = head.split_whitespace().nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);
    (status, body.to_string())
}

fn get_json(port: u16, path: &str) -> serde_json::Value {
    let (status, body) = req(port, "GET", path, None);
    assert_eq!(status, 200, "{path}: {body}");
    serde_json::from_str(&body).expect("json")
}

#[test]
fn the_whole_ui_flow_over_http() {
    let dir = temp_dir("flow");
    let port = start(dir.clone());

    // The folder starts empty.
    let dbs = get_json(port, "/api/dbs");
    assert_eq!(dbs["dbs"].as_array().expect("array").len(), 0);

    // Create a starter database.
    let (status, body) = req(port, "POST", "/api/new", Some(r#"{"name":"shop","starter":true}"#));
    assert_eq!(status, 200, "{body}");
    let dbs = get_json(port, "/api/dbs");
    assert_eq!(dbs["dbs"][0]["name"], "shop.json");
    assert_eq!(dbs["dbs"][0]["tools"], 14);

    // A duplicate name is refused.
    let (status, body) = req(port, "POST", "/api/new", Some(r#"{"name":"shop.json"}"#));
    assert_eq!(status, 400);
    assert!(body.contains("already exists"), "{body}");

    // The library loads and is the starter set.
    let lib = get_json(port, "/api/db/shop");
    assert_eq!(lib["version"], 1);
    assert_eq!(lib["groups"].as_array().expect("groups").len(), 8);

    // Add a tool; it auto-numbers to 14 on the router its data is for.
    let (status, body) = req(
        port,
        "POST",
        "/api/db/shop/add",
        Some(
            r#"{"name":"6 mm upcut","group":"End Mills","diameter":6.0,"flutes":2,
                 "cutting":[{"material":"MDF","machine":"Generic GRBL router","pass_depth":1.2,"stepover":0.4,
                             "rpm":18000.0,"feed":2400.0,"plunge_feed":700.0}]}"#,
        ),
    );
    assert_eq!(status, 200, "{body}");
    let added: serde_json::Value = serde_json::from_str(&body).expect("json");
    let id = added["id"].as_str().expect("id").to_string();
    assert!(camcarve_vault::ids::is_guid(&id), "{id}");
    let lib = get_json(port, "/api/db/shop");
    assert_eq!(lib["groups"][0]["tools"].as_array().expect("tools").len(), 4);

    // Edit: rename, move to a new group, change the diameter. Numbers are not given, so the
    // auto-assigned one survives (merge semantics — only `replace_numbers` swaps the whole set).
    let (status, body) = req(
        port,
        "PUT",
        "/api/db/shop/tool",
        Some(&format!(r#"{{"id":"{id}","spec":{{"name":"6 mm upcut 2FL","group":"My mills","diameter":6.0}}}}"#)),
    );
    assert_eq!(status, 200, "{body}");
    let lib = get_json(port, "/api/db/shop");
    let all: Vec<String> = lib["groups"]
        .as_array()
        .expect("groups")
        .iter()
        .flat_map(|g| g["tools"].as_array().expect("t").iter())
        .map(|t| t["name"].as_str().expect("name").to_string())
        .collect();
    assert!(all.contains(&"6 mm upcut 2FL".to_string()));
    let my_mills = lib["groups"].as_array().expect("groups").iter().find(|g| g["name"] == "My mills").expect("new group");
    assert_eq!(my_mills["tools"].as_array().expect("tools")[0]["id"], id.as_str());

    // A refused edit (zero diameter) leaves the file untouched.
    let (status, body) = req(port, "PUT", "/api/db/shop/tool", Some(&format!(r#"{{"id":"{id}","spec":{{"diameter":0}}}}"#)));
    assert_eq!(status, 400);
    assert!(body.contains("diameter"), "{body}");
    let lib = get_json(port, "/api/db/shop");
    let t = find_tool(&lib, &id);
    assert_eq!(t["geometry"]["diameter"], 6.0, "the refused edit changed nothing");

    // 41, once above the old Carvepath cap, is a number the tool may newly take, and so is the
    // top of the host's range; a number above 9999 is refused, not saved invisible.
    let (status, body) = req(
        port,
        "PUT",
        "/api/db/shop/tool",
        Some(&format!(r#"{{"id":"{id}","spec":{{"numbers":[{{"machine":"Generic GRBL router","number":9999}}],"replace_numbers":true}}}}"#)),
    );
    assert_eq!(status, 200, "{body}");
    let (status, body) = req(
        port,
        "PUT",
        "/api/db/shop/tool",
        Some(&format!(r#"{{"id":"{id}","spec":{{"numbers":[{{"machine":"Generic GRBL router","number":10000}}],"replace_numbers":true}}}}"#)),
    );
    assert_eq!(status, 400);
    assert!(body.contains("1 to 9999"), "{body}");
    let lib = get_json(port, "/api/db/shop");
    let t = find_tool(&lib, &id);
    assert_eq!(t["numbers"].as_array().expect("numbers").len(), 1, "the refused edit changed nothing");

    // Duplicate into the tool's group, then delete the copy.
    let (status, body) =
        req(port, "POST", "/api/db/shop/duplicate", Some(&format!(r#"{{"id":"{id}","name":"6 mm upcut spare","group":"My mills"}}"#)));
    assert_eq!(status, 200, "{body}");
    let dup: serde_json::Value = serde_json::from_str(&body).expect("json");
    let spare = dup["id"].as_str().expect("id").to_string();
    assert!(camcarve_vault::ids::is_guid(&spare) && spare != id, "{spare}");
    let lib = get_json(port, "/api/db/shop");
    let my_mills = lib["groups"].as_array().expect("groups").iter().find(|g| g["name"] == "My mills").expect("group");
    assert!(my_mills["tools"].as_array().expect("tools").iter().any(|t| t["id"] == spare.as_str()), "the copy stays in the tool's group");
    let (status, _) = req(port, "POST", "/api/db/shop/delete", Some(&format!(r#"{{"id":"{spare}"}}"#)));
    assert_eq!(status, 200);
    let lib = get_json(port, "/api/db/shop");
    assert!(find_tool(&lib, &spare).is_null());

    // Group manager: an empty group can be added, a duplicate (in any case) refused, and the
    // empty group removed again.
    let (status, body) = req(port, "POST", "/api/db/shop/group/add", Some(r#"{"name":"Spares"}"#));
    assert_eq!(status, 200, "{body}");
    let lib = get_json(port, "/api/db/shop");
    let spares = lib["groups"].as_array().expect("groups").iter().find(|g| g["name"] == "Spares").expect("the new group");
    assert_eq!(spares["tools"].as_array().expect("tools").len(), 0, "a new group is empty");
    let (status, body) = req(port, "POST", "/api/db/shop/group/add", Some(r#"{"name":"spares"}"#));
    assert_eq!(status, 400);
    assert!(body.contains("already"), "{body}");
    let (status, body) = req(port, "POST", "/api/db/shop/group/delete", Some(r#"{"name":"Spares"}"#));
    assert_eq!(status, 200, "{body}");
    let lib = get_json(port, "/api/db/shop");
    assert!(!lib["groups"].as_array().expect("groups").iter().any(|g| g["name"] == "Spares"));

    // Removing a group that holds tools moves them to Ungrouped; the cutters survive.
    let (status, body) = req(port, "POST", "/api/db/shop/group/delete", Some(r#"{"name":"My mills"}"#));
    assert_eq!(status, 200, "{body}");
    let lib = get_json(port, "/api/db/shop");
    let groups = lib["groups"].as_array().expect("groups");
    assert!(!groups.iter().any(|g| g["name"] == "My mills"));
    let ungrouped = groups.iter().find(|g| g["name"] == "Ungrouped").expect("Ungrouped");
    assert!(ungrouped["tools"].as_array().expect("tools").iter().any(|t| t["id"] == id.as_str()), "the moved tool is safe in Ungrouped");

    // Material manager: add one, refuse a duplicate, and remove one in use, which takes its
    // cutting data with it but leaves the tools.
    let (status, body) = req(port, "POST", "/api/db/shop/material/add", Some(r#"{"name":"Corian"}"#));
    assert_eq!(status, 200, "{body}");
    let lib = get_json(port, "/api/db/shop");
    assert!(lib["materials"].as_array().expect("materials").iter().any(|m| m == "Corian"));
    let (status, body) = req(port, "POST", "/api/db/shop/material/add", Some(r#"{"name":"corian"}"#));
    assert_eq!(status, 400);
    assert!(body.contains("already"), "{body}");
    let (status, body) = req(port, "POST", "/api/db/shop/material/delete", Some(r#"{"name":"MDF"}"#));
    assert_eq!(status, 200, "{body}");
    let removed: serde_json::Value = serde_json::from_str(&body).expect("json");
    assert!(removed["rows"].as_u64().expect("rows") > 0, "{body}");
    let lib = get_json(port, "/api/db/shop");
    assert!(!lib["materials"].as_array().expect("materials").iter().any(|m| m == "MDF"));
    assert_eq!(find_tool(&lib, &id)["cutting"].as_array().expect("cutting").len(), 0);
    let (status, _) = req(port, "POST", "/api/db/shop/material/delete", Some(r#"{"name":"MDF"}"#));
    assert_eq!(status, 400, "already gone");

    // Delete the tool and the database itself.
    let (status, _) = req(port, "POST", "/api/db/shop/delete", Some(&format!(r#"{{"id":"{id}"}}"#)));
    assert_eq!(status, 200);
    let (status, _) = req(port, "DELETE", "/api/db/shop", None);
    assert_eq!(status, 200);
    let dbs = get_json(port, "/api/dbs");
    assert_eq!(dbs["dbs"].as_array().expect("array").len(), 0);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_ui_page_and_path_traps() {
    let dir = temp_dir("traps");
    let port = start(dir.clone());

    // The app itself.
    let (status, body) = req(port, "GET", "/", None);
    assert_eq!(status, 200);
    assert!(body.contains("<title>CAMCarve Vault"), "serves the UI");

    // Path escapes and junk names are refused, not followed.
    let (status, body) = req(port, "GET", "/api/db/..", None);
    assert_eq!(status, 400, "{body}");
    let (status, _) = req(port, "GET", "/api/db/nope", None);
    assert_eq!(status, 400);
    let (status, _) = req(port, "GET", "/api/whatever", None);
    assert_eq!(status, 404);

    // A non-JSON file in the folder is listed as broken, not fatal.
    std::fs::write(dir.join("junk.json"), "{ not json").expect("write");
    let dbs = get_json(port, "/api/dbs");
    let junk = dbs["dbs"].as_array().expect("array").iter().find(|d| d["name"] == "junk.json").expect("listed");
    assert_eq!(junk["ok"], false);

    let _ = std::fs::remove_dir_all(&dir);
}

/// A database SolidCraft gave a hidden id (#18): a copy joining the folder under another name
/// gives up the id the folder's database already has, and a file with an id nothing here has
/// keeps it. Re-picking the folder's own database with its id stripped still opens it.
#[test]
fn a_copy_joining_the_folder_gives_up_a_hidden_id_already_here() {
    let dir = temp_dir("hidden-id");
    let port = start(dir.clone());
    let lib = |id: &str, tool: &str| {
        format!(
            r#"{{"id":"{id}","version":1,"materials":[],"machines":[],"groups":[{{"name":"Ungrouped","tools":[{{"id":"bit","name":"{tool}","notes":"","geometry":{{"kind":"end_mill","diameter":6.0,"angle_deg":90.0,"tip_diameter":0.0,"tip_radius":0.0,"corner_radius":0.0,"flutes":2,"flute_length":10.0}},"cutting":[],"numbers":[]}}]}}]}}"#
        )
    };
    std::fs::write(dir.join("shop.json"), lib("AAAA", "6 mm flat")).expect("the folder's database");
    let pick = |name: &str, content: String| {
        let (status, body) = req(port, "POST", "/api/import", Some(&serde_json::json!({ "name": name, "content": content }).to_string()));
        assert_eq!(status, 200, "{body}");
        serde_json::from_str::<serde_json::Value>(&body).expect("json")
    };
    let id_of = |file: &str| {
        let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(dir.join(file)).expect("read")).expect("json");
        v.get("id").and_then(|i| i.as_str()).map(str::to_string)
    };
    // A copy of it, edited, under another name: it joins with an id of its own.
    assert_eq!(pick("copy", lib("AAAA", "3 mm ball"))["name"], "copy.json");
    let copy = id_of("copy.json").expect("an id");
    assert!(camcarve_vault::ids::is_guid(&copy), "two files with one id would be one database: {copy}");
    assert_eq!(id_of("shop.json").as_deref(), Some("AAAA"), "the folder's keeps its own");
    // A database from elsewhere with an id nothing here has keeps it.
    assert_eq!(pick("other", lib("BBBB", "1 mm engraver"))["name"], "other.json");
    assert_eq!(id_of("other.json").as_deref(), Some("BBBB"));
    // The folder's own database picked again, without its id (as Carvepath writes it): opened.
    let r = pick("shop", lib("AAAA", "6 mm flat").replacen(r#""id":"AAAA","#, "", 1));
    assert_eq!((r["name"].as_str(), r["imported"].as_bool()), (Some("shop.json"), Some(false)));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_file_picker_import_flow() {
    let dir = temp_dir("import");
    let port = start(dir.clone());

    let picked = r#"{"version":1,"materials":[],"machines":[],"groups":[{"name":"Ungrouped","tools":[{"id":"bit","name":"6 mm flat","notes":"","geometry":{"kind":"end_mill","diameter":6.0,"angle_deg":90.0,"tip_diameter":0.0,"tip_radius":0.0,"corner_radius":0.0,"flutes":2,"flute_length":10.0},"cutting":[],"numbers":[]}]}]}"#;
    let pick_req = serde_json::json!({ "name": "picked", "content": picked }).to_string();

    // A valid database file picked from anywhere joins the folder.
    let (status, body) = req(port, "POST", "/api/import", Some(&pick_req));
    assert_eq!(status, 200, "{body}");
    let r: serde_json::Value = serde_json::from_str(&body).expect("json");
    assert_eq!(r["name"], "picked.json");
    assert_eq!(r["imported"], true);

    // Picking the same library again simply opens it — no copy is made.
    let (status, body) = req(port, "POST", "/api/import", Some(&pick_req));
    assert_eq!(status, 200, "{body}");
    let r: serde_json::Value = serde_json::from_str(&body).expect("json");
    assert_eq!(r["name"], "picked.json");
    assert_eq!(r["imported"], false);
    assert!(!dir.join("picked-2.json").exists(), "re-picking does not duplicate");

    // A different library under the same name joins under the next free number.
    let other = picked.replace("6 mm flat", "3 mm ball");
    let other_req = serde_json::json!({ "name": "picked", "content": other }).to_string();
    let (status, body) = req(port, "POST", "/api/import", Some(&other_req));
    assert_eq!(status, 200, "{body}");
    let r: serde_json::Value = serde_json::from_str(&body).expect("json");
    assert_eq!(r["name"], "picked-2.json");
    assert_eq!(r["imported"], true);
    assert!(dir.join("picked.json").exists() && dir.join("picked-2.json").exists(), "both libraries survive");

    // A file that is not a tool database is refused, and nothing is written.
    let (status, _) = req(port, "POST", "/api/import", Some(&serde_json::json!({ "name": "junk", "content": "{ not json" }).to_string()));
    assert_eq!(status, 400);
    assert!(!dir.join("junk.json").exists());

    // A Vectric .vtdb comes as base64 and becomes a new database, with notes on what was left out.
    let vtdb = include_bytes!("data/vectric-sample.vtdb");
    let v_req = serde_json::json!({ "name": "vectric", "vtdb": base64(vtdb) }).to_string();
    let (status, body) = req(port, "POST", "/api/import", Some(&v_req));
    assert_eq!(status, 200, "{body}");
    let r: serde_json::Value = serde_json::from_str(&body).expect("json");
    assert_eq!(r["name"], "vectric.json");
    assert_eq!(r["tools"], 7);
    assert!(r["notes"][0].as_str().expect("note").contains("form tool"), "{body}");
    let lib = get_json(port, "/api/db/vectric");
    assert_eq!(lib["machines"][0], "Test Router");
    let (status, _) = req(port, "POST", "/api/import", Some(&serde_json::json!({ "name": "bad", "vtdb": "!!" }).to_string()));
    assert_eq!(status, 400);
    assert!(!dir.join("bad.json").exists());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_pencil_rename_flow() {
    let dir = temp_dir("rename");
    let port = start(dir.clone());

    let (status, body) = req(port, "POST", "/api/new", Some(r#"{"name":"oldname","starter":true}"#));
    assert_eq!(status, 200, "{body}");

    // The rename hands back the new file name; the library follows it, the old one is gone.
    let (status, body) = req(port, "POST", "/api/db/oldname.json/rename", Some(r#"{"name":"newname"}"#));
    assert_eq!(status, 200, "{body}");
    let r: serde_json::Value = serde_json::from_str(&body).expect("json");
    assert_eq!(r["name"], "newname.json");
    let (status, body) = req(port, "GET", "/api/db/newname.json", None);
    assert_eq!(status, 200, "{body}");
    let (status, _) = req(port, "GET", "/api/db/oldname.json", None);
    assert_eq!(status, 400);
    assert!(dir.join("newname.json").exists() && !dir.join("oldname.json").exists());

    // Renaming onto itself is a harmless no-op.
    let (status, body) = req(port, "POST", "/api/db/newname.json/rename", Some(r#"{"name":"newname"}"#));
    assert_eq!(status, 200, "{body}");

    // A clash with a different database is refused; nothing is clobbered.
    let (status, _) = req(port, "POST", "/api/new", Some(r#"{"name":"other"}"#));
    assert_eq!(status, 200);
    let (status, body) = req(port, "POST", "/api/db/newname.json/rename", Some(r#"{"name":"other"}"#));
    assert_eq!(status, 400, "{body}");
    assert!(dir.join("newname.json").exists() && dir.join("other.json").exists());

    // A name that can't be a file name is refused, and so is renaming a database that isn't there.
    let (status, _) = req(port, "POST", "/api/db/newname.json/rename", Some(r#"{"name":"../escape"}"#));
    assert_eq!(status, 400);
    let (status, _) = req(port, "POST", "/api/db/ghost.json/rename", Some(r#"{"name":"whatever"}"#));
    assert_eq!(status, 400);

    let _ = std::fs::remove_dir_all(&dir);
}

/// A tool by its id or its name.
fn find_tool(lib: &serde_json::Value, key: &str) -> serde_json::Value {
    lib["groups"]
        .as_array()
        .expect("groups")
        .iter()
        .flat_map(|g| g["tools"].as_array().expect("tools").iter())
        .find(|t| t["id"] == key || t["name"] == key)
        .cloned()
        .unwrap_or(serde_json::Value::Null)
}
// ------------------------------------------------------- review fixes, Dec 2026 ----

/// A request written out in full, so a test can send any headers (or none).
fn raw(port: u16, request: &str) -> (u16, String, String) {
    use std::net::TcpStream;
    let mut s = TcpStream::connect(("127.0.0.1", port)).expect("connect");
    s.write_all(request.as_bytes()).expect("write");
    let mut out = String::new();
    let _ = s.read_to_string(&mut out);
    let (head, body) = out.split_once("\r\n\r\n").unwrap_or((&out, ""));
    let status = head.split_whitespace().nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);
    (status, head.to_string(), body.to_string())
}

fn post(port: u16, path: &str, headers: &str, body: &str) -> (u16, String, String) {
    raw(port, &format!("POST {path} HTTP/1.1\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()))
}

fn has_tool(port: u16, id: &str) -> bool {
    !find_tool(&get_json(port, "/api/db/shop"), id).is_null()
}

#[test]
fn other_web_pages_cannot_use_the_api() {
    let dir = temp_dir("csrf");
    let port = start(dir.clone());
    let (status, _) = req(port, "POST", "/api/new", Some(r#"{"name":"shop","starter":true}"#));
    assert_eq!(status, 200);
    let victim = r#"{"id":"1/4 in end mill"}"#;

    // What a cross-site form or no-cors fetch can send without a preflight: text/plain.
    let (status, _, body) =
        post(port, "/api/db/shop/delete", "Host: 127.0.0.1\r\nOrigin: https://evil.example\r\nContent-Type: text/plain\r\n", victim);
    assert_eq!(status, 403, "{body}");
    // Even with the right Content-Type, a foreign Origin is refused.
    let (status, _, _) =
        post(port, "/api/db/shop/delete", "Host: 127.0.0.1\r\nOrigin: https://evil.example\r\nContent-Type: application/json\r\n", victim);
    assert_eq!(status, 403);
    // No Origin, but not JSON either (a plain HTML form post).
    let (status, _, _) = post(port, "/api/db/shop/delete", "Host: 127.0.0.1\r\nContent-Type: text/plain\r\n", victim);
    assert_eq!(status, 403);
    // DNS rebinding: the page's own origin, but under the attacker's host name.
    let (status, _, _) = raw(port, "GET /api/db/shop HTTP/1.1\r\nHost: attacker.example\r\nConnection: close\r\n\r\n");
    assert_eq!(status, 403, "reads are refused too");
    let (status, _, _) = raw(port, "GET /api/db/shop HTTP/1.1\r\nConnection: close\r\n\r\n");
    assert_eq!(status, 403, "no Host at all");
    let (status, _, _) = raw(port, &format!("GET /api/db/shop HTTP/1.1\r\nHost: localhost:{}\r\nConnection: close\r\n\r\n", port.wrapping_add(1)));
    assert_eq!(status, 403, "another port's page");
    assert!(has_tool(port, "1/4 in end mill"), "nothing was deleted");

    // The page's own requests still work, by either name.
    for host in [format!("127.0.0.1:{port}"), format!("localhost:{port}")] {
        let (status, _, body) = post(
            port,
            "/api/db/shop/group/add",
            &format!("Host: {host}\r\nOrigin: http://{host}\r\nContent-Type: application/json; charset=utf-8\r\n"),
            &format!(r#"{{"name":"from {host}"}}"#),
        );
        assert_eq!(status, 200, "{host}: {body}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn oversized_and_malformed_requests_are_refused_and_the_server_lives() {
    let dir = temp_dir("limits");
    let port = start(dir.clone());
    let (status, _, _) =
        raw(port, "POST /api/new HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: 99999999999999\r\n\r\n");
    assert_eq!(status, 413);
    let (status, _, _) = raw(port, "POST /api/new HTTP/1.1\r\nHost: localhost\r\nContent-Length: lots\r\n\r\n");
    assert_eq!(status, 400);
    let long = format!("GET /{} HTTP/1.1\r\nHost: localhost\r\n\r\n", "a".repeat(20_000));
    let (status, _, _) = raw(port, &long);
    assert_eq!(status, 431);
    // Still serving.
    let dbs = get_json(port, "/api/dbs");
    assert!(dbs["dbs"].is_array());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_stale_page_cannot_overwrite_a_newer_file() {
    let dir = temp_dir("etag");
    let port = start(dir.clone());
    let (status, _) = req(port, "POST", "/api/new", Some(r#"{"name":"shop","starter":true}"#));
    assert_eq!(status, 200);
    let (status, head, _) = raw(port, "GET /api/db/shop HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n");
    assert_eq!(status, 200);
    let tag = head.lines().find_map(|l| l.strip_prefix("ETag: ")).expect("an ETag").to_string();

    // With the current version, a change goes through and the version moves on.
    let json = "Host: localhost\r\nContent-Type: application/json\r\n";
    let (status, _, body) = post(port, "/api/db/shop/group/add", &format!("{json}If-Match: {tag}\r\n"), r#"{"name":"A"}"#);
    assert_eq!(status, 200, "{body}");

    // Someone else (the CLI, another tab) writes the file meanwhile; the old version is refused.
    let before = std::fs::read_to_string(dir.join("shop.json")).expect("read");
    let (status, _, body) = post(port, "/api/db/shop/delete", &format!("{json}If-Match: {tag}\r\n"), r#"{"id":"1/4 in end mill"}"#);
    assert_eq!(status, 409, "{body}");
    assert!(body.contains("changed"), "{body}");
    assert_eq!(std::fs::read_to_string(dir.join("shop.json")).expect("read"), before, "nothing written");
    let (status, _, _) = raw(port, &format!("DELETE /api/db/shop HTTP/1.1\r\nHost: localhost\r\nIf-Match: {tag}\r\nConnection: close\r\n\r\n"));
    assert_eq!(status, 409, "the database itself isn't deleted from a stale page either");
    assert!(dir.join("shop.json").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn saves_leave_no_temporary_files_and_keep_permissions() {
    let dir = temp_dir("perm");
    let port = start(dir.clone());
    let (status, _) = req(port, "POST", "/api/new", Some(r#"{"name":"shop","starter":true}"#));
    assert_eq!(status, 200);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir.join("shop.json"), std::fs::Permissions::from_mode(0o600)).expect("chmod");
        let (status, _) = req(port, "POST", "/api/db/shop/group/add", Some(r#"{"name":"A"}"#));
        assert_eq!(status, 200);
        let mode = std::fs::metadata(dir.join("shop.json")).expect("meta").permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }
    let names: Vec<String> = std::fs::read_dir(&dir).expect("dir").map(|e| e.expect("e").file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(names, vec!["shop.json".to_string()]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The page's Save for a laser, as the fixed page sends it: the kind stays laser, and every row
/// carries back the fields the form has no input for — power, passes, air assist — unchanged,
/// with the tool's T90 as it was. (PR #4's review: blocker 1 and important 2.)
#[test]
fn the_page_saves_a_laser_without_losing_its_laser() {
    let dir = temp_dir("laser");
    std::fs::write(dir.join("shop.json"), include_str!("data/carvepath-laser.json")).expect("seed");
    let port = start(dir.clone());
    let spec = serde_json::json!({
        "name": "xTool D1 Pro 10 W laser", "group": "Lasers", "notes": "checked on scrap",
        "units": "mm", "clear_units": false, "kind": "laser",
        "diameter": 0.1, "angle_deg": 90.0, "tip_diameter": 0.0, "tip_radius": 0.0, "corner_radius": 0.0,
        "flutes": 1, "flute_length": 0.0,
        "cutting": [
            {"material": "Softwood", "machine": "Generic GRBL router", "pass_depth": 1.5, "stepover": 0.4, "rpm": 18000.0, "feed": 300.0, "plunge_feed": 300.0, "power_pct": 100.0, "passes": 2, "air_assist": true},
            {"material": "Hardwood", "machine": "Generic GRBL router", "pass_depth": 1.5, "stepover": 0.4, "rpm": 18000.0, "feed": 200.0, "plunge_feed": 300.0, "power_pct": 100.0, "passes": 3, "air_assist": true},
            {"material": "MDF", "machine": "Generic GRBL router", "pass_depth": 1.5, "stepover": 0.4, "rpm": 18000.0, "feed": 240.0, "plunge_feed": 300.0, "power_pct": 100.0, "passes": 3, "air_assist": true},
        ],
        "replace_cutting": true,
        "numbers": [{"machine": "Generic GRBL router", "number": 90}], "replace_numbers": true,
    });
    let (status, reply) = req(port, "PUT", "/api/db/shop/tool", Some(&format!(r#"{{"id":"xTool D1 Pro 10 W laser","spec":{spec}}}"#)));
    assert_eq!(status, 200, "{reply}");
    let lib = get_json(port, "/api/db/shop");
    let t = find_tool(&lib, "xTool D1 Pro 10 W laser");
    assert_eq!(t["geometry"]["kind"], "laser", "the kind survived: {t}");
    assert_eq!(t["numbers"], serde_json::json!([{"machine": "Generic GRBL router", "number": 90}]));
    for (i, passes) in [(0, 2), (1, 3), (2, 3)] {
        let row = &t["cutting"][i];
        assert_eq!(row["power_pct"], serde_json::json!(100.0), "row {i}");
        assert_eq!(row["passes"], serde_json::json!(passes), "row {i}");
        assert_eq!(row["air_assist"], serde_json::json!(true), "row {i}");
    }
    // 91, once above the old Carvepath cap, is a number the tool may newly take; a number above
    // the host's 9999 is still refused.
    let (status, reply) = req(
        port,
        "PUT",
        "/api/db/shop/tool",
        Some(r#"{"id":"xTool D1 Pro 10 W laser","spec":{"numbers":[{"machine":"xTool D1 Pro","number":91}],"replace_numbers":true}}"#),
    );
    assert_eq!(status, 200, "{reply}");
    let (status, reply) = req(
        port,
        "PUT",
        "/api/db/shop/tool",
        Some(r#"{"id":"xTool D1 Pro 10 W laser","spec":{"numbers":[{"machine":"xTool D1 Pro","number":10000}],"replace_numbers":true}}"#),
    );
    assert_eq!(status, 400);
    assert!(reply.contains("1 to 9999"), "{reply}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Every kind the format knows is a word the page's Kind box offers: a kind missing from
/// `KINDS` leaves the box on its first choice, and a save turns the tool into an end mill
/// (PR #4's blocker 1).
#[test]
fn the_page_offers_every_kind() {
    let html = include_str!("../ui/index.html");
    let kinds = html.split("const KINDS = [").nth(1).and_then(|s| s.split_once("];").map(|(k, _)| k)).expect("the KINDS list");
    for k in camcarve_vault::db::ToolKind::ALL {
        assert!(kinds.contains(&format!("\"{}\"", k.word())), "the page does not offer {}", k.word());
    }
}

#[test]
fn a_lasers_cutting_data_can_be_added_and_edited_over_http() {
    let dir = temp_dir("laser");
    let port = start(dir.clone());
    let (status, body) = req(port, "POST", "/api/new", Some(r#"{"name":"shop.json"}"#));
    assert_eq!(status, 200, "{body}");

    // A laser tool with a laser row: power, passes and air assist ride in the Cutting, and
    // the tool needs no flutes.
    let add = serde_json::json!({
        "name": "10 W laser", "kind": "laser", "diameter": 0.1, "flutes": 0,
        "cutting": [{ "material": "MDF", "machine": "My laser", "pass_depth": 1.5, "stepover": 0.4,
                      "rpm": 18000.0, "feed": 300.0, "plunge_feed": 300.0,
                      "power_pct": 100.0, "passes": 2, "air_assist": true }],
    });
    let (status, _, body) = post(port, "/api/db/shop/add", "Host: localhost\r\nContent-Type: application/json\r\n", &add.to_string());
    assert_eq!(status, 200, "{body}");

    // A row with rpm and plunge at 0 — which Carvepath's laser branch accepts — is accepted
    // too, where the router strictness would have refused it.
    let zeroed = serde_json::json!({
        "id": "10 W laser",
        "spec": { "cutting": [{ "material": "MDF", "machine": "My laser", "pass_depth": 0.0, "stepover": 0.4,
                                "rpm": 0.0, "feed": 240.0, "plunge_feed": 0.0,
                                "power_pct": 80.0, "passes": 3, "air_assist": false }], "replace_cutting": true },
    });
    let (status, body) = req(port, "PUT", "/api/db/shop/tool", Some(&zeroed.to_string()));
    assert_eq!(status, 200, "{body}");
    let lib = get_json(port, "/api/db/shop");
    let t = find_tool(&lib, "10 W laser");
    assert_eq!(t["cutting"][0]["power_pct"], 80.0);
    assert_eq!(t["cutting"][0]["passes"], 3);
    assert!(t["cutting"][0].get("air_assist").is_none(), "air assist off is omitted on save");

    // A row left without power or passes takes the figures Carvepath gives a new laser's:
    // full power, one pass. A row without its speed is still refused, and the file is
    // untouched by a refusal.
    let defaulting = serde_json::json!({
        "id": "10 W laser",
        "spec": { "cutting": [{ "material": "MDF", "machine": "My laser", "pass_depth": 1.5, "stepover": 0.4,
                                "rpm": 18000.0, "feed": 300.0, "plunge_feed": 300.0 }], "replace_cutting": true },
    });
    let (status, body) = req(port, "PUT", "/api/db/shop/tool", Some(&defaulting.to_string()));
    assert_eq!(status, 200, "{body}");
    let lib = get_json(port, "/api/db/shop");
    let t = find_tool(&lib, "10 W laser");
    assert_eq!(t["cutting"][0]["power_pct"], 100.0, "an empty power takes the host's 100%");
    assert_eq!(t["cutting"][0]["passes"], 1, "and empty passes the host's 1");

    let speedless = serde_json::json!({
        "id": "10 W laser",
        "spec": { "cutting": [{ "material": "MDF", "machine": "My laser", "pass_depth": 1.5, "stepover": 0.4,
                                "rpm": 18000.0, "feed": 0.0, "plunge_feed": 300.0,
                                "power_pct": 100.0, "passes": 2, "air_assist": false }], "replace_cutting": true },
    });
    let (status, body) = req(port, "PUT", "/api/db/shop/tool", Some(&speedless.to_string()));
    assert_eq!(status, 400, "{body}");
    assert!(body.contains("a laser needs a speed above 0"), "{body}");
    let lib = get_json(port, "/api/db/shop");
    assert_eq!(find_tool(&lib, "10 W laser")["cutting"][0]["power_pct"], 100.0, "the refused edit changed nothing");

    let _ = std::fs::remove_dir_all(&dir);
}

/// A laser row the body leaves without its speed is refused, not given the router's default
/// feed: the same rule the command line's `laser_figures` applies, on the HTTP side.
#[test]
fn a_laser_row_left_without_a_speed_is_refused_over_http() {
    let dir = temp_dir("laser-nospeed");
    std::fs::write(dir.join("shop.json"), include_str!("data/carvepath-laser.json")).expect("seed");
    let port = start(dir.clone());

    // An add: kind laser, a row with power and passes but no feed.
    let add = serde_json::json!({
        "name": "noseed", "kind": "laser", "diameter": 0.1,
        "cutting": [{ "material": "MDF", "power_pct": 50.0, "passes": 1 }],
    });
    let (status, body) = req(port, "POST", "/api/db/shop/add", Some(&add.to_string()));
    assert_eq!(status, 400, "{body}");
    assert!(body.contains("needs its speed"), "{body}");

    // An edit of the seeded laser: a row given without its speed.
    let edit = serde_json::json!({
        "id": "xTool D1 Pro 10 W laser",
        "spec": { "cutting": [{ "material": "MDF", "power_pct": 50.0, "passes": 1 }], "replace_cutting": true },
    });
    let (status, body) = req(port, "PUT", "/api/db/shop/tool", Some(&edit.to_string()));
    assert_eq!(status, 400, "{body}");
    assert!(body.contains("needs its speed"), "{body}");

    // Neither touched the database: the laser still holds its own rows, and nothing was added.
    let lib = get_json(port, "/api/db/shop");
    let t = find_tool(&lib, "xTool D1 Pro 10 W laser");
    assert_eq!(t["cutting"].as_array().expect("rows").len(), 3);
    assert!(!lib.to_string().contains("noseed"), "the refused add left nothing");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_lasers_power_and_passes_given_as_zero_are_refused_over_http() {
    let dir = temp_dir("laser-http-zero");
    let port = start(dir.clone());
    let (status, body) = req(port, "POST", "/api/new", Some(r#"{"name":"shop.json"}"#));
    assert_eq!(status, 200, "{body}");

    // A power the body gives as 0 is the user's own number: refused, not saved as the full
    // power a field left out takes. The page always sends numbers, so a 0 from it is typed,
    // and an entered value is never changed without approval.
    let zero_power = serde_json::json!({
        "name": "zero power", "kind": "laser", "diameter": 0.1, "flutes": 0,
        "cutting": [{ "material": "MDF", "machine": "M", "feed": 300.0, "power_pct": 0.0, "passes": 2 }],
    });
    let (status, body) = req(port, "POST", "/api/db/shop/add", Some(&zero_power.to_string()));
    assert_eq!(status, 400, "{body}");
    assert!(body.contains("power above 0"), "{body}");

    // Passes given as 0 likewise — the tool commands take 1 to 100.
    let zero_passes = serde_json::json!({
        "name": "zero passes", "kind": "laser", "diameter": 0.1, "flutes": 0,
        "cutting": [{ "material": "MDF", "machine": "M", "feed": 300.0, "power_pct": 80.0, "passes": 0 }],
    });
    let (status, body) = req(port, "POST", "/api/db/shop/add", Some(&zero_passes.to_string()));
    assert_eq!(status, 400, "{body}");
    assert!(body.contains("passes run from 1 to 100"), "{body}");

    // Neither refusal added anything.
    let lib = get_json(port, "/api/db/shop");
    assert!(find_tool(&lib, "zero power").is_null(), "{lib}");
    assert!(find_tool(&lib, "zero passes").is_null(), "{lib}");

    // Over an edit too — and the kind is the tool's when the spec does not give one: the row
    // saved back with a power the user typed as 0 is refused, and the file keeps its figures.
    let add = serde_json::json!({
        "name": "kept", "kind": "laser", "diameter": 0.1, "flutes": 0,
        "cutting": [{ "material": "MDF", "machine": "M", "feed": 300.0, "power_pct": 80.0, "passes": 3 }],
    });
    let (status, body) = req(port, "POST", "/api/db/shop/add", Some(&add.to_string()));
    assert_eq!(status, 200, "{body}");
    let zeroed = serde_json::json!({
        "id": "kept",
        "spec": { "cutting": [{ "material": "MDF", "machine": "M", "feed": 300.0, "power_pct": 0.0, "passes": 3 }], "replace_cutting": true },
    });
    let (status, body) = req(port, "PUT", "/api/db/shop/tool", Some(&zeroed.to_string()));
    assert_eq!(status, 400, "{body}");
    assert!(body.contains("power above 0"), "{body}");
    let lib = get_json(port, "/api/db/shop");
    let t = find_tool(&lib, "kept");
    assert_eq!(t["cutting"][0]["power_pct"], 80.0, "the refused edit changed nothing");
    assert_eq!(t["cutting"][0]["passes"], 3);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_cutter_keeps_the_passes_it_holds_from_its_laser_days_and_can_be_edited() {
    let dir = temp_dir("laser-cutter-passes");
    // A cutter whose rows hold more than 100 passes from its time as a laser — the page keeps
    // a laser's fields when a laser becomes a cutter, and its save does not go through the
    // command line's refusal of laser fields on a cutter.
    let shop = serde_json::json!({
        "version": 1, "materials": [], "machines": ["M"],
        "groups": [{
            "name": "G",
            "tools": [{
                "id": "old-laser", "name": "old laser",
                "geometry": {"kind": "end_mill", "diameter": 6.0, "angle_deg": 90.0, "flutes": 2},
                "cutting": [
                    {"material": "MDF", "machine": "M", "pass_depth": 1.5, "stepover": 0.4, "rpm": 18000.0, "feed": 1000.0, "plunge_feed": 300.0, "passes": 150},
                ],
                "numbers": [],
            }],
        }],
    });
    std::fs::write(dir.join("shop.json"), serde_json::to_string_pretty(&shop).expect("json")).expect("write");
    let port = start(dir.clone());

    // Changing the feed: the row is new, and a cutter's passes are not judged — the range is
    // the laser's. Before, the edit was refused for passes the page does not show for a cutter.
    let edited = serde_json::json!({
        "id": "old-laser",
        "spec": { "cutting": [{ "material": "MDF", "machine": "M", "pass_depth": 1.5, "stepover": 0.4,
                                "rpm": 18000.0, "feed": 1200.0, "plunge_feed": 300.0, "passes": 150 }], "replace_cutting": true },
    });
    let (status, body) = req(port, "PUT", "/api/db/shop/tool", Some(&edited.to_string()));
    assert_eq!(status, 200, "{body}");
    let lib = get_json(port, "/api/db/shop");
    let t = find_tool(&lib, "old-laser");
    assert_eq!(t["cutting"][0]["feed"], 1200.0);
    assert_eq!(t["cutting"][0]["passes"], 150, "the passes ride through, unjudged");

    let _ = std::fs::remove_dir_all(&dir);
}
// ------------------------------------------------------- materials, Dec 2026 ----

#[test]
fn the_materials_manager_over_http() {
    let dir = temp_dir("matsrv");
    let port = start(dir.clone());

    // No materials.json yet: the read says so, the create makes one with the starter set —
    // never empty.
    let (status, body) = req(port, "GET", "/api/materials", None);
    assert_eq!(status, 404, "{body}");
    let (status, body) = req(port, "POST", "/api/materials/create", Some("{}"));
    assert_eq!(status, 200, "{body}");
    let r: serde_json::Value = serde_json::from_str(&body).expect("json");
    assert!(r["materials"].as_u64().expect("n") >= 10, "a new database is never empty");
    // Creating again is refused: the file is there.
    let (status, body) = req(port, "POST", "/api/materials/create", Some("{}"));
    assert_eq!(status, 400);
    assert!(body.contains("already exists"), "{body}");

    // The database reads with an ETag, and it is not a tool database: the folder listing skips
    // it, and no tool database can be named materials.json.
    let (status, head, body) = raw(port, "GET /api/materials HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n");
    assert_eq!(status, 200);
    let tag = head.lines().find_map(|l| l.strip_prefix("ETag: ")).expect("an ETag").to_string();
    let db: serde_json::Value = serde_json::from_str(&body).expect("json");
    assert!(db["materials"].as_array().expect("materials").len() >= 10);
    let dbs = get_json(port, "/api/dbs");
    assert!(!dbs["dbs"].as_array().expect("array").iter().any(|d| d["name"] == "materials.json"), "it is not a tool database");
    let (status, body) = req(port, "POST", "/api/new", Some(r#"{"name":"materials"}"#));
    assert_eq!(status, 400);
    assert!(body.contains("material database"), "{body}");
    let (status, body) = req(port, "GET", "/api/db/materials", None);
    assert_eq!(status, 400, "{body}");

    // Add under the current version; the version moves on, and the stale one is refused.
    let json = "Host: localhost\r\nContent-Type: application/json\r\n";
    let add = serde_json::json!({ "spec": { "name": "Zelcore", "category": "foam", "thicknesses": [19.05] } }).to_string();
    let (status, _, body) = post(port, "/api/materials/add", &format!("{json}If-Match: {tag}\r\n"), &add);
    assert_eq!(status, 200, "{body}");
    let r: serde_json::Value = serde_json::from_str(&body).expect("json");
    let id = r["id"].as_str().expect("id").to_string();

    // The edit sent with the version from before the add: 409, and nothing written.
    let before = std::fs::read_to_string(dir.join("materials.json")).expect("read");
    let edit = serde_json::json!({ "id": id, "spec": { "name": "Zelcore HDU" } }).to_string();
    let put = |tag: &str, body: &str| {
        raw(
            port,
            &format!(
                "PUT /api/materials/material HTTP/1.1\r\n{json}Content-Length: {}\r\nIf-Match: {tag}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            ),
        )
    };
    let (status, _, body) = put(&tag, &edit);
    assert_eq!(status, 409, "{body}");
    assert!(body.contains("changed"), "{body}");
    assert_eq!(std::fs::read_to_string(dir.join("materials.json")).expect("read"), before, "nothing written");

    // With the version the page has now, the same edit goes through.
    let fetch_tag = |port: u16| {
        let (status, head, _) = raw(port, "GET /api/materials HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n");
        assert_eq!(status, 200);
        head.lines().find_map(|l| l.strip_prefix("ETag: ")).expect("an ETag").to_string()
    };
    let tag2 = fetch_tag(port);
    let (status, _, body) = put(&tag2, &edit);
    assert_eq!(status, 200, "{body}");
    let db: serde_json::Value = serde_json::from_str(&get_json(port, "/api/materials").to_string()).expect("json");
    assert!(db["materials"].as_array().expect("materials").iter().any(|m| m["name"] == "Zelcore HDU"));

    // Copy and delete — under the version the edit left behind.
    let tag3 = fetch_tag(port);
    let (status, _, body) = post(port, "/api/materials/copy", &format!("{json}If-Match: {tag3}\r\n"), r#"{"id":"Zelcore HDU"}"#);
    assert_eq!(status, 200, "{body}");
    let r: serde_json::Value = serde_json::from_str(&body).expect("json");
    let copy_id = r["id"].as_str().expect("id").to_string();
    let db: serde_json::Value = get_json(port, "/api/materials");
    assert!(db["materials"].as_array().expect("materials").iter().any(|m| m["id"] == copy_id));

    let _ = std::fs::remove_dir_all(&dir);
}

/// The page switches a laser to a cutter and saves the rows back as they are, laser fields
/// and all: switching back restores them, so the save goes through — the command line's
/// refusal of laser fields on a cutter does not reach the page, and must not break it.
#[test]
fn the_page_switches_a_laser_to_a_cutter_without_losing_its_rows() {
    let dir = temp_dir("laser-switch");
    std::fs::write(dir.join("shop.json"), include_str!("data/carvepath-laser.json")).expect("seed");
    let port = start(dir.clone());
    let spec = serde_json::json!({
        "kind": "end_mill",
        "cutting": [
            {"material": "Softwood", "machine": "Generic GRBL router", "pass_depth": 1.5, "stepover": 0.4, "rpm": 18000.0, "feed": 300.0, "plunge_feed": 300.0, "power_pct": 100.0, "passes": 2, "air_assist": true},
        ],
        "replace_cutting": true,
    });
    let (status, reply) = req(port, "PUT", "/api/db/shop/tool", Some(&format!(r#"{{"id":"xTool D1 Pro 10 W laser","spec":{spec}}}"#)));
    assert_eq!(status, 200, "{reply}");
    let lib = get_json(port, "/api/db/shop");
    let t = find_tool(&lib, "xTool D1 Pro 10 W laser");
    assert_eq!(t["geometry"]["kind"], "end_mill");
    assert_eq!(t["cutting"][0]["power_pct"], 100.0, "the laser fields rode through");
    assert_eq!(t["cutting"][0]["passes"], 2);
    assert_eq!(t["cutting"][0]["air_assist"], true);

    let _ = std::fs::remove_dir_all(&dir);
}
/// A folder with deliberate gaps: cutting rows naming a database material, its lender's other
/// name, a name no entry answers, and an empty one — plus name lists that disagree with the
/// database in both directions.
fn gapped_folder(dir: &std::path::Path) {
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
    std::fs::write(dir.join("shop.json"), serde_json::to_string_pretty(&shop).expect("json")).expect("write");
    let mats = serde_json::json!({
        "version": 1,
        "materials": [
            {"id": "mdf", "name": "MDF", "category": "wood"},
            {"id": "birch", "name": "Birch", "category": "wood", "other_names": ["Birch plywood"], "cuts_like": "mdf"},
            {"id": "ply", "name": "Plywood", "category": "wood"},
        ],
    });
    std::fs::write(dir.join("materials.json"), serde_json::to_string_pretty(&mats).expect("json")).expect("write");
}

#[test]
fn the_coherence_report_over_http() {
    let dir = temp_dir("matsrv-coherence");
    gapped_folder(&dir);
    let port = start(dir.clone());

    let rep = get_json(port, "/api/coherence");
    assert_eq!(rep["dbs"], 1);
    let usage = |id: &str| rep["usage"].as_array().expect("usage").iter().find(|u| u["id"] == id).expect("material").clone();
    // The lender's rows count for both: Birch serves its own row and MDF's.
    assert_eq!(usage("mdf")["rows"], 1, "{rep}");
    assert_eq!(usage("birch")["rows"], 2, "{rep}");
    assert_eq!(usage("ply")["rows"], 0);
    // The orphan row, named once.
    let orphans = rep["orphans"].as_array().expect("orphans");
    assert_eq!(orphans.len(), 1, "{rep}");
    assert_eq!(orphans[0]["material"], "Unobtainium");
    assert_eq!(orphans[0]["tool"], "bit");
    assert_eq!(rep["gaps"][0]["unknown"], serde_json::json!(["Unobtainium"]));
    // The warnings carry all of it, in the voice `check` speaks.
    let warnings = rep["warnings"].as_array().expect("warnings").iter().map(|w| w.as_str().expect("str").to_string()).collect::<Vec<_>>();
    assert!(warnings.iter().any(|w| w.contains("Unobtainium") && w.contains("no database material holds")), "{warnings:?}");
    assert!(warnings.iter().any(|w| w.contains("'Unobtainium' is in its material list")), "{warnings:?}");
    // A material without cutting data, or left out of Carvepath's list, is nothing to fix.
    assert!(!warnings.iter().any(|w| w.contains("Birch") || w.contains("Plywood")), "{warnings:?}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn removing_a_material_cascades_across_the_folder() {
    let dir = temp_dir("matcascade");
    gapped_folder(&dir);
    // A row the host counts as MDF though it is not spelled so — " mdf ", trimmed and
    // lowercased — goes with the delete, as the host's lookup counts it.
    let mut shop: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(dir.join("shop.json")).expect("read")).expect("json");
    shop["groups"][0]["tools"][0]["cutting"]
        .as_array_mut()
        .expect("cutting")
        .insert(
            1,
            serde_json::json!({"material": " mdf ", "machine": "M", "pass_depth": 1.0, "stepover": 0.4, "rpm": 18000.0, "feed": 2000.0, "plunge_feed": 600.0}),
        );
    std::fs::write(dir.join("shop.json"), serde_json::to_string_pretty(&shop).expect("json")).expect("write");
    let port = start(dir.clone());

    // Delete MDF under the current version: the reply says what went where.
    let (status, head, _) = raw(port, "GET /api/materials HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n");
    assert_eq!(status, 200);
    let tag = head.lines().find_map(|l| l.strip_prefix("ETag: ")).expect("an ETag").to_string();
    let json = "Host: localhost\r\nContent-Type: application/json\r\n";
    let (status, _, body) = post(port, "/api/materials/delete", &format!("{json}If-Match: {tag}\r\n"), r#"{"id":"mdf"}"#);
    assert_eq!(status, 200, "{body}");
    let r: serde_json::Value = serde_json::from_str(&body).expect("json");
    // Two rows went: the one named MDF and the one the host counts as MDF though spelled " mdf ".
    assert_eq!(r["rows"], 2, "{body}");
    assert_eq!(r["dbs"][0]["name"], "shop.json");
    assert_eq!(r["dbs"][0]["listed"], serde_json::json!(["MDF"]));
    assert_eq!(r["unlinked"], serde_json::json!(["Birch"]), "the lender no longer names one");

    // The tool database: both MDF rows and the list entry are gone; the lender's row stays.
    let shop: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(dir.join("shop.json")).expect("read")).expect("json");
    assert_eq!(shop["materials"], serde_json::json!(["Unobtainium"]), "MDF left the list; Birch was never on it");
    let rows: Vec<String> = shop["groups"][0]["tools"][0]["cutting"]
        .as_array()
        .expect("cutting")
        .iter()
        .map(|c| c["material"].as_str().expect("m").to_string())
        .collect();
    assert_eq!(rows, vec!["Birch plywood".to_string(), "Unobtainium".to_string(), "".to_string()]);

    // The material database: MDF is gone, and Birch no longer cuts like it.
    let db: serde_json::Value = get_json(port, "/api/materials");
    let all = db["materials"].as_array().expect("materials");
    assert!(!all.iter().any(|m| m["id"] == "mdf"));
    assert!(!all.iter().any(|m| m.get("cuts_like").is_some()), "{all:?}");

    // And a stale page cannot delete it afterwards.
    let (status, _, body) = post(port, "/api/materials/delete", &format!("{json}If-Match: {tag}\r\n"), r#"{"id":"mdf"}"#);
    assert_eq!(status, 409, "{body}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_delete_a_broken_database_would_stop_half_way_is_refused_with_nothing_changed() {
    let dir = temp_dir("matsrv-halfway");
    gapped_folder(&dir);
    // A second database with one row of feed 0 — nothing to do with the material, so the
    // cascade leaves it, and check refuses the database it sits in. The delete must prepare and
    // check every file before it writes the first, so the file in the way is named and the
    // folder is untouched.
    let bad = serde_json::json!({
        "version": 1,
        "materials": ["MDF"],
        "machines": ["M"],
        "groups": [{
            "name": "G",
            "tools": [{
                "id": "b1", "name": "bad bit",
                "geometry": {"kind": "end_mill", "diameter": 6.0, "angle_deg": 90.0, "flutes": 2},
                "cutting": [
                    {"material": "MDF", "machine": "M", "pass_depth": 1.0, "stepover": 0.4, "rpm": 18000.0, "feed": 2000.0, "plunge_feed": 600.0},
                    {"material": "", "machine": "M", "pass_depth": 1.0, "stepover": 0.4, "rpm": 18000.0, "feed": 0.0, "plunge_feed": 600.0},
                ],
                "numbers": [],
            }],
        }],
    });
    std::fs::write(dir.join("b.json"), serde_json::to_string_pretty(&bad).expect("json")).expect("write");
    let port = start(dir.clone());

    let (status, head, _) = raw(port, "GET /api/materials HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n");
    assert_eq!(status, 200);
    let tag = head.lines().find_map(|l| l.strip_prefix("ETag: ")).expect("an ETag").to_string();
    let json = "Host: localhost\r\nContent-Type: application/json\r\n";
    let (status, _, body) = post(port, "/api/materials/delete", &format!("{json}If-Match: {tag}\r\n"), r#"{"id":"mdf"}"#);
    // Refused, naming the file in the way — and nothing changed anywhere.
    assert_eq!(status, 400, "{body}");
    assert!(body.contains("b.json"), "{body}");
    let shop: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(dir.join("shop.json")).expect("read")).expect("json");
    assert_eq!(shop["groups"][0]["tools"][0]["cutting"].as_array().expect("cutting").len(), 4, "shop.json untouched");
    let mats = std::fs::read_to_string(dir.join("materials.json")).expect("read");
    assert!(mats.contains("MDF"), "materials.json untouched");
    let db: serde_json::Value = get_json(port, "/api/materials");
    assert!(db["materials"].as_array().expect("materials").iter().any(|m| m["id"] == "mdf"), "the material is still there");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_report_warns_of_nothing_when_the_folder_holds_no_tool_databases() {
    let dir = temp_dir("matsrv-nodbs");
    // A folder with materials.json and no tool database beside it — SolidCraft keeps its
    // materials.json beside the tool-libraries folder, not inside it. With nothing
    // to count the materials against, there is nothing to warn about.
    let mats = serde_json::json!({
        "version": 1,
        "materials": [
            {"id": "mdf", "name": "MDF", "category": "wood"},
            {"id": "ply", "name": "Plywood", "category": "wood"},
        ],
    });
    std::fs::write(dir.join("materials.json"), serde_json::to_string_pretty(&mats).expect("json")).expect("write");
    let port = start(dir.clone());

    let rep = get_json(port, "/api/coherence");
    assert_eq!(rep["dbs"], 0, "{rep}");
    assert_eq!(rep["warnings"], serde_json::json!([]), "{rep}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_machine_library_is_no_tool_database() {
    let dir = temp_dir("machines");
    std::fs::write(dir.join("machines.json"), camcarve_vault::starter::MACHINES).expect("write");
    let port = start(dir.clone());
    assert_eq!(get_json(port, "/api/dbs")["dbs"].as_array().expect("array").len(), 0);
    let (status, body) = req(port, "POST", "/api/new", Some(r#"{"name": "Machines", "starter": true}"#));
    assert!(status >= 400 && body.contains("machine library"), "{status} {body}");
    assert_eq!(std::fs::read_to_string(dir.join("machines.json")).expect("read"), camcarve_vault::starter::MACHINES);
    let _ = std::fs::remove_dir_all(dir);
}

/// SolidCraft keeps machines.json and materials.json above its `tool-libraries` folder: serving
/// that folder shows, makes and changes those, never a second set beside the tools.
#[test]
fn the_shared_files_above_solidcrafts_tool_libraries_are_used() {
    let data = temp_dir("datafolder");
    let dir = data.join("tool-libraries");
    std::fs::create_dir(&dir).expect("folder");
    let port = start(dir.clone());
    for (method, path) in [("POST", "/api/machines/create"), ("POST", "/api/materials/create")] {
        let (status, body) = req(port, method, path, Some("{}"));
        assert_eq!(status, 200, "{body}");
        assert_eq!(req(port, method, path, Some("{}")).0, 400, "a file that is there is never made again");
    }
    assert_eq!(std::fs::read_to_string(data.join("machines.json")).expect("read"), camcarve_vault::starter::MACHINES);
    assert_eq!(std::fs::read_to_string(data.join("materials.json")).expect("read"), camcarve_vault::starter::MATERIALS);
    assert_eq!(std::fs::read_dir(&dir).expect("dir").count(), 0);
    assert_eq!(get_json(port, "/api/machines")["machines"].as_array().expect("array").len(), 2);

    assert_eq!(req(port, "POST", "/api/new", Some(r#"{"name": "Shop", "starter": true}"#)).0, 200);
    let uses = get_json(port, &format!("/api/materials/uses/{}", camcarve_vault::materials::starter_materials().find("MDF").expect("MDF").id));
    let rows = uses["rows"].as_array().expect("rows");
    assert_eq!(rows.len(), 14);
    assert_eq!((&rows[0]["db"], &rows[0]["cutting"]["material"]), (&"Shop.json".into(), &"MDF".into()));
    assert_eq!(req(port, "GET", "/api/materials/uses/nothing", None).0, 404);

    std::fs::write(data.join("machines.json"), "{oops").expect("write");
    let (status, _) = req(port, "GET", "/api/machines", None);
    assert_eq!(status, 400, "an unreadable library is reported, not called missing");
    assert_eq!(req(port, "POST", "/api/machines/create", Some("{}")).0, 400);
    assert_eq!(std::fs::read_to_string(data.join("machines.json")).expect("read"), "{oops");
    let _ = std::fs::remove_dir_all(data);
}

fn get_tagged(port: u16, path: &str) -> (serde_json::Value, String) {
    let (_, head, body) = raw(port, &format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n"));
    let tag = head.lines().find_map(|l| l.strip_prefix("ETag: ")).expect("etag").to_string();
    (serde_json::from_str(&body).expect("json"), tag)
}

/// The starter router's id.
fn router_id() -> String {
    camcarve_vault::machines::starter_machines().find("Generic GRBL router").expect("the router").id.clone()
}

/// A folder with SolidCraft's machines, and Carvepath's old starter tools, all on "My router".
fn my_router_folder(tag: &str) -> (PathBuf, u16) {
    let dir = temp_dir(tag);
    std::fs::write(dir.join("machines.json"), camcarve_vault::starter::MACHINES).expect("write");
    std::fs::write(dir.join("shop.json"), include_str!("data/carvepath-starter.json")).expect("write");
    let port = start(dir.clone());
    (dir, port)
}

#[test]
fn a_machine_name_that_finds_none_is_reported_and_linked() {
    let (dir, port) = my_router_folder("machlink");
    let uses = get_json(port, "/api/machines/uses");
    assert_eq!(uses["machines"], serde_json::json!({}));
    let lost = &uses["unknown"][0];
    assert_eq!(lost["name"], "My router");
    let (entries, tools) = (lost["entries"].as_u64().expect("entries"), lost["tools"].as_array().expect("tools").len());

    let (status, body) = req(port, "POST", "/api/machines/link", Some(&format!(r#"{{"name": "my router", "id": "{}"}}"#, router_id())));
    assert_eq!(status, 200, "{body}");
    assert_eq!(serde_json::from_str::<serde_json::Value>(&body).expect("json")["entries"], entries);
    let uses = get_json(port, "/api/machines/uses");
    assert_eq!(uses["unknown"], serde_json::json!([]));
    assert_eq!(uses["machines"][router_id()].as_array().expect("tools").len(), tools);
    let lib = get_json(port, "/api/db/shop");
    assert!(!lib.to_string().contains("My router"), "the name list follows too");
    assert_eq!(lib["groups"][0]["tools"][0]["numbers"][0]["machine_id"], router_id());
    let _ = std::fs::remove_dir_all(dir);
}

/// Linking never leaves a tool with two answers: it is refused, and nothing is written.
#[test]
fn linking_a_name_onto_data_that_is_there_is_refused() {
    let (dir, port) = my_router_folder("machclash");
    let text = std::fs::read_to_string(dir.join("shop.json")).expect("read");
    let mut lib: serde_json::Value = serde_json::from_str(&text).expect("json");
    let on = serde_json::json!({"machine": "Generic GRBL router", "number": 77});
    lib["groups"][0]["tools"][0]["numbers"].as_array_mut().expect("numbers").push(on);
    let two_numbers = lib.to_string();
    lib = serde_json::from_str(&text).expect("json");
    let first = lib["groups"][0]["tools"][0]["numbers"][0]["number"].clone();
    lib["groups"][0]["tools"][1]["numbers"] = serde_json::json!([{"machine": "Generic GRBL router", "number": first}]);
    let shared_number = lib.to_string();
    lib = serde_json::from_str(&text).expect("json");
    let mut row = lib["groups"][0]["tools"][0]["cutting"][0].clone();
    row["machine"] = "Generic GRBL router".into();
    lib["groups"][0]["tools"][0]["cutting"].as_array_mut().expect("rows").push(row);
    for (text, message) in [(two_numbers, "already has a number"), (shared_number, "would both be"), (lib.to_string(), "already has cutting data")] {
        std::fs::write(dir.join("shop.json"), &text).expect("write");
        let (status, body) = req(port, "POST", "/api/machines/link", Some(&format!(r#"{{"name": "My router", "id": "{}"}}"#, router_id())));
        assert!(status == 400 && body.contains(message), "{status} {body}");
        assert_eq!(std::fs::read_to_string(dir.join("shop.json")).expect("read"), text);
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_machines_section_over_http() {
    let (dir, port) = my_router_folder("machhttp");
    let (_, stale) = get_tagged(port, "/api/machines");
    let (status, body) =
        req(port, "POST", "/api/machines/add", Some(r#"{"spec": {"name": "My router", "spindle": true, "travel_x": 800, "max_rpm": null}}"#));
    assert_eq!(status, 200, "{body}");
    let id = serde_json::from_str::<serde_json::Value>(&body).expect("json")["id"].as_str().expect("id").to_string();

    // A page whose copy is out of date can't write.
    let body = format!(r#"{{"id": "{id}", "spec": {{"name": "Big router"}}}}"#);
    let put = |tag: &str| {
        raw(
            port,
            &format!(
                "PUT /api/machines/machine HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nIf-Match: {tag}\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            ),
        )
        .0
    };
    assert_eq!(put(&stale), 409);
    assert_eq!(put(&get_tagged(port, "/api/machines").1), 200);
    // The tools went by the old name alone; the rename gave them the id first.
    let uses = get_json(port, "/api/machines/uses");
    assert_eq!(uses["unknown"], serde_json::json!([]));
    assert!(uses["machines"][&id].as_array().is_some_and(|t| t.len() > 5), "{uses}");
    assert!(std::fs::read_to_string(dir.join("machines.json")).expect("read").contains("\"travel_x\": 800.0"));

    let tools = std::fs::read_to_string(dir.join("shop.json")).expect("read");
    assert_eq!(req(port, "POST", "/api/machines/delete", Some(&format!(r#"{{"id": "{id}"}}"#))).0, 200);
    assert_eq!(std::fs::read_to_string(dir.join("shop.json")).expect("read"), tools, "the tools keep their data");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_machines_file_is_imported_by_solidcrafts_rule() {
    let (dir, port) = my_router_folder("machimport");
    let mut file: serde_json::Value = serde_json::from_str(camcarve_vault::starter::MACHINES).expect("json");
    file["machines"][0]["max_rpm"] = 24000.0.into();
    file["machines"][1]["id"] = "another".into();
    let mut new = file["machines"][0].clone();
    (new["id"], new["name"]) = ("new".into(), "New one".into());
    file["machines"].as_array_mut().expect("machines").push(new);
    let send = |preview: bool| {
        let body = serde_json::json!({"content": file.to_string(), "preview": preview}).to_string();
        let (status, reply) = req(port, "POST", "/api/machines/import", Some(&body));
        assert_eq!(status, 200, "{reply}");
        serde_json::from_str::<serde_json::Value>(&reply).expect("json")
    };
    let expected = serde_json::json!({"added": ["New one"], "updated": ["Generic GRBL router"], "skipped": [["xTool D1 Pro", "xTool D1 Pro"]]});
    assert_eq!(send(true), expected);
    assert_eq!(std::fs::read_to_string(dir.join("machines.json")).expect("read"), camcarve_vault::starter::MACHINES, "a preview writes nothing");
    assert_eq!(send(false), expected);
    assert_eq!(get_json(port, "/api/machines")["machines"].as_array().expect("array").len(), 3);
    for bad in ["{oops", r#"{"version": 9, "machines": []}"#, r#"{"version": 1, "machines": []}"#] {
        assert_eq!(req(port, "POST", "/api/machines/import", Some(&serde_json::json!({ "content": bad }).to_string())).0, 400, "{bad}");
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// The page sends a tool's rows and numbers back as the file has them. A machine or material the
/// library lacks keeps its id, and fields the Vault doesn't know are kept.
#[test]
fn a_tool_sent_back_keeps_its_links_to_records_that_are_gone() {
    let (dir, port) = my_router_folder("toolids");
    let mut lib = get_json(port, "/api/db/shop");
    let tool = &mut lib["groups"][0]["tools"][0];
    tool["cutting"][0]["machine_id"] = "gone".into();
    tool["cutting"][0]["material_id"] = "gone-too".into();
    tool["numbers"][0]["machine_id"] = "gone".into();
    tool["numbers"][0]["later"] = "x".into();
    let (id, cutting, numbers) = (tool["id"].clone(), tool["cutting"].clone(), tool["numbers"].clone());
    std::fs::write(dir.join("shop.json"), lib.to_string()).expect("write");
    let spec = serde_json::json!({ "cutting": cutting, "replace_cutting": true, "numbers": numbers, "replace_numbers": true, "notes": "n" });
    let (status, body) = req(port, "PUT", "/api/db/shop/tool", Some(&serde_json::json!({ "id": id, "spec": spec }).to_string()));
    assert_eq!(status, 200, "{body}");
    let after = get_json(port, "/api/db/shop");
    let t = find_tool(&after, id.as_str().expect("id"));
    assert_eq!((&t["cutting"], &t["numbers"], &t["notes"]), (&cutting, &numbers, &"n".into()));
    let _ = std::fs::remove_dir_all(dir);
}

/// The page of a tool loaded before SolidCraft renamed the machine sends its numbers under the old
/// name, with the machine's id: they are the renamed machine's all the same.
#[test]
fn a_number_is_checked_by_its_machines_id() {
    let dir = temp_dir("numberids");
    std::fs::write(dir.join("machines.json"), camcarve_vault::starter::MACHINES.replace("Generic GRBL router", "Shop router")).expect("write");
    let port = start(dir.clone());
    let (status, body) = req(port, "POST", "/api/new", Some(r#"{"name": "shop", "starter": true}"#));
    assert_eq!(status, 200, "{body}");
    let id = find_tool(&get_json(port, "/api/db/shop"), "1/4 in end mill")["id"].clone();
    let put = |numbers: serde_json::Value| {
        let spec = serde_json::json!({ "numbers": numbers, "replace_numbers": true });
        req(port, "PUT", "/api/db/shop/tool", Some(&serde_json::json!({ "id": id, "spec": spec }).to_string()))
    };
    let on = |machine: &str, id: Option<String>, number: u32| match id {
        Some(id) => serde_json::json!({ "machine": machine, "machine_id": id, "number": number }),
        None => serde_json::json!({ "machine": machine, "number": number }),
    };
    let (status, body) = put(serde_json::json!([on("Generic GRBL router", Some(router_id()), 1)]));
    assert!(status == 400 && body.contains("already '1/8 in end mill'"), "{status} {body}");
    let (status, body) = put(serde_json::json!([on("Shop router", None, 1)]));
    assert!(status == 400 && body.contains("already '1/8 in end mill'"), "{status} {body}");
    // One tool, one number a machine, whichever name each goes under.
    let (status, body) = put(serde_json::json!([on("Generic GRBL router", Some(router_id()), 70), on("Shop router", Some(router_id()), 71)]));
    assert!(status == 400 && body.contains("one number per machine"), "{status} {body}");
    // Another machine that shares the name is another machine.
    let (status, body) = put(serde_json::json!([on("Shop router", Some("another".into()), 1)]));
    assert_eq!(status, 200, "{body}");
    let _ = std::fs::remove_dir_all(dir);
}

/// A machine links to its tool database by the database's id, so every way a database is made
/// gives it one.
#[test]
fn a_new_database_has_an_id_a_machine_links_to_it_by() {
    let dir = temp_dir("newdbid");
    std::fs::write(dir.join("machines.json"), camcarve_vault::starter::MACHINES).expect("write");
    let port = start(dir.clone());
    let post_ok = |path: &str, body: serde_json::Value| {
        let (status, reply) = req(port, "POST", path, Some(&body.to_string()));
        assert_eq!(status, 200, "{path}: {reply}");
        serde_json::from_str::<serde_json::Value>(&reply).expect("json")
    };
    post_ok("/api/new", serde_json::json!({ "name": "empty", "starter": false }));
    post_ok("/api/new", serde_json::json!({ "name": "starter", "starter": true }));
    post_ok("/api/import", serde_json::json!({ "name": "vectric", "vtdb": base64(include_bytes!("data/vectric-sample.vtdb")) }));
    let ids: std::collections::BTreeSet<String> = ["empty", "starter", "vectric"]
        .iter()
        .map(|n| get_json(port, &format!("/api/db/{n}"))["id"].as_str().filter(|id| camcarve_vault::ids::is_guid(id)).expect("an id").to_string())
        .collect();
    assert_eq!(ids.len(), 3, "each its own");
    // The link is the id, so it holds after the database's file is renamed.
    post_ok("/api/machines/add", serde_json::json!({ "spec": { "name": "Mill", "spindle": true, "library": "empty" } }));
    post_ok("/api/db/empty/rename", serde_json::json!({ "name": "renamed" }));
    let machines = get_json(port, "/api/machines");
    let mill = machines["machines"].as_array().expect("machines").iter().find(|m| m["name"] == "Mill").expect("added").clone();
    assert_eq!(mill["library_id"], get_json(port, "/api/db/renamed")["id"]);
    let _ = std::fs::remove_dir_all(dir);
}
