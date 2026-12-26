//! Incremental, content-free usage index, and the frozen history of older days.
//! Both files keep the schema of the first Python version, which wrote the history.

use crate::normalize::{iso, local, normalize, Event, Outcome, PROVIDERS};
use crate::pricing::{Components, Rates};
use crate::sessions::{main_log, session_key, tail_of, Folders};
use chrono::{DateTime, Duration, Utc};
use memchr::memmem;
use rusqlite::{params, Connection, OptionalExtension, Row, Transaction};
use serde::Serialize;
use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::error::Error;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Seek, SeekFrom};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration as StdDuration, Instant};

pub type Result<T> = std::result::Result<T, Box<dyn Error + Send + Sync>>;
pub type Counters = BTreeMap<String, i64>;
/// (provider, folder) pairs to scan.
pub type Roots = Vec<(&'static str, PathBuf)>;

const PARSER: &str = "usage-index-4";
/// Late or compressed logs have a week to arrive before a day is frozen.
const FREEZE_LAG_DAYS: i64 = 7;
const TOKENS: &str = "input,cached,write_5m,write_1h,write_unknown,output";
/// Next to the index: one small file per session that came back with a history.
const RESTORED: &str = "restored";
/// Requests as the history file keeps them.
const KEPT: &str = "(id TEXT PRIMARY KEY, provider TEXT, model TEXT, timestamp TEXT, day TEXT,
    input INTEGER, cached INTEGER, write_5m INTEGER, write_1h INTEGER, write_unknown INTEGER,
    output INTEGER, total INTEGER, usd REAL, matched INTEGER, unpriced INTEGER,
    long_context INTEGER, uncertain INTEGER, origin TEXT, session INTEGER)";
const AGGREGATE: &str = "day,provider,model,MAX(timestamp),
    COUNT(*),SUM(input),SUM(cached),SUM(write_5m),SUM(write_1h),SUM(write_unknown),SUM(output),
    SUM(total),SUM(usd),SUM(matched)";

/// Requests of one day, UTC hour, provider and model.
#[derive(Debug, Clone, Default)]
pub struct Bucket {
    pub day: String,
    pub provider: String,
    pub model: String,
    pub last_at: String,
    pub requests: i64,
    pub tokens: Components,
    pub total: i64,
    pub usd: Option<f64>,
    pub matched: i64,
}

/// Usage of one session, for splitting totals by folder and session.
#[derive(Debug, Clone, Default)]
pub struct Slice {
    /// The log file; for history rows the session key.
    pub source: String,
    pub day: String,
    pub provider: String,
    pub model: String,
    pub last_at: String,
    pub requests: i64,
    pub total: i64,
    pub usd: Option<f64>,
    /// Known only for history rows; a retained log is asked directly.
    pub folder: Option<String>,
    pub title: Option<String>,
}

fn slice(r: &Row) -> rusqlite::Result<Slice> {
    Ok(Slice {
        source: r.get(0)?,
        day: r.get(1)?,
        provider: r.get(2)?,
        model: r.get(3)?,
        last_at: r.get(4)?,
        requests: r.get(5)?,
        total: r.get(6)?,
        usd: r.get(7)?,
        ..Slice::default()
    })
}

fn bucket(r: &Row) -> rusqlite::Result<Bucket> {
    Ok(Bucket {
        day: r.get(0)?,
        provider: r.get(1)?,
        model: r.get(2)?,
        last_at: r.get(3)?,
        requests: r.get(4)?,
        tokens: [
            r.get(5)?,
            r.get(6)?,
            r.get(7)?,
            r.get(8)?,
            r.get(9)?,
            r.get(10)?,
        ],
        total: r.get(11)?,
        usd: r.get(12)?,
        matched: r.get(13)?,
    })
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Metrics {
    pub files: usize,
    pub changed_files: usize,
    pub bytes_read: i64,
    pub refresh_ms: f64,
    pub errors: Vec<String>,
    pub unreadable_files: usize,
}

pub fn schema(rates: &Rates) -> String {
    format!("{PARSER}:{}", rates.verified_at)
}

fn open(path: &Path) -> Result<Connection> {
    let db = Connection::open(path)?;
    // Session titles and folder names are nobody else's business.
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    db.busy_timeout(StdDuration::from_secs(10))?;
    db.execute_batch(
        "PRAGMA journal_mode=WAL; CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT);",
    )?;
    Ok(db)
}

fn meta(db: &Connection, key: &str) -> Result<Option<String>> {
    Ok(db
        .query_row("SELECT value FROM meta WHERE key=?", [key], |r| r.get(0))
        .optional()?)
}

fn set_meta(db: &Connection, key: &str, value: &str) -> Result<()> {
    db.execute("INSERT OR REPLACE INTO meta VALUES (?,?)", [key, value])?;
    Ok(())
}

/// Stored token components are enough to apply a new rate card.
fn reprice(tx: &Transaction, rates: &Rates) -> Result<()> {
    let rows: Vec<(i64, String, Components)> = tx
        .prepare(&format!("SELECT rowid,model,{TOKENS} FROM events"))?
        .query_map([], |r| {
            let t = [
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
                r.get(7)?,
            ];
            Ok((r.get(0)?, r.get(1)?, t))
        })?
        .collect::<rusqlite::Result<_>>()?;
    let mut update =
        tx.prepare("UPDATE events SET usd=?, matched=?, unpriced=?, long_context=? WHERE rowid=?")?;
    for (rowid, model, tokens) in rows {
        let p = rates.price(&model, &tokens);
        update.execute(params![p.usd, p.matched, p.unpriced, p.long_context, rowid])?;
    }
    Ok(())
}

fn log_files(folder: &Path, found: &mut Vec<PathBuf>) -> io::Result<()> {
    let entries = match std::fs::read_dir(folder) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        other => other?,
    };
    for entry in entries {
        let entry = entry?;
        let path = entry.path();
        if entry.file_type()?.is_dir() {
            log_files(&path, found)?;
        } else if path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.ends_with(".jsonl") || n.ends_with(".jsonl.zst"))
        {
            found.push(path);
        }
    }
    Ok(())
}

