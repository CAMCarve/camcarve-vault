//! A small read-only SQLite reader: enough to read every row of a table from a database file
//! held in memory. Vectric's tool databases (.vtdb) are SQLite files, and the Vault builds for
//! wasm32-wasip2 with no C toolchain, so it reads the file format itself instead of linking
//! SQLite. It follows <https://www.sqlite.org/fileformat2.html>: table b-trees, records, and
//! overflow pages. Index b-trees, the WAL and writing are not needed and not supported.
//!
//! Every read is bounds-checked and every walk is bounded, so a damaged or hostile file gives
//! an error, never a panic or a hang.

/// One column value.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    Int(i64),
    Real(f64),
    Text(String),
    Blob(Vec<u8>),
}

impl Value {
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Value::Int(i) => Some(*i as f64),
            Value::Real(r) => Some(*r),
            Value::Text(t) => t.trim().parse().ok(),
            _ => None,
        }
    }

    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Value::Int(i) => Some(*i),
            Value::Real(r) if r.fract() == 0.0 && r.abs() < 9.0e15 => Some(*r as i64),
            Value::Text(t) => t.trim().parse().ok(),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::Text(t) => Some(t),
            _ => None,
        }
    }
}

/// A table's rows, with its column names in declared order.
#[derive(Debug, Clone, Default)]
pub struct Table {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Value>>,
}

impl Table {
    /// The column's index, by name in any case.
    pub fn column(&self, name: &str) -> Option<usize> {
        self.columns.iter().position(|c| c.eq_ignore_ascii_case(name))
    }

    /// A row's value in a named column; Null when the table has no such column, or the row was
    /// written before the column was added (SQLite leaves such rows short).
    pub fn get<'a>(&self, row: &'a [Value], name: &str) -> &'a Value {
        const NULL: &Value = &Value::Null;
        self.column(name).and_then(|i| row.get(i)).unwrap_or(NULL)
    }
}

/// The SQLite file magic: the first 16 bytes of every database file.
pub const MAGIC: &[u8; 16] = b"SQLite format 3\0";

pub fn is_sqlite(bytes: &[u8]) -> bool {
    bytes.starts_with(MAGIC)
}

/// An open database: the file's bytes and its page geometry.
pub struct Db<'a> {
    bytes: &'a [u8],
    page_size: usize,
    /// Usable bytes per page (the page size less the reserved tail).
    usable: usize,
    pages: usize,
}

fn err<T>(what: impl Into<String>) -> Result<T, String> {
    Err(format!("the SQLite file is damaged or not supported: {}", what.into()))
}

fn be(bytes: &[u8], at: usize, n: usize) -> Result<u64, String> {
    let s = bytes.get(at..at + n).ok_or_else(|| format!("the SQLite file is damaged or not supported: a read past the end at {at}"))?;
    Ok(s.iter().fold(0u64, |v, b| (v << 8) | u64::from(*b)))
}

/// A varint at `at`: its value and its length in bytes (1 to 9).
fn varint(bytes: &[u8], at: usize) -> Result<(u64, usize), String> {
    let mut v: u64 = 0;
    for i in 0..9 {
        let Some(&b) = bytes.get(at + i) else { return err("a varint runs past the end") };
        if i == 8 {
            return Ok(((v << 8) | u64::from(b), 9));
        }
        v = (v << 7) | u64::from(b & 0x7f);
        if b & 0x80 == 0 {
            return Ok((v, i + 1));
        }
    }
    err("a varint is too long")
}

impl<'a> Db<'a> {
    pub fn open(bytes: &'a [u8]) -> Result<Db<'a>, String> {
        if !is_sqlite(bytes) {
            return Err("this isn't an SQLite database file".into());
        }
        let page_size = match be(bytes, 16, 2)? {
            1 => 65536,
            n if (512..=32768).contains(&n) && n.is_power_of_two() => n as usize,
            n => return err(format!("page size {n}")),
        };
        let reserved = be(bytes, 20, 1)? as usize;
        let usable = page_size.saturating_sub(reserved);
        if usable < 480 {
            return err("too few usable bytes per page");
        }
        if be(bytes, 56, 4)? > 1 {
            return Err("this SQLite file stores text as UTF-16, which the Vault doesn't read".into());
        }
        Ok(Db { bytes, page_size, usable, pages: bytes.len() / page_size })
    }

    /// Page `n` (1-based) as a slice of the file.
    fn page(&self, n: u64) -> Result<&'a [u8], String> {
        let n = n as usize;
        if n == 0 || n > self.pages {
            return err(format!("page {n} is outside the file"));
        }
        let start = (n - 1) * self.page_size;
        self.bytes.get(start..start + self.page_size).ok_or_else(|| "the SQLite file is damaged or not supported: a short page".to_string())
    }

