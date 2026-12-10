//! 같은 파일의 소유권을 확인하고 매 호출마다 새 연결에서 계약을 검사한다.
mod path;
#[cfg(test)]
mod tests;
use estimate_ledger::{Error, Result, ledger};
use rusqlite::{Connection, ErrorCode, OpenFlags, OptionalExtension, TransactionBehavior, params};
use same_file::Handle;
use serde_json::{Value as V, json};
use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
    time::Duration,
};

pub const VERSION: &str = "parts-estimate-store-1";
pub const SCHEMA_VERSION: u32 = 1;
pub const SCHEMA: &str = include_str!("schema.sql");
pub const BUSY_TIMEOUT: Duration = Duration::from_secs(5);
pub const MAX_PAYLOAD_BYTES: usize = 16 * 1024 * 1024;
const MASTER: &str = "SELECT type, name, tbl_name, sql FROM sqlite_master WHERE substr(name, 1, 7) != 'sqlite_' ORDER BY type, name, tbl_name, sql";
const LOCK_COLUMNS: &str = "project, ordinal, snapshot_id, reason, locked_at";
fn error(code: &'static str, message: &'static str) -> Error {
    Error { code, message }
}
fn ensure(ok: bool, code: &'static str, message: &'static str) -> Result<()> {
    if ok {
        Ok(())
    } else {
        Err(error(code, message))
    }
}
fn db(e: rusqlite::Error) -> Error {
    match e.sqlite_error_code() {
        Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked) => {
            error("CONFLICT", "database is busy or locked")
        }
        _ => error("INTEGRITY", "database integrity failure"),
    }
}
fn id(s: &str) -> Result<()> {
    ensure(
        s.len() == 64
            && s.bytes()
                .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)),
        "INVALID",
        "invalid identifier",
    )
}
fn project(s: &str) -> Result<()> {
    ensure(
        !s.is_empty()
            && s.len() <= 128
            && s.as_bytes()[0].is_ascii_alphanumeric()
            && s.bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"._:-".contains(&c)),
        "INVALID",
        "invalid identifier",
    )
}
fn timestamp(s: &str) -> Result<()> {
    static PATTERN: std::sync::OnceLock<std::result::Result<regex_lite::Regex, regex_lite::Error>> =
        std::sync::OnceLock::new();
    let re=PATTERN.get_or_init(||regex_lite::Regex::new(r"^[0-9]{4}-[0-9]{2}-[0-9]{2}T([01][0-9]|2[0-3]):[0-5][0-9]:[0-5][0-9](\.[0-9]{1,6})?(Z|[+-]([01][0-9]|2[0-3]):[0-5][0-9])$")).as_ref().map_err(|_|error("INVALID","invalid timestamp pattern"))?;
    ensure(re.is_match(s), "INVALID", "timezone timestamp required")?;
    let number = |r: std::ops::Range<usize>| {
        s[r].parse::<u32>()
            .map_err(|_| error("INVALID", "invalid calendar timestamp"))
    };
    let y = number(0..4)?;
    let m = number(5..7)?;
    let d = number(8..10)?;
    let last = match m {
        2 if y % 4 == 0 && (y % 100 != 0 || y % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        _ => 0,
    };
    ensure(
        y >= 1 && (1..=last).contains(&d),
        "INVALID",
        "invalid calendar timestamp",
    )
}
fn reason(s: &str, strict: bool) -> Result<String> {
    let normalized = pytext::nfc(s);
    ensure(
        !strict || s == normalized,
        "INVALID",
        "reason must already be NFC",
    )?;
    ensure(
        (1..=500).contains(&normalized.chars().count())
            && !normalized
                .chars()
                .any(|c| c.is_ascii_control() && c != '\n'),
        "INVALID",
        "invalid reason",
    )?;
    Ok(normalized)
}
fn schema(c: &Connection) -> Result<Vec<[String; 4]>> {
    let mut query = c.prepare(MASTER).map_err(db)?;
    query
        .query_map([], |r| Ok([r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?]))
        .map_err(db)?
        .collect::<rusqlite::Result<_>>()
        .map_err(db)
}
fn ddl(c: &Connection) -> Result<()> {
    for sql in SCHEMA.lines() {
        c.execute(sql, []).map_err(db)?;
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum Table {
    Snapshots,
    Imports,
}
impl Table {
    fn name(self) -> &'static str {
        match self {
            Self::Snapshots => "snapshots",
            Self::Imports => "import_sources",
        }
    }
    fn fields(self) -> &'static [&'static str] {
        match self {
            Self::Snapshots => &["project", "kind", "parent", "import_source"],
            Self::Imports => &["project"],
        }
    }
    fn validate(self, v: &V) -> Result<V> {
        match self {
            Self::Snapshots => ledger::validate_snapshot(v),
            Self::Imports => ledger::validate_import_source(v),
        }
    }
}
pub struct Ledger {
    path: PathBuf,
    expected: Vec<[String; 4]>,
}
impl Ledger {
    pub fn open(path: impl AsRef<Path>, create: bool) -> Result<Self> {
        let path = path::checked(path.as_ref())?;
        let template = Connection::open_in_memory().map_err(db)?;
        ddl(&template)?;
        let store = Self {
            path,
            expected: schema(&template)?,
        };
        if create {
            store.create()?;
        } else {
            ensure(store.path.exists(), "NOT_FOUND", "ledger file not found")?;
            store.quick_check()?;
        }
        Ok(store)
    }
    fn connect(&self) -> Result<Connection> {
        let c = Connection::open_with_flags(
            &self.path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(db)?;
        c.busy_timeout(BUSY_TIMEOUT).map_err(db)?;
        c.execute_batch("PRAGMA foreign_keys = ON").map_err(db)?;
        Ok(c)
    }
    fn verify(&self, c: &Connection) -> Result<()> {
        ensure(
            schema(c)? == self.expected,
            "INTEGRITY",
            "database schema differs from contract",
        )?;
        let mut q = c
            .prepare("SELECT key, value FROM meta ORDER BY key")
            .map_err(db)?;
        let meta = q
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .map_err(db)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(db)?;
        ensure(
            meta == [
                ("format".into(), VERSION.into()),
                ("schema_version".into(), SCHEMA_VERSION.to_string()),
            ],
            "INTEGRITY",
            "database metadata differs from contract",
        )
    }
    fn with<T>(&self, write: bool, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        let mut c = self.connect()?;
        if !write {
            self.verify(&c)?;
            return f(&c);
        }
        let tx = c
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(db)?;
        self.verify(&tx)?;
        let value = f(&tx)?;
        tx.commit().map_err(db)?;
        Ok(value)
    }
    fn quick_check(&self) -> Result<()> {
        self.with(false, |c| {
            let mut q = c.prepare("PRAGMA quick_check").map_err(db)?;
            let rows = q
                .query_map([], |r| r.get::<_, String>(0))
                .map_err(db)?
                .collect::<rusqlite::Result<Vec<_>>>()
                .map_err(db)?;
            ensure(rows == ["ok"], "INTEGRITY", "database quick check failed")
        })
    }
    fn create(&self) -> Result<()> {
        ensure(
            fs::symlink_metadata(&self.path).is_err(),
            "EXISTS",
            "ledger path already exists",
        )?;
        ensure(
            self.path.parent().is_some_and(Path::is_dir),
            "NOT_FOUND",
            "parent folder not found",
        )?;
        let file = fs::File::create_new(&self.path).map_err(|e| {
            if e.kind() == ErrorKind::AlreadyExists {
                error("EXISTS", "ledger path already exists")
            } else {
                error("INVALID", "ledger file cannot be created")
            }
        })?;
        let identity =
            Handle::from_file(file).map_err(|_| error("INVALID", "ledger identity unavailable"))?;
        let result = (|| {
            let mut c = self.connect()?;
            let tx = c
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(db)?;
            ddl(&tx)?;
            tx.execute(
                "INSERT INTO meta (key,value) VALUES ('format',?),('schema_version',?)",
                params![VERSION, SCHEMA_VERSION.to_string()],
            )
            .map_err(db)?;
            tx.commit().map_err(db)?;
            drop(c);
            self.quick_check()
        })();
        if result.is_err() && Handle::from_path(&self.path).is_ok_and(|h| h == identity) {
            drop(identity);
            fs::remove_file(&self.path)
                .map_err(|_| error("INTEGRITY", "failed to clean up ledger"))?;
        }
        result
    }
    fn read(c: &Connection, table: Table, identifier: &str) -> Result<V> {
        let fields = table.fields();
        let sql = format!(
            "SELECT payload, {} FROM {} WHERE id = ?",
            fields.join(","),
            table.name()
        );
        let row = c
            .query_row(&sql, [identifier], |r| {
                let payload: String = r.get(0)?;
                let columns = (1..=fields.len())
                    .map(|i| r.get::<_, Option<String>>(i))
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                Ok((payload, columns))
            })
            .optional()
            .map_err(db)?
            .ok_or(error("NOT_FOUND", "record not found"))?;
        let bad = || error("INTEGRITY", "stored record is invalid or altered");
        let parsed = serde_json::from_str(&row.0).map_err(|_| bad())?;
        let record = table.validate(&parsed).map_err(|_| bad())?;
        ensure(
            ledger::canonical(&record).map_err(|_| bad())? == row.0
                && ledger::record_id(&record).map_err(|_| bad())? == identifier
                && fields
                    .iter()
                    .zip(row.1)
                    .all(|(k, col)| record[k] == json!(col)),
            "INTEGRITY",
            "stored record is invalid or altered",
        )?;
        Ok(record)
    }
    fn add(&self, table: Table, v: &V, when: &str) -> Result<String> {
        let record = table.validate(v)?;
        timestamp(when)?;
        let payload = ledger::canonical(&record)?;
        ensure(
            payload.len() <= MAX_PAYLOAD_BYTES,
            "LIMIT",
            "payload exceeds byte limit",
        )?;
        let identifier = ledger::record_id(&record)?;
        let project = record["project"].as_str();
        self.with(true,|c|{
            let existing=c.query_row(&format!("SELECT payload FROM {} WHERE id = ?",table.name()),[&identifier],|r|r.get::<_,String>(0)).optional().map_err(db)?;
            if let Some(old)=existing{ensure(old==payload,"INTEGRITY","duplicate ID has different payload")?;Self::read(c,table,&identifier)?;return Ok(identifier)}
            match table{
                Table::Snapshots=>{for(field,table)in[("parent",Table::Snapshots),("import_source",Table::Imports)]{
                    if let Some(r)=record[field].as_str(){ensure(Self::read(c,table,r)?["project"]==record["project"],"INVALID","reference belongs to another project")?;}
                }c.execute("INSERT INTO snapshots (id,project,kind,parent,import_source,payload,created_at) VALUES (?,?,?,?,?,?,?)",params![identifier,project,record["kind"].as_str(),record["parent"].as_str(),record["import_source"].as_str(),payload,when]).map_err(db)?;}
                Table::Imports=>{c.execute("INSERT INTO import_sources (id,project,payload,created_at) VALUES (?,?,?,?)",params![identifier,project,payload,when]).map_err(db)?;}
            }Ok(identifier)
        })
    }
    pub fn add_snapshot(&self, v: &V, when: &str) -> Result<String> {
        self.add(Table::Snapshots, v, when)
    }
    pub fn add_import_source(&self, v: &V, when: &str) -> Result<String> {
        self.add(Table::Imports, v, when)
    }
    pub fn get_snapshot(&self, key: &str) -> Result<V> {
        id(key)?;
        self.with(false, |c| Self::read(c, Table::Snapshots, key))
    }
    pub fn get_import_source(&self, key: &str) -> Result<V> {
        id(key)?;
        self.with(false, |c| Self::read(c, Table::Imports, key))
    }
    pub fn snapshot_ids(&self, p: &str) -> Result<Vec<String>> {
        project(p)?;
        self.with(false, |c| {
            let mut q = c
                .prepare("SELECT id FROM snapshots WHERE project = ? ORDER BY seq")
                .map_err(db)?;
            let ids = q
                .query_map([p], |r| r.get::<_, String>(0))
                .map_err(db)?
                .collect::<rusqlite::Result<Vec<_>>>()
                .map_err(db)?;
            for k in &ids {
                ensure(id(k).is_ok(), "INTEGRITY", "stored snapshot ID is invalid")?;
            }
            Ok(ids)
        })
    }
    pub fn lock(&self, p: &str, n: i64, key: &str, why: &str, when: &str) -> Result<V> {
        project(p)?;
        ensure(n >= 0, "INVALID", "invalid lock ordinal")?;
        id(key)?;
        let why = reason(why, false)?;
        timestamp(when)?;
        self.with(true,|c|{
            let (sp,kind,parent)=header(c,key)?.ok_or(error("NOT_FOUND","snapshot not found"))?;ensure(p==sp,"INVALID","snapshot belongs to another project")?;
            let existing=c.query_row(&format!("SELECT {LOCK_COLUMNS} FROM locks WHERE project=? AND ordinal=?"),params![p,n],lock_row).optional().map_err(db)?;
            if let Some(row)=existing{ensure(row["snapshot_id"]==key,"CONFLICT","ordinal already holds another snapshot")?;return validate_lock(row)}
            let reused=c.query_row("SELECT 1 FROM locks WHERE snapshot_id=?",[key],|_|Ok(())).optional().map_err(db)?;
            ensure(reused.is_none(),"CONFLICT","snapshot already locked at another ordinal")?;
            let count:i64=c.query_row("SELECT COUNT(*) FROM locks WHERE project=?",[p],|r|r.get(0)).map_err(db)?;
            ensure(n==count,"LOCK_ORDER","lock ordinal must be consecutive")?;
            if n==0 {ensure(kind=="ORIGINAL","LOCK_ORDER","first lock requires an original")?;}
            else{let prev=c.query_row("SELECT snapshot_id FROM locks WHERE project=? AND ordinal=?",params![p,n-1],|r|r.get::<_,String>(0)).optional().map_err(db)?;
            ensure(prev.is_some()&&kind=="CHANGE"&&parent==prev,"LOCK_ORDER","change parent must be the previous locked snapshot")?;}
            c.execute("INSERT INTO locks (project,ordinal,snapshot_id,reason,locked_at) VALUES (?,?,?,?,?)",params![p,n,key,why,when]).map_err(db)?;
            Ok(json!({"project":p,"ordinal":n,"snapshot_id":key,"reason":why,"locked_at":when}))
        })
    }
    pub fn locked_chain(&self, p: &str) -> Result<Vec<V>> {
        project(p)?;
        self.with(false, |c| {
            let mut q = c
                .prepare(&format!(
                    "SELECT {LOCK_COLUMNS} FROM locks WHERE project=? ORDER BY ordinal"
                ))
                .map_err(db)?;
            let mut out = vec![];
            let mut previous = None;
            for (n, row) in q.query_map([p], lock_row).map_err(db)?.enumerate() {
                let row = validate_lock(row.map_err(db)?)?;
                let key = row["snapshot_id"]
                    .as_str()
                    .ok_or(error("INTEGRITY", "stored lock is invalid"))?;
                let valid = header(c, key)?.is_some_and(|(sp, k, parent)| {
                    sp == p && k == if n == 0 { "ORIGINAL" } else { "CHANGE" } && parent == previous
                });
                ensure(
                    row["ordinal"].as_u64() == Some(n as u64) && valid,
                    "INTEGRITY",
                    "stored lock chain is inconsistent",
                )?;
                previous = Some(key.to_owned());
                out.push(row);
            }
            Ok(out)
        })
    }
}
fn header(c: &Connection, key: &str) -> Result<Option<(String, String, Option<String>)>> {
    c.query_row(
        "SELECT project,kind,parent FROM snapshots WHERE id=?",
        [key],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )
    .optional()
    .map_err(db)
}
fn lock_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<V> {
    Ok(
        json!({"project":r.get::<_,String>(0)?,"ordinal":r.get::<_,i64>(1)?,"snapshot_id":r.get::<_,String>(2)?,"reason":r.get::<_,String>(3)?,"locked_at":r.get::<_,String>(4)?}),
    )
}
fn validate_lock(v: V) -> Result<V> {
    let good = v["project"].as_str().is_some_and(|s| project(s).is_ok())
        && v["ordinal"].as_i64().is_some_and(|n| n >= 0)
        && v["snapshot_id"].as_str().is_some_and(|s| id(s).is_ok())
        && v["reason"]
            .as_str()
            .is_some_and(|s| reason(s, true).is_ok())
        && v["locked_at"]
            .as_str()
            .is_some_and(|s| timestamp(s).is_ok());
    ensure(good, "INTEGRITY", "stored lock is invalid")?;
    Ok(v)
}