fn needles(provider: &str) -> &'static [&'static str] {
    match provider {
        "codex" => &["\"token_count\"", "\"session_meta\"", "\"turn_context\""],
        "claude" => &["\"usage\""],
        _ => &["\"ctx\""],
    }
}

struct FileRow {
    inode: i64,
    size: i64,
    mtime: i64,
    offset: i64,
    state: String,
    counters: String,
}

pub struct UsageIndex {
    path: PathBuf,
    roots: Roots,
}

impl UsageIndex {
    pub fn new(path: PathBuf, roots: Roots) -> Self {
        Self { path, roots }
    }

    fn restored(&self) -> PathBuf {
        self.path.with_file_name(RESTORED)
    }

    /// Tells this index from one on another Mac, or from one made again.
    fn identity(&self, rates: &Rates) -> Result<String> {
        let db = self.connect(rates)?;
        if let Some(known) = meta(&db, "identity")? {
            return Ok(known);
        }
        let new = db.query_row("SELECT hex(randomblob(16))", [], |r| r.get::<_, String>(0))?;
        set_meta(&db, "identity", &new)?;
        Ok(new)
    }

    fn connect(&self, rates: &Rates) -> Result<Connection> {
        let mut db = open(&self.path)?;
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS files (path TEXT PRIMARY KEY, inode INTEGER, size INTEGER,
                mtime INTEGER, offset INTEGER, state TEXT, counters TEXT);
            CREATE TABLE IF NOT EXISTS events (source TEXT, id TEXT, provider TEXT, model TEXT,
                timestamp TEXT, day TEXT, input INTEGER, cached INTEGER, write_5m INTEGER,
                write_1h INTEGER, write_unknown INTEGER, output INTEGER, total INTEGER,
                usd REAL, matched INTEGER, unpriced INTEGER, long_context INTEGER, uncertain INTEGER,
                PRIMARY KEY(source, id));
            CREATE INDEX IF NOT EXISTS events_identity ON events(id, total DESC);
            CREATE INDEX IF NOT EXISTS events_time ON events(timestamp);",
        )?;
        let wanted = schema(rates);
        let version = meta(&db, "version")?;
        if version.as_deref() != Some(wanted.as_str()) {
            let tx = db.transaction()?;
            if let Some(version) = version {
                if version.split(':').next() == Some(PARSER) {
                    reprice(&tx, rates)?;
                } else {
                    // Logs are read again; requests that came with a history have none.
                    let restored = self.restored().to_string_lossy().into_owned();
                    tx.execute(
                        "DELETE FROM events WHERE substr(source,1,length(?1)) <> ?1",
                        [restored],
                    )?;
                    tx.execute("DELETE FROM files", [])?;
                }
            }
            set_meta(&tx, "version", &wanted)?;
            tx.commit()?;
        }
        Ok(db)
    }

    /// Read new log bytes, then return hourly buckets of deduplicated requests.
    /// Any read error rolls everything back, so partial ingestion is never published.
    pub fn refresh(&self, rates: &Rates) -> Result<(Vec<Bucket>, Counters, Metrics)> {
        let begin = Instant::now();
        let mut metrics = Metrics::default();
        let mut db = self.connect(rates)?;
        let tx = db.transaction()?;
        let prior: HashMap<String, FileRow> = tx
            .prepare("SELECT path,inode,size,mtime,offset,state,counters FROM files")?
            .query_map([], |r| {
                Ok((
                    r.get(0)?,
                    FileRow {
                        inode: r.get(1)?,
                        size: r.get(2)?,
                        mtime: r.get(3)?,
                        offset: r.get(4)?,
                        state: r.get(5)?,
                        counters: r.get(6)?,
                    },
                ))
            })?
            .collect::<rusqlite::Result<_>>()?;
        let mut found = HashSet::new();
        for (provider, root) in &self.roots {
            let mut files = Vec::new();
            log_files(root, &mut files)?;
            files.sort();
            for file in files {
                let path = file.to_string_lossy().into_owned();
                let old = prior.get(&path);
                match read_file(&tx, rates, provider, &file, &path, old) {
                    Ok(None) => {}
                    Ok(Some(bytes)) => {
                        metrics.changed_files += 1;
                        metrics.bytes_read += bytes;
                    }
                    // Removed between listing and reading.
                    Err(e)
                        if e.downcast_ref::<io::Error>()
                            .is_some_and(|e| e.kind() == io::ErrorKind::NotFound) =>
                    {
                        continue
                    }
                    Err(e) => return Err(format!("{path}: {e}").into()),
                }
                found.insert(path);
            }
        }
        // Retained-source metric: a move into archives does not double count.
        for missing in prior.keys().filter(|p| !found.contains(*p)) {
            tx.execute("DELETE FROM events WHERE source=?", [missing])?;
            tx.execute("DELETE FROM files WHERE path=?", [missing])?;
        }
        tx.commit()?;
        let mut counters = Counters::new();
        let mut query = db.prepare("SELECT counters FROM files")?;
        for text in query.query_map([], |r| r.get::<_, String>(0))? {
            for (key, value) in serde_json::from_str::<Counters>(&text?)? {
                *counters.entry(key).or_default() += value;
            }
        }
        let rows = db
            .prepare(&format!(
                "WITH unique_events AS (SELECT *, ROW_NUMBER() OVER
                    (PARTITION BY id ORDER BY total DESC, source) AS rank FROM events)
                SELECT {AGGREGATE} FROM unique_events WHERE rank=1
                GROUP BY day,substr(timestamp,1,13),provider,model ORDER BY 4"
            ))?
            .query_map([], bucket)?
            .collect::<rusqlite::Result<_>>()?;
        metrics.files = found.len();
        metrics.refresh_ms = (begin.elapsed().as_secs_f64() * 10_000.0).round() / 10.0;
        Ok((rows, counters, metrics))
    }

    /// Deduplicated single requests since `since`, plus the latest few overall.
    pub fn recent(&self, rates: &Rates, since: DateTime<Utc>, latest: i64) -> Result<Vec<Bucket>> {
        let db = self.connect(rates)?;
        let rows = db
            .prepare(&format!(
                "WITH picked AS (
                    SELECT id FROM events WHERE timestamp >= ?1
                    UNION SELECT id FROM (SELECT id FROM events ORDER BY timestamp DESC LIMIT ?2)),
                ranked AS (
                    SELECT *, ROW_NUMBER() OVER (PARTITION BY id ORDER BY total DESC, source) AS rank
                    FROM events WHERE id IN picked)
                SELECT day,provider,model,timestamp,1,{TOKENS},total,usd,matched
                FROM ranked WHERE rank=1 ORDER BY timestamp DESC"
            ))?
            .query_map(params![iso(since), latest], bucket)?
            .collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    /// Deduplicated usage per log file, day and model, from the day `from`.
    pub fn by_source(&self, rates: &Rates, from: &str) -> Result<Vec<Slice>> {
        let db = self.connect(rates)?;
        let rows = db
            .prepare(
                "WITH ranked AS (SELECT *, ROW_NUMBER() OVER
                    (PARTITION BY id ORDER BY total DESC, source) AS rank FROM events WHERE day >= ?)
                SELECT source,day,provider,model,MAX(timestamp),COUNT(*),SUM(total),SUM(usd)
                FROM ranked WHERE rank=1 GROUP BY source,day,provider,model",
            )?
            .query_map([from], slice)?
            .collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    /// Time of the first request in one log file.
    pub fn first_in(&self, rates: &Rates, source: &str) -> Result<Option<String>> {
        let db = self.connect(rates)?;
        let first = db.query_row(
            "SELECT MIN(timestamp) FROM events WHERE source=?",
            [source],
            |r| r.get(0),
        )?;
        Ok(first)
    }

    /// Deduplicated single requests since `since`, with their log file.
    pub fn since(&self, rates: &Rates, since: DateTime<Utc>) -> Result<Vec<Slice>> {
        let db = self.connect(rates)?;
        let rows = db
            .prepare(
                "WITH ranked AS (SELECT *, ROW_NUMBER() OVER
                    (PARTITION BY id ORDER BY total DESC, source) AS rank
                    FROM events WHERE timestamp >= ?)
                SELECT source,day,provider,model,timestamp,1,total,usd FROM ranked WHERE rank=1",
            )?
            .query_map([iso(since)], slice)?
            .collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }
}