    /// Every record of the table b-tree rooted at `root`, in rowid order, each with its rowid.
    fn records(&self, root: u64) -> Result<Vec<(i64, Vec<Value>)>, String> {
        let mut out = Vec::new();
        let mut stack = vec![root];
        // A well-formed tree visits each page once; more visits than pages means a loop.
        let mut visits = 0usize;
        while let Some(n) = stack.pop() {
            visits += 1;
            if visits > self.pages {
                return err("the table's pages loop");
            }
            let page = self.page(n)?;
            let head = if n == 1 { 100 } else { 0 };
            let kind = be(page, head, 1)?;
            let cells = be(page, head + 3, 2)? as usize;
            match kind {
                // An interior page: children in key order, the right-most last. Pushed in reverse
                // so they pop in order.
                5 => {
                    let mut children = Vec::with_capacity(cells + 1);
                    for i in 0..cells {
                        let at = be(page, head + 12 + 2 * i, 2)? as usize;
                        children.push(be(page, at, 4)?);
                    }
                    children.push(be(page, head + 8, 4)?);
                    stack.extend(children.into_iter().rev());
                }
                13 => {
                    for i in 0..cells {
                        let at = be(page, head + 8 + 2 * i, 2)? as usize;
                        let (size, a) = varint(page, at)?;
                        let (rowid, b) = varint(page, at + a)?;
                        let payload = self.payload(page, at + a + b, size as usize)?;
                        out.push((rowid as i64, record(&payload)?));
                    }
                }
                k => return err(format!("page {n} is of type {k}, not a table page")),
            }
        }
        Ok(out)
    }

    /// A cell's whole payload: the part on its page, then any overflow pages.
    fn payload(&self, page: &[u8], at: usize, size: usize) -> Result<Vec<u8>, String> {
        let u = self.usable;
        let max_local = u - 35;
        if size <= max_local {
            return Ok(page
                .get(at..at + size)
                .ok_or_else(|| "the SQLite file is damaged or not supported: a cell runs past its page".to_string())?
                .to_vec());
        }
        let min_local = (u - 12) * 32 / 255 - 23;
        let k = min_local + (size - min_local) % (u - 4);
        let local = if k <= max_local { k } else { min_local };
        let mut out =
            page.get(at..at + local).ok_or_else(|| "the SQLite file is damaged or not supported: a cell runs past its page".to_string())?.to_vec();
        let mut next = be(page, at + local, 4)?;
        let mut hops = 0usize;
        while out.len() < size {
            hops += 1;
            if next == 0 || hops > self.pages {
                return err("an overflow chain ends early or loops");
            }
            let p = self.page(next)?;
            next = be(p, 0, 4)?;
            let take = (size - out.len()).min(u - 4);
            out.extend_from_slice(
                p.get(4..4 + take).ok_or_else(|| "the SQLite file is damaged or not supported: a short overflow page".to_string())?,
            );
        }
        Ok(out)
    }

    /// Every table's name, root page and CREATE statement, from the schema table.
    fn schema(&self) -> Result<Vec<(String, u64, String)>, String> {
        let mut out = Vec::new();
        for (_, row) in self.records(1)? {
            // type, name, tbl_name, rootpage, sql
            if row.first().and_then(Value::as_str) != Some("table") {
                continue;
            }
            let name = row.get(1).and_then(Value::as_str).unwrap_or_default().to_string();
            let root = row.get(3).and_then(Value::as_i64).unwrap_or(0);
            let sql = row.get(4).and_then(Value::as_str).unwrap_or_default().to_string();
            if root > 0 {
                out.push((name, root as u64, sql));
            }
        }
        Ok(out)
    }

    /// The names of the database's tables.
    pub fn tables(&self) -> Result<Vec<String>, String> {
        Ok(self.schema()?.into_iter().map(|(n, _, _)| n).collect())
    }

    /// Every row of a table (name in any case). A column declared `INTEGER PRIMARY KEY` is the
    /// rowid, as SQLite reads it.
    pub fn table(&self, name: &str) -> Result<Table, String> {
        let (_, root, sql) =
            self.schema()?.into_iter().find(|(n, _, _)| n.eq_ignore_ascii_case(name)).ok_or_else(|| format!("the database has no table '{name}'"))?;
        let (columns, rowid_col) = columns_of(&sql);
        let rows = self
            .records(root)?
            .into_iter()
            .map(|(rowid, mut row)| {
                if let Some(i) = rowid_col {
                    if matches!(row.get(i), Some(Value::Null)) {
                        row[i] = Value::Int(rowid);
                    }
                }
                row
            })
            .collect();
        Ok(Table { columns, rows })
    }
}

/// A record's values.
fn record(p: &[u8]) -> Result<Vec<Value>, String> {
    let (header, mut h) = varint(p, 0)?;
    let header = header as usize;
    if header > p.len() {
        return err("a record's header runs past it");
    }
    let mut body = header;
    let mut out = Vec::new();
    while h < header {
        let (t, n) = varint(p, h)?;
        h += n;
        let int = |len: usize| -> Result<i64, String> {
            let raw = be(p, body, len)?;
            let shift = 64 - 8 * len as u32;
            Ok(((raw << shift) as i64) >> shift)
        };
        let (v, len) = match t {
            0 => (Value::Null, 0),
            1 => (Value::Int(int(1)?), 1),
            2 => (Value::Int(int(2)?), 2),
            3 => (Value::Int(int(3)?), 3),
            4 => (Value::Int(int(4)?), 4),
            5 => (Value::Int(int(6)?), 6),
            6 => (Value::Int(int(8)?), 8),
            7 => (Value::Real(f64::from_bits(be(p, body, 8)?)), 8),
            8 => (Value::Int(0), 0),
            9 => (Value::Int(1), 0),
            t if t >= 12 => {
                let len = ((t - 12) / 2) as usize;
                let s =
                    p.get(body..body + len).ok_or_else(|| "the SQLite file is damaged or not supported: a value runs past its record".to_string())?;
                if t % 2 == 0 {
                    (Value::Blob(s.to_vec()), len)
                } else {
                    (Value::Text(String::from_utf8_lossy(s).into_owned()), len)
                }
            }
            t => return err(format!("serial type {t}")),
        };
        body += len;
        out.push(v);
    }
    Ok(out)
}