/// Index one file's unread part. `None` when nothing changed, else the bytes read.
fn read_file(
    tx: &Transaction,
    rates: &Rates,
    provider: &'static str,
    file: &Path,
    path: &str,
    old: Option<&FileRow>,
) -> Result<Option<i64>> {
    let info = std::fs::metadata(file)?;
    let (inode, size) = (info.ino() as i64, info.size() as i64);
    let mtime = info.mtime() * 1_000_000_000 + info.mtime_nsec();
    if old.is_some_and(|o| (o.inode, o.size, o.mtime) == (inode, size, mtime)) {
        return Ok(None);
    }
    let compressed = path.ends_with(".zst");
    // A compressed archive has no appendable tail: reread it whole.
    let resume = old.filter(|o| !compressed && o.inode == inode && size > o.size);
    let start = resume.map_or(0, |o| o.offset);
    let (mut state, mut counts): (Map<String, Value>, Counters) = match resume {
        Some(o) => (
            serde_json::from_str(&o.state)?,
            serde_json::from_str(&o.counters)?,
        ),
        None => Default::default(),
    };
    let mut handle = File::open(file)?;
    if resume.is_none() {
        tx.execute("DELETE FROM events WHERE source=?", [path])?;
    }
    let mut stream: Box<dyn BufRead> = if compressed {
        Box::new(BufReader::with_capacity(
            1 << 18,
            zstd::Decoder::new(handle)?,
        ))
    } else {
        handle.seek(SeekFrom::Start(start as u64))?;
        Box::new(BufReader::with_capacity(1 << 18, handle))
    };
    let finders: Vec<_> = needles(provider).iter().map(memmem::Finder::new).collect();
    let mut offset = start;
    let mut line = Vec::new();
    loop {
        line.clear();
        let length = stream.read_until(b'\n', &mut line)?;
        if length == 0 {
            break;
        }
        let complete = line.ends_with(b"\n");
        // Skip prompt/tool content before JSON decoding; never persist it.
        if finders.iter().any(|f| f.find(&line).is_some()) {
            match normalize(&line, provider, &mut state, path) {
                Err(_) if !complete => break, // retry a partial append next time
                Err(_) => *counts.entry("malformed".into()).or_default() += 1,
                Ok(Outcome::Skip) => {}
                Ok(Outcome::Reason(reason)) => *counts.entry(reason.into()).or_default() += 1,
                Ok(Outcome::Event(event)) => {
                    *counts.entry("observations".into()).or_default() += 1;
                    store(tx, rates, path, &event)?;
                }
            }
        } else if !complete && serde_json::from_slice::<serde::de::IgnoredAny>(&line).is_err() {
            break; // a possibly incomplete record of an active file
        }
        offset += length as i64;
    }
    tx.prepare_cached("INSERT OR REPLACE INTO files VALUES (?,?,?,?,?,?,?)")?
        .execute(params![
            path,
            inode,
            size,
            mtime,
            offset,
            serde_json::to_string(&state)?,
            serde_json::to_string(&counts)?
        ])?;
    Ok(Some(offset - start))
}

fn store(tx: &Transaction, rates: &Rates, path: &str, e: &Event) -> Result<()> {
    let p = rates.price(&e.model, &e.tokens);
    let t = &e.tokens;
    // A streamed Claude message repeats with larger final usage: keep the largest
    // complete observation, never sum chunks.
    tx.prepare_cached(
        "INSERT INTO events VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)
        ON CONFLICT(source,id) DO UPDATE SET
        input=excluded.input,cached=excluded.cached,write_5m=excluded.write_5m,
        write_1h=excluded.write_1h,write_unknown=excluded.write_unknown,
        output=excluded.output,total=excluded.total,usd=excluded.usd,
        matched=excluded.matched,unpriced=excluded.unpriced,long_context=excluded.long_context
        WHERE excluded.total > events.total",
    )?
    .execute(params![
        path,
        e.id,
        e.provider,
        e.model,
        e.timestamp,
        e.day,
        t[0],
        t[1],
        t[2],
        t[3],
        t[4],
        t[5],
        e.total,
        p.usd,
        p.matched,
        p.unpriced,
        p.long_context,
        e.uncertain
    ])?;
    Ok(())
}

/// Usage before a cutoff day: computed once, then only added to, so deleted or
/// compressed logs never shrink past totals.
pub struct UsageHistory {
    path: PathBuf,
    cache: Option<Cached>,
}

struct Cached {
    /// Changes with every save, repair and rate card.
    key: [Option<String>; 3],
    rows: Vec<Bucket>,
    slices: Vec<Slice>,
}

/// What the history file knows.
pub struct Past<'a> {
    /// Days before this one are in history, the rest in the index.
    pub cutoff: Option<String>,
    pub rows: &'a [Bucket],
    pub slices: &'a [Slice],
    /// Differs whenever the file's content does.
    pub version: String,
}

impl UsageHistory {
    pub fn new(path: PathBuf) -> Self {
        Self { path, cache: None }
    }