/// A CREATE TABLE statement's column names in order, and which one (if any) is an INTEGER
/// PRIMARY KEY, i.e. the rowid. Columns added later by ALTER TABLE are in the stored statement
/// too, at the end, which is where their values sit in newer rows.
fn columns_of(sql: &str) -> (Vec<String>, Option<usize>) {
    let (Some(open), Some(close)) = (sql.find('('), sql.rfind(')')) else { return (Vec::new(), None) };
    let body = sql.get(open + 1..close).unwrap_or_default();
    // Split on commas outside parentheses and quotes.
    let mut parts = Vec::new();
    let (mut depth, mut quote, mut start) = (0i32, None::<char>, 0usize);
    for (i, c) in body.char_indices() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'' | '`') => quote = Some(c),
            (None, '[') => quote = Some(']'),
            (None, '(') => depth += 1,
            (None, ')') => depth -= 1,
            (None, ',') if depth == 0 => {
                parts.push(&body[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(&body[start..]);
    let mut columns = Vec::new();
    let mut integer: Vec<bool> = Vec::new();
    let mut rowid = None;
    let mut pk_names: Vec<String> = Vec::new();
    for part in parts {
        let part = part.trim();
        let upper = part.to_ascii_uppercase();
        if ["PRIMARY", "FOREIGN", "UNIQUE", "CHECK", "CONSTRAINT"].iter().any(|k| upper.starts_with(k)) {
            // A table constraint: PRIMARY KEY("id") names a lone INTEGER column as the rowid.
            if upper.starts_with("PRIMARY") {
                if let (Some(a), Some(b)) = (part.find('('), part.rfind(')')) {
                    pk_names = part[a + 1..b].split(',').map(unquote).collect();
                }
            }
            continue;
        }
        let (name, rest) = split_name(part);
        let rest = rest.trim_start().to_ascii_uppercase();
        if rest.starts_with("INTEGER") && rest.contains("PRIMARY KEY") {
            rowid = Some(columns.len());
        }
        integer.push(rest.starts_with("INTEGER"));
        columns.push(name);
    }
    // A table constraint PRIMARY KEY("x") on a lone INTEGER column makes it the rowid too.
    if rowid.is_none() && pk_names.len() == 1 {
        rowid = columns.iter().position(|c| c.eq_ignore_ascii_case(&pk_names[0])).filter(|&i| integer.get(i) == Some(&true));
    }
    (columns, rowid)
}

fn unquote(s: &str) -> String {
    let s = s.trim();
    let inner = s
        .strip_prefix('"')
        .and_then(|x| x.strip_suffix('"'))
        .or_else(|| s.strip_prefix('`').and_then(|x| x.strip_suffix('`')))
        .or_else(|| s.strip_prefix('[').and_then(|x| x.strip_suffix(']')))
        .unwrap_or(s);
    inner.replace("\"\"", "\"")
}

/// A column definition's name, and the rest after it.
fn split_name(part: &str) -> (String, &str) {
    let close = match part.chars().next() {
        Some('"') => Some('"'),
        Some('`') => Some('`'),
        Some('[') => Some(']'),
        _ => None,
    };
    match close {
        Some(c) => match part[1..].find(c) {
            Some(end) => (unquote(&part[..end + 2]), &part[end + 2..]),
            None => (unquote(part), ""),
        },
        None => {
            let end = part.find(char::is_whitespace).unwrap_or(part.len());
            (part[..end].to_string(), &part[end..])
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn varints() {
        assert_eq!(varint(&[0x05], 0).ok(), Some((5, 1)));
        assert_eq!(varint(&[0x81, 0x00], 0).ok(), Some((128, 2)));
        assert_eq!(varint(&[0xff; 9], 0).ok(), Some((u64::MAX, 9)));
        assert!(varint(&[0x81], 0).is_err());
    }

    #[test]
    fn column_names_from_create_statements() {
        let (cols, rowid) = columns_of(
            "CREATE TABLE \"m\" (\n\t\"id\"\tTEXT NOT NULL UNIQUE,\n\t\"rate\"\tREAL, \"units\" INTEGER NOT NULL DEFAULT 0, notes TEXT,\n\tPRIMARY KEY(\"id\"),\n\tFOREIGN KEY(\"x\") REFERENCES \"y\"(\"id\")\n)",
        );
        assert_eq!(cols, ["id", "rate", "units", "notes"]);
        assert_eq!(rowid, None, "a TEXT primary key isn't the rowid");
        let (cols, rowid) = columns_of("CREATE TABLE v (\"version\"\tINTEGER NOT NULL UNIQUE, PRIMARY KEY(\"version\"))");
        assert_eq!(cols, ["version"]);
        assert_eq!(rowid, Some(0));
        let (_, rowid) = columns_of("CREATE TABLE t (id INTEGER PRIMARY KEY, a TEXT)");
        assert_eq!(rowid, Some(0));
    }

    #[test]
    fn records_decode_every_serial_type() {
        // Header: size 8, then types NULL, i8, i16, f64, int 1, text(2), blob(1).
        let mut p = vec![8u8, 0, 1, 2, 7, 9, 17, 14];
        p.push(0xfe); // -2
        p.extend_from_slice(&300i16.to_be_bytes());
        p.extend_from_slice(&1.5f64.to_bits().to_be_bytes());
        p.extend_from_slice(b"hi");
        p.push(7);
        let v = record(&p).expect("record");
        assert_eq!(
            v,
            [Value::Null, Value::Int(-2), Value::Int(300), Value::Real(1.5), Value::Int(1), Value::Text("hi".into()), Value::Blob(vec![7])]
        );
    }

    #[test]
    fn junk_is_an_error_not_a_panic() {
        assert!(Db::open(b"not a database").is_err());
        let mut bytes = MAGIC.to_vec();
        bytes.resize(100, 0);
        assert!(Db::open(&bytes).is_err(), "page size 0");
        bytes[16] = 0x10; // 4096
        bytes.resize(4096, 0xff);
        let db = Db::open(&bytes).expect("header");
        assert!(db.tables().is_err(), "page 1 isn't a table page");
    }
}