    fn connect(&self, rates: &Rates) -> Result<Connection> {
        let mut db = open(&self.path)?;
        db.execute_batch(&format!(
            "CREATE TABLE IF NOT EXISTS events {KEPT};
            CREATE TABLE IF NOT EXISTS recent {KEPT};
            CREATE TABLE IF NOT EXISTS sessions (id INTEGER PRIMARY KEY, key TEXT UNIQUE,
                folder TEXT, title TEXT);"
        ))?;
        // Files from before 26 December 2026 lack the column.
        let has = "SELECT COUNT(*) FROM pragma_table_info('events') WHERE name='session'";
        if db.query_row(has, [], |r| r.get::<_, i64>(0))? == 0 {
            db.execute_batch("ALTER TABLE events ADD COLUMN session INTEGER")?;
        }
        let pricing = meta(&db, "pricing")?;
        if pricing.as_ref() != Some(&rates.verified_at) {
            let tx = db.transaction()?;
            if pricing.is_some() {
                reprice(&tx, rates)?;
                bump_revision(&tx)?;
            }
            set_meta(&tx, "pricing", &rates.verified_at)?;
            tx.commit()?;
        }
        Ok(db)
    }

    /// Once a day: fold index rows older than the freeze lag into history, and keep a
    /// copy of the later ones in `recent`, so the file alone holds every past day.
    /// `recent` is never counted here; `take_back` uses it on another Mac.
    pub fn save_if_due(
        &self,
        index: &UsageIndex,
        rates: &Rates,
        folders: &mut Folders,
        now: DateTime<Utc>,
    ) -> Result<bool> {
        let today = local(now).date_naive();
        let mut db = self.connect(rates)?;
        if meta(&db, "saved_on")?.is_some_and(|d| d >= today.to_string()) {
            return Ok(false);
        }
        let mut cutoff = (today - Duration::days(FREEZE_LAG_DAYS)).to_string();
        if let Some(old) = meta(&db, "cutoff")? {
            cutoff = cutoff.max(old);
        }
        let identity = index.identity(rates)?;
        let source = index.connect(rates)?;
        let tx = db.transaction()?;
        tx.execute("DELETE FROM recent", [])?;
        {
            let into = |table: &str| {
                format!(
                    "INSERT INTO {table} (id,provider,model,timestamp,day,input,cached,write_5m,
                    write_1h,write_unknown,output,total,usd,matched,unpriced,long_context,uncertain,
                    session,origin) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,'log')
                    ON CONFLICT(id) DO UPDATE SET provider=excluded.provider,model=excluded.model,
                    timestamp=excluded.timestamp,day=excluded.day,input=excluded.input,
                    cached=excluded.cached,write_5m=excluded.write_5m,write_1h=excluded.write_1h,
                    write_unknown=excluded.write_unknown,output=excluded.output,total=excluded.total,
                    usd=excluded.usd,matched=excluded.matched,unpriced=excluded.unpriced,
                    long_context=excluded.long_context,uncertain=excluded.uncertain,
                    session=excluded.session
                    WHERE excluded.total > {table}.total"
                )
            };
            let mut frozen = tx.prepare(&into("events"))?;
            let mut recent = tx.prepare(&into("recent"))?;
            let mut query = source.prepare(&format!(
                "WITH ranked AS (SELECT *, ROW_NUMBER() OVER
                    (PARTITION BY id ORDER BY total DESC, source) AS rank FROM events)
                SELECT id,provider,model,timestamp,day,{TOKENS},total,usd,matched,unpriced,
                long_context,uncertain,source FROM ranked WHERE rank=1"
            ))?;
            let mut rows = query.query([])?;
            let mut known: HashMap<String, i64> = HashMap::new();
            while let Some(row) = rows.next()? {
                let mut values: Vec<rusqlite::types::Value> = (0..17)
                    .map(|i| row.get(i))
                    .collect::<rusqlite::Result<_>>()?;
                let day: String = row.get(4)?;
                let source: String = row.get(17)?;
                let session = match known.get(&source) {
                    Some(id) => *id,
                    None => {
                        let main = main_log(&source);
                        let folder = folders.of(&main).map(str::to_string);
                        let folder = folder.or_else(|| folders.of(&source).map(str::to_string));
                        let title = tail_of(Path::new(&main)).and_then(|t| t.title);
                        let id = remember(&tx, &session_key(&source), folder, title)?;
                        known.insert(source, id);
                        id
                    }
                };
                values.push(session.into());
                let table = if day < cutoff {
                    &mut frozen
                } else {
                    &mut recent
                };
                table.execute(rusqlite::params_from_iter(values))?;
            }
        }
        set_meta(&tx, "cutoff", &cutoff)?;
        set_meta(&tx, "recent_of", &identity)?;
        set_meta(&tx, "saved_on", &today.to_string())?;
        bump_revision(&tx)?;
        set_meta(&tx, "frozen_at", &iso(now))?;
        tx.commit()?;
        Ok(true)
    }

    /// A history put back beside another index still holds the days that were too new
    /// to freeze. They go into that index as sessions of their own, each with a small
    /// file that names its folder and title the way a log does. A log that is still
    /// there has the same request ids, so nothing counts twice.
    pub fn take_back(&self, index: &UsageIndex, rates: &Rates) -> Result<()> {
        let db = self.connect(rates)?;
        let Some(writer) = meta(&db, "recent_of")? else {
            return Ok(());
        };
        let identity = index.identity(rates)?;
        if writer == identity {
            return Ok(());
        }
        let place = index.restored();
        std::fs::create_dir_all(&place)?;
        let mut target = index.connect(rates)?;
        let tx = target.transaction()?;
        let mut query = db.prepare(&format!(
            "SELECT r.id,r.provider,r.model,r.timestamp,r.day,r.uncertain,r.total,{TOKENS},
            COALESCE(s.key,'unknown'),s.folder,s.title
            FROM recent r LEFT JOIN sessions s ON s.id=r.session"
        ))?;
        let mut rows = query.query([])?;
        let mut written = HashSet::new();
        while let Some(r) = rows.next()? {
            // The key names a file, and the history may have come from someone else.
            let key: String = r.get(13)?;
            let key = if key.contains('/') {
                "unknown".into()
            } else {
                key
            };
            let file = place.join(format!("{key}.jsonl"));
            if written.insert(key) {
                let (folder, title): (Option<String>, Option<String>) = (r.get(14)?, r.get(15)?);
                std::fs::write(&file, stub(folder, title))?;
                std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600))?;
            }
            let provider: String = r.get(1)?;
            let event = Event {
                id: r.get(0)?,
                provider: PROVIDERS
                    .into_iter()
                    .find(|p| *p == provider)
                    .ok_or(format!("unknown provider {provider}"))?,
                model: r.get(2)?,
                timestamp: r.get(3)?,
                day: r.get(4)?,
                uncertain: r.get(5)?,
                total: r.get(6)?,
                tokens: [
                    r.get(7)?,
                    r.get(8)?,
                    r.get(9)?,
                    r.get(10)?,
                    r.get(11)?,
                    r.get(12)?,
                ],
            };
            store(&tx, rates, &file.to_string_lossy(), &event)?;
        }
        drop(rows);
        drop(query);
        tx.commit()?;
        // Last: an interruption before this only repeats the same work.
        set_meta(&db, "recent_of", &identity)
    }

    /// Recomputed only after a save or a new rate card.
    pub fn past(&mut self, rates: &Rates) -> Result<Past<'_>> {
        let db = self.connect(rates)?;
        let key = [
            meta(&db, "frozen_at")?,
            meta(&db, "revision")?,
            meta(&db, "pricing")?,
        ];
        if self.cache.as_ref().map(|c| &c.key) != Some(&key) {
            let rows = db
                .prepare(&format!(
                    "SELECT {AGGREGATE} FROM events GROUP BY day,substr(timestamp,1,13),provider,model ORDER BY 4"
                ))?
                .query_map([], bucket)?
                .collect::<rusqlite::Result<_>>()?;
            let slices = db
                .prepare(
                    "SELECT COALESCE(s.key,''),e.day,e.provider,e.model,MAX(e.timestamp),
                    COUNT(*),SUM(e.total),SUM(e.usd),s.folder,s.title
                    FROM events e LEFT JOIN sessions s ON s.id=e.session
                    GROUP BY e.session,e.day,e.provider,e.model",
                )?
                .query_map([], |r| {
                    Ok(Slice {
                        folder: r.get(8)?,
                        title: r.get(9)?,
                        ..slice(r)?
                    })
                })?
                .collect::<rusqlite::Result<_>>()?;
            self.cache = Some(Cached { key, rows, slices });
        }
        let Cached { key, rows, slices } = self.cache.as_ref().unwrap();
        Ok(Past {
            cutoff: meta(&db, "cutoff")?,
            rows,
            slices,
            version: key.each_ref().map(|k| k.as_deref().unwrap_or("")).join("/"),
        })
    }
}

/// What a log says about its session, without anything else.
fn stub(folder: Option<String>, title: Option<String>) -> String {
    let mut lines = String::new();
    if let Some(folder) = folder {
        lines += &format!("{}\n", serde_json::json!({ "cwd": folder }));
    }
    if let Some(title) = title {
        // Written by hand: titles are found by this exact start.
        let title = serde_json::json!(title);
        lines += &format!("{{\"type\":\"custom-title\",\"customTitle\":{title}}}\n");
    }
    lines
}

/// The row of a session, learning its folder and title when they are new.
fn remember(
    tx: &Transaction,
    key: &str,
    folder: Option<String>,
    title: Option<String>,
) -> Result<i64> {
    tx.prepare_cached(
        "INSERT INTO sessions (key,folder,title) VALUES (?,?,?) ON CONFLICT(key) DO UPDATE SET
        folder=COALESCE(folder,excluded.folder),title=COALESCE(excluded.title,title)",
    )?
    .execute(params![key, folder, title])?;
    Ok(tx
        .prepare_cached("SELECT id FROM sessions WHERE key=?")?
        .query_row([key], |r| r.get(0))?)
}

fn bump_revision(tx: &Transaction) -> Result<()> {
    let revision = meta(tx, "revision")?
        .and_then(|r| r.parse().ok())
        .unwrap_or(0i64);
    set_meta(tx, "revision", &(revision + 1).to_string())
}

pub fn default_roots(home: &Path) -> Roots {
    let [codex, claude, grok] = PROVIDERS;
    vec![
        (codex, home.join(".codex/sessions")),
        (codex, home.join(".codex/archived_sessions")),
        (claude, home.join(".claude/projects")),
        (
            claude,
            home.join("Library/Application Support/Claude/local-agent-mode-sessions"),
        ),
        (grok, home.join(".grok/logs")),
    ]
}

/// The searched folders as a person would write them.
pub fn shown(roots: &Roots, home: &Path) -> Vec<String> {
    roots
        .iter()
        .map(|(_, path)| match path.strip_prefix(home) {
            Ok(rest) => format!("~/{}", rest.display()),
            Err(_) => path.display().to_string(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pricing::card;
    use std::io::Write;

    struct Temp(PathBuf);
    impl Temp {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("usage-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(dir.join("logs")).unwrap();
            Self(dir)
        }
        fn index(&self) -> UsageIndex {
            UsageIndex::new(
                self.0.join("i.sqlite3"),
                vec![("claude", self.0.join("logs"))],
            )
        }
        fn append(&self, name: &str, text: &str) {
            let path = self.0.join("logs").join(name);
            let mut f = File::options()
                .create(true)
                .append(true)
                .open(path)
                .unwrap();
            f.write_all(text.as_bytes()).unwrap();
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn line(id: &str, output: i64, at: &str) -> String {
        format!(
            r#"{{"type":"assistant","timestamp":"{at}","message":{{"id":"{id}","model":"claude-opus-5-6","usage":{{"input_tokens":100,"output_tokens":{output}}}}}}}"#
        ) + "\n"
    }

    const AT: &str = "2026-12-20T01:00:00Z";

    #[test]
    fn partial_append_repeats_and_copies() {
        let (t, rates) = (Temp::new("append"), card());
        let index = t.index();
        let second = line("b", 5, AT);
        t.append(
            "a.jsonl",
            &(line("a", 1, AT) + &line("a", 10, AT) + &second[..60]),
        );
        let (rows, _, _) = index.refresh(&rates).unwrap();
        assert_eq!((rows[0].requests, rows[0].total), (1, 110));
        t.append("a.jsonl", &second[60..]);
        t.append("copy.jsonl", &line("a", 10, AT));
        let (rows, counters, m) = index.refresh(&rates).unwrap();
        assert_eq!((rows[0].requests, rows[0].total), (2, 215));
        assert_eq!((counters["observations"], m.changed_files), (4, 2));
        assert_eq!(index.refresh(&rates).unwrap().2.changed_files, 0);
    }

    #[test]
    fn compressed_logs_are_read_once() {
        let (t, rates) = (Temp::new("zst"), card());
        let packed = zstd::encode_all(line("z", 7, AT).as_bytes(), 3).unwrap();
        std::fs::write(t.0.join("logs/s.jsonl.zst"), packed).unwrap();
        let index = t.index();
        assert_eq!(index.refresh(&rates).unwrap().0[0].total, 107);
        assert_eq!(index.refresh(&rates).unwrap().2.changed_files, 0);
    }

    #[test]
    fn frozen_days_survive_deleted_logs_and_follow_the_rate_card() {
        let (t, mut rates) = (Temp::new("freeze"), card());
        let index = t.index();
        t.append("old.jsonl", &line("old", 10, "2026-12-01T01:00:00Z"));
        t.append("new.jsonl", &line("new", 10, "2026-12-24T01:00:00Z"));
        index.refresh(&rates).unwrap();
        t.append(
            "old.jsonl",
            "{\"cwd\":\"/Users/me/app\"}\n{\"type\":\"ai-title\",\"aiTitle\":\"옛 작업\"}\n",
        );
        let mut history = UsageHistory::new(t.0.join("h.sqlite3"));
        let mut folders = Folders::default();
        let now = "2026-12-25T00:00:00Z".parse().unwrap();
        assert!(history
            .save_if_due(&index, &rates, &mut folders, now)
            .unwrap());
        assert!(!history
            .save_if_due(&index, &rates, &mut folders, now)
            .unwrap());
        std::fs::remove_file(t.0.join("logs/old.jsonl")).unwrap();
        assert_eq!(index.refresh(&rates).unwrap().0.len(), 1);
        let past = history.past(&rates).unwrap();
        assert_eq!(
            (past.cutoff.as_deref(), past.rows.len()),
            (Some("2026-12-18"), 1)
        );
        // The deleted log's folder and title are still known.
        let slice = &past.slices[0];
        assert_eq!(slice.source, "old");
        assert_eq!(slice.folder.as_deref(), Some("/Users/me/app"));
        assert_eq!(slice.title.as_deref(), Some("옛 작업"));
        let before = past.rows[0].usd.unwrap();
        let text = include_str!("../../rates.json")
            .replace("\"claude-opus-5-6\": [4,", "\"claude-opus-5-6\": [8,");
        rates = Rates::parse(&text).unwrap();
        rates.verified_at = "2099-01-01".into();
        assert!(history.past(&rates).unwrap().rows[0].usd.unwrap() > before);
    }

    #[test]
    fn a_history_from_someone_else_writes_nowhere_else() {
        let (t, rates) = (Temp::new("foreign"), card());
        std::fs::create_dir_all(t.0.join("data")).unwrap();
        let history = UsageHistory::new(t.0.join("data/h.sqlite3"));
        let db = history.connect(&rates).unwrap();
        db.execute_batch(
            "INSERT INTO sessions VALUES (1,'../../logs/victim',NULL,NULL);
            INSERT INTO recent (id,provider,model,timestamp,day,input,cached,write_5m,write_1h,
                write_unknown,output,total,uncertain,session)
            VALUES ('x','claude','claude-opus-5-6','2026-12-24T01:00:00+00:00','2026-12-24',
                1,0,0,0,0,1,2,0,1);
            INSERT INTO meta VALUES ('recent_of','someone else')",
        )
        .unwrap();
        t.append("victim.jsonl", "mine");
        let index = UsageIndex::new(t.0.join("data/i.sqlite3"), Vec::new());
        history.take_back(&index, &rates).unwrap();
        let victim = std::fs::read_to_string(t.0.join("logs/victim.jsonl")).unwrap();
        assert_eq!(victim, "mine");
        assert_eq!(index.refresh(&rates).unwrap().0[0].requests, 1);
    }

    #[test]
    fn a_history_on_another_mac_brings_its_last_days() {
        let (old, new, rates) = (Temp::new("from"), Temp::new("to"), card());
        let index = old.index();
        old.append("a.jsonl", &line("early", 10, "2026-12-01T01:00:00Z"));
        old.append("b.jsonl", "{\"cwd\":\"/Users/me/shop\"}\n");
        old.append("b.jsonl", &line("late", 20, "2026-12-24T01:00:00Z"));
        old.append("b.jsonl", &line("both", 30, "2026-12-24T02:00:00Z"));
        old.append(
            "b.jsonl",
            "{\"type\":\"ai-title\",\"aiTitle\":\"\\\"가게\\\" 고치기\"}\n",
        );
        index.refresh(&rates).unwrap();
        let history = UsageHistory::new(old.0.join("h.sqlite3"));
        let now = "2026-12-25T00:00:00Z".parse().unwrap();
        history
            .save_if_due(&index, &rates, &mut Folders::default(), now)
            .unwrap();
        // Beside its own index nothing comes back.
        history.take_back(&index, &rates).unwrap();
        assert!(!old.0.join(RESTORED).exists());

        UsageHistory::new(old.0.join("h.sqlite3"))
            .connect(&rates)
            .unwrap()
            .execute("VACUUM INTO ?", [new.0.join("h.sqlite3").to_string_lossy()])
            .unwrap();
        // One of the two logs' requests is on the new Mac as well.
        new.append("b.jsonl", &line("both", 30, "2026-12-24T02:00:00Z"));
        let index = new.index();
        let mut history = UsageHistory::new(new.0.join("h.sqlite3"));
        for _ in 0..2 {
            history.take_back(&index, &rates).unwrap();
            let rows = index.refresh(&rates).unwrap().0;
            assert_eq!(rows.iter().map(|r| r.requests).sum::<i64>(), 2);
        }
        let slices = index.by_source(&rates, "").unwrap();
        let back = slices.iter().find(|s| s.source.contains(RESTORED)).unwrap();
        assert_eq!(session_key(&back.source), "b");
        assert_eq!(Folders::default().of(&back.source), Some("/Users/me/shop"));
        assert_eq!(
            tail_of(Path::new(&back.source)).unwrap().title.as_deref(),
            Some("\"가게\" 고치기")
        );
        // A week later they are frozen like any other day.
        let later = "2027-01-05T00:00:00Z".parse().unwrap();
        history
            .save_if_due(&index, &rates, &mut Folders::default(), later)
            .unwrap();
        let past = history.past(&rates).unwrap();
        assert_eq!(past.rows.iter().map(|r| r.requests).sum::<i64>(), 3);
        let title = |s: &&Slice| s.title.as_deref() == Some("\"가게\" 고치기");
        assert!(past.slices.iter().any(|s| title(&s)));
    }
}
