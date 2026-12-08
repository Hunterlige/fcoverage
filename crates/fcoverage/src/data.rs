// A coverage.py SQLite data file (schema version 7), read whole into memory.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::Path;

use rusqlite::{Connection, OpenFlags, params};

use crate::config::py_repr;
use crate::pyregex::SearchRegex;
use crate::report::Measured;

const SCHEMA_VERSION: i64 = 7;
pub const COVERAGE_VERSION: &str = "7.17.5";

const SCHEMA: &str = "\
CREATE TABLE coverage_schema (
    -- One row, to record the version of the schema in this db.
    version integer
);

CREATE TABLE meta (
    -- Key-value pairs, to record metadata about the data
    key text,
    value text,
    unique (key)
    -- Possible keys:
    --  'has_arcs' boolean      -- Is this data recording branches?
    --  'sys_argv' text         -- The coverage command line that recorded the data.
    --  'version' text          -- The version of coverage.py that made the file.
    --  'when' text             -- Datetime when the file was created.
    --  'hash' text             -- Hash of the data.
);

CREATE TABLE file (
    -- A row per file measured.
    id integer primary key,
    path text,
    unique (path)
);

CREATE TABLE context (
    -- A row per context measured.
    id integer primary key,
    context text,
    unique (context)
);

CREATE TABLE line_bits (
    -- If recording lines, a row per context per file executed.
    -- All of the line numbers for that file/context are in one numbits.
    file_id integer,            -- foreign key to `file`.
    context_id integer,         -- foreign key to `context`.
    numbits blob,               -- see the numbits functions in coverage.numbits
    foreign key (file_id) references file (id),
    foreign key (context_id) references context (id),
    unique (file_id, context_id)
);

CREATE TABLE arc (
    -- If recording branches, a row per context per from/to line transition executed.
    file_id integer,            -- foreign key to `file`.
    context_id integer,         -- foreign key to `context`.
    fromno integer,             -- line number jumped from.
    tono integer,               -- line number jumped to.
    foreign key (file_id) references file (id),
    foreign key (context_id) references context (id),
    unique (file_id, context_id, fromno, tono)
);

CREATE TABLE tracer (
    -- A row per file indicating the tracer used for that file.
    file_id integer primary key,
    tracer text,
    foreign key (file_id) references file (id)
);
";

#[derive(Default, Clone)]
pub struct FileData {
    // Context index to the union of its numbits.
    pub lines: BTreeMap<usize, Vec<u8>>,
    pub arcs: BTreeSet<(usize, i32, i32)>,
    pub tracer: Option<String>,
}

impl FileData {
    fn has_measurements(&self, arcs: bool) -> bool {
        if arcs {
            !self.arcs.is_empty()
        } else {
            !self.lines.is_empty()
        }
    }
}

#[derive(Default, Clone)]
pub struct CoverageData {
    pub has_arcs: bool,
    pub has_lines: bool,
    pub meta: Vec<(String, String)>,
    pub contexts: Vec<String>,
    pub files: Vec<(String, FileData)>,
    pub index: HashMap<String, usize>,
    context_index: HashMap<String, usize>,
}

pub struct DataError {
    pub message: String,
    pub slug: Option<&'static str>,
}

impl DataError {
    fn new(message: String) -> DataError {
        DataError {
            message,
            slug: None,
        }
    }

    pub fn shown(&self) -> String {
        match self.slug {
            Some(slug) => format!(
                "{}; see https://coverage.readthedocs.io/en/{COVERAGE_VERSION}/messages.html#error-{slug}",
                self.message.trim_end_matches('.')
            ),
            None => self.message.clone(),
        }
    }
}

impl From<DataError> for String {
    fn from(err: DataError) -> String {
        err.shown()
    }
}

impl CoverageData {
    pub fn file(&self, path: &str) -> Option<&FileData> {
        self.index.get(path).map(|&i| &self.files[i].1)
    }

    fn file_mut(&mut self, path: &str) -> &mut FileData {
        let i = match self.index.get(path) {
            Some(&i) => i,
            None => {
                self.files.push((path.to_string(), FileData::default()));
                self.index.insert(path.to_string(), self.files.len() - 1);
                self.files.len() - 1
            }
        };
        &mut self.files[i].1
    }

    fn context_id(&mut self, context: &str) -> usize {
        if let Some(&id) = self.context_index.get(context) {
            return id;
        }
        self.contexts.push(context.to_string());
        self.context_index
            .insert(context.to_string(), self.contexts.len() - 1);
        self.contexts.len() - 1
    }

    // `set_query_contexts`: which contexts a report reads, or None for all.
    pub fn query_contexts(&self, patterns: Option<&[String]>) -> Result<Option<Vec<bool>>, String> {
        let Some(patterns) = patterns.filter(|p| !p.is_empty()) else {
            return Ok(None);
        };
        let regexes = patterns
            .iter()
            .map(|p| {
                SearchRegex::new(p)
                    .map_err(|err| format!("Invalid context regex {}: {err}", py_repr(p)))
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Some(
            self.contexts
                .iter()
                .map(|context| regexes.iter().any(|r| r.is_match(context)))
                .collect(),
        ))
    }

    pub fn measured(&self, file: &FileData, allowed: Option<&[bool]>) -> Measured {
        let ok = |ctx: usize| allowed.is_none_or(|a| a[ctx]);
        if self.has_arcs {
            let mut arcs: Vec<(i32, i32)> = file
                .arcs
                .iter()
                .filter(|(ctx, ..)| ok(*ctx))
                .map(|&(_, from, to)| (from, to))
                .collect();
            arcs.sort_unstable();
            arcs.dedup();
            Measured {
                arcs,
                lines: Vec::new(),
            }
        } else {
            let mut union: Vec<u8> = Vec::new();
            for (ctx, bits) in &file.lines {
                if ok(*ctx) {
                    numbits_union_into(&mut union, bits);
                }
            }
            Measured {
                arcs: Vec::new(),
                lines: numbits_to_nums(&union).collect(),
            }
        }
    }

    // `contexts_by_lineno`, with each line's contexts sorted.
    pub fn contexts_by_lineno(
        &self,
        file: &FileData,
        allowed: Option<&[bool]>,
    ) -> BTreeMap<i32, BTreeSet<String>> {
        let ok = |ctx: usize| allowed.is_none_or(|a| a[ctx]);
        let mut out: BTreeMap<i32, BTreeSet<String>> = BTreeMap::new();
        if self.has_arcs {
            for &(ctx, from, to) in &file.arcs {
                if !ok(ctx) {
                    continue;
                }
                for line in [from, to] {
                    if line > 0 {
                        out.entry(line)
                            .or_default()
                            .insert(self.contexts[ctx].clone());
                    }
                }
            }
        } else {
            for (ctx, bits) in &file.lines {
                if !ok(*ctx) {
                    continue;
                }
                for line in numbits_to_nums(bits) {
                    out.entry(line)
                        .or_default()
                        .insert(self.contexts[*ctx].clone());
                }
            }
        }
        out
    }
}

fn sqlite_message(err: &rusqlite::Error) -> String {
    match err {
        rusqlite::Error::SqliteFailure(failure, message) => {
            let text = message
                .clone()
                .unwrap_or_else(|| rusqlite::ffi::code_to_str(failure.extended_code).to_string());
            format!("{text}: ({})", sqlite_error_name(failure.extended_code))
        }
        other => other.to_string(),
    }
}

fn sqlite_error_name(code: std::ffi::c_int) -> &'static str {
    const NAMES: [&str; 29] = [
        "SQLITE_OK",
        "SQLITE_ERROR",
        "SQLITE_INTERNAL",
        "SQLITE_PERM",
        "SQLITE_ABORT",
        "SQLITE_BUSY",
        "SQLITE_LOCKED",
        "SQLITE_NOMEM",
        "SQLITE_READONLY",
        "SQLITE_INTERRUPT",
        "SQLITE_IOERR",
        "SQLITE_CORRUPT",
        "SQLITE_NOTFOUND",
        "SQLITE_FULL",
        "SQLITE_CANTOPEN",
        "SQLITE_PROTOCOL",
        "SQLITE_EMPTY",
        "SQLITE_SCHEMA",
        "SQLITE_TOOBIG",
        "SQLITE_CONSTRAINT",
        "SQLITE_MISMATCH",
        "SQLITE_MISUSE",
        "SQLITE_NOLFS",
        "SQLITE_AUTH",
        "SQLITE_FORMAT",
        "SQLITE_RANGE",
        "SQLITE_NOTADB",
        "SQLITE_NOTICE",
        "SQLITE_WARNING",
    ];
    NAMES
        .get((code & 0xff) as usize)
        .copied()
        .unwrap_or("SQLITE_ERROR")
}

// `CoverageData.read` on a read-only file. A missing file is an error.
pub fn read(path: &str) -> Result<CoverageData, DataError> {
    if !Path::new(path).exists() {
        return Err(DataError::new(format!(
            "Couldn't use data file {}: it doesn't exist",
            py_repr(path)
        )));
    }
    read_existing(path)
}

fn read_existing(path: &str) -> Result<CoverageData, DataError> {
    let shown = py_repr(path);
    let not_ours = |err: rusqlite::Error| {
        if let rusqlite::Error::SqliteFailure(failure, _) = &err
            && failure.code == rusqlite::ErrorCode::NotADatabase
        {
            return DataError::new(format!(
                "Couldn't use data file {shown}: {}",
                sqlite_message(&err)
            ));
        }
        DataError::new(format!(
            "Data file {shown} isn't a coverage data file: Couldn't use data file {shown}: {}",
            sqlite_message(&err)
        ))
    };
    let failed = |err: rusqlite::Error| {
        DataError::new(format!(
            "Couldn't use data file {shown}: {}",
            sqlite_message(&err)
        ))
    };

    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let db = Connection::open_with_flags(path, flags).map_err(failed)?;
    let version: i64 = db
        .query_row("select version from coverage_schema", [], |row| row.get(0))
        .map_err(not_ours)?;
    if version != SCHEMA_VERSION {
        return Err(DataError::new(format!(
            "Couldn't use data file {shown}: wrong schema: {version} instead of {SCHEMA_VERSION}"
        )));
    }
    let mut data = CoverageData::default();
    {
        let mut query = db.prepare("select key, value from meta").map_err(failed)?;
        let mut rows = query.query([]).map_err(failed)?;
        while let Some(row) = rows.next().map_err(failed)? {
            let key: String = row.get(0).map_err(failed)?;
            let value: rusqlite::types::Value = row.get(1).map_err(failed)?;
            let value = match value {
                rusqlite::types::Value::Text(text) => text,
                rusqlite::types::Value::Integer(n) => n.to_string(),
                rusqlite::types::Value::Real(f) => f.to_string(),
                _ => String::new(),
            };
            if key == "has_arcs" {
                data.has_arcs = value.trim().parse::<i64>().is_ok_and(|n| n != 0);
                data.has_lines = !data.has_arcs;
            }
            data.meta.push((key, value));
        }
    }

    let mut file_ids: HashMap<i64, usize> = HashMap::new();
    {
        let mut query = db.prepare("select id, path from file").map_err(failed)?;
        let mut rows = query.query([]).map_err(failed)?;
        while let Some(row) = rows.next().map_err(failed)? {
            let id: i64 = row.get(0).map_err(failed)?;
            let path: String = row.get(1).map_err(failed)?;
            data.files.push((path.clone(), FileData::default()));
            data.index.insert(path, data.files.len() - 1);
            file_ids.insert(id, data.files.len() - 1);
        }
    }
    let mut context_ids: HashMap<i64, usize> = HashMap::new();
    {
        let mut query = db
            .prepare("select id, context from context")
            .map_err(failed)?;
        let mut rows = query.query([]).map_err(failed)?;
        while let Some(row) = rows.next().map_err(failed)? {
            let id: i64 = row.get(0).map_err(failed)?;
            let context: String = row.get(1).map_err(failed)?;
            let index = data.context_id(&context);
            context_ids.insert(id, index);
        }
    }
    {
        let mut query = db
            .prepare("select file_id, context_id, fromno, tono from arc")
            .map_err(failed)?;
        let mut rows = query.query([]).map_err(failed)?;
        while let Some(row) = rows.next().map_err(failed)? {
            let file: i64 = row.get(0).map_err(failed)?;
            let ctx: i64 = row.get(1).map_err(failed)?;
            if let (Some(&f), Some(&c)) = (file_ids.get(&file), context_ids.get(&ctx)) {
                data.files[f].1.arcs.insert((
                    c,
                    row.get(2).map_err(failed)?,
                    row.get(3).map_err(failed)?,
                ));
            }
        }
    }
    {
        let mut query = db
            .prepare("select file_id, context_id, numbits from line_bits")
            .map_err(failed)?;
        let mut rows = query.query([]).map_err(failed)?;
        while let Some(row) = rows.next().map_err(failed)? {
            let file: i64 = row.get(0).map_err(failed)?;
            let ctx: i64 = row.get(1).map_err(failed)?;
            let bits: Vec<u8> = row.get(2).map_err(failed)?;
            if let (Some(&f), Some(&c)) = (file_ids.get(&file), context_ids.get(&ctx)) {
                numbits_union_into(data.files[f].1.lines.entry(c).or_default(), &bits);
            }
        }
    }
    {
        let mut query = db
            .prepare("select file_id, tracer from tracer")
            .map_err(failed)?;
        let mut rows = query.query([]).map_err(failed)?;
        while let Some(row) = rows.next().map_err(failed)? {
            let file: i64 = row.get(0).map_err(failed)?;
            let tracer: Option<String> = row.get(1).map_err(failed)?;
            if let Some(&f) = file_ids.get(&file) {
                data.files[f].1.tracer = tracer;
            }
        }
    }
    Ok(data)
}

// Writes `data` as a fresh database at `path`, replacing what was there.
pub fn write(path: &str, data: &CoverageData) -> Result<(), String> {
    let failed = |err: rusqlite::Error| {
        format!(
            "Couldn't use data file {}: {}",
            py_repr(path),
            sqlite_message(&err)
        )
    };
    let target = Path::new(path);
    if let Some(parent) = target.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)
            .map_err(|err| format!("Couldn't create {}: {err}", parent.display()))?;
    }
    let temp = format!("{path}.fcoverage-{}", std::process::id());
    let _ = fs::remove_file(&temp);
    {
        let mut db = Connection::open(&temp).map_err(failed)?;
        db.execute_batch(SCHEMA).map_err(failed)?;
        let tx = db.transaction().map_err(failed)?;
        tx.execute(
            "INSERT INTO coverage_schema (version) VALUES (?)",
            params![SCHEMA_VERSION],
        )
        .map_err(failed)?;
        {
            let mut insert = tx
                .prepare("INSERT OR IGNORE INTO meta (key, value) VALUES (?, ?)")
                .map_err(failed)?;
            for (key, value) in &data.meta {
                insert.execute(params![key, value]).map_err(failed)?;
            }
            let mut insert = tx
                .prepare("INSERT INTO context (id, context) VALUES (?, ?)")
                .map_err(failed)?;
            for (i, context) in data.contexts.iter().enumerate() {
                insert
                    .execute(params![i as i64 + 1, context])
                    .map_err(failed)?;
            }
            let mut file_insert = tx
                .prepare("INSERT INTO file (id, path) VALUES (?, ?)")
                .map_err(failed)?;
            let mut line_insert = tx
                .prepare("INSERT INTO line_bits (file_id, context_id, numbits) VALUES (?, ?, ?)")
                .map_err(failed)?;
            let mut arc_insert = tx
                .prepare("INSERT INTO arc (file_id, context_id, fromno, tono) VALUES (?, ?, ?, ?)")
                .map_err(failed)?;
            let mut tracer_insert = tx
                .prepare("INSERT INTO tracer (file_id, tracer) VALUES (?, ?)")
                .map_err(failed)?;
            for (i, (path, file)) in data.files.iter().enumerate() {
                let id = i as i64 + 1;
                file_insert.execute(params![id, path]).map_err(failed)?;
                for (ctx, bits) in &file.lines {
                    line_insert
                        .execute(params![id, *ctx as i64 + 1, bits])
                        .map_err(failed)?;
                }
                for (ctx, from, to) in &file.arcs {
                    arc_insert
                        .execute(params![id, *ctx as i64 + 1, from, to])
                        .map_err(failed)?;
                }
                if let Some(tracer) = &file.tracer {
                    tracer_insert.execute(params![id, tracer]).map_err(failed)?;
                }
            }
        }
        tx.commit().map_err(failed)?;
    }
    fs::rename(&temp, path).map_err(|err| format!("Couldn't write {path}: {err}"))
}

// `CoverageData.update(other, map_path)`.
pub fn update(
    main: &mut CoverageData,
    main_name: &str,
    other: &CoverageData,
    other_name: &str,
    map_path: &mut dyn FnMut(&str) -> String,
) -> Result<(), DataError> {
    let cant = |message: String| DataError {
        message,
        slug: Some("cant-combine"),
    };
    if main.has_lines && other.has_arcs {
        return Err(cant(format!(
            "Can't combine branch coverage data with statement data: data file {} measured \
             branch coverage, but data file {} didn't",
            py_repr(other_name),
            py_repr(main_name)
        )));
    }
    if main.has_arcs && other.has_lines {
        return Err(cant(format!(
            "Can't combine statement coverage data with branch data: data file {} didn't \
             measure branch coverage, but data file {} did",
            py_repr(other_name),
            py_repr(main_name)
        )));
    }

    let mapped: Vec<String> = other
        .files
        .iter()
        .map(|(path, _)| map_path(path).replace('\\', "/"))
        .collect();
    let measured_arcs = main.has_arcs || other.has_arcs;
    for ((_, theirs), path) in other.files.iter().zip(&mapped) {
        let Some(ours) = main.file(path) else {
            continue;
        };
        let mine = ours.tracer.clone().unwrap_or_default();
        let their = theirs.tracer.clone().unwrap_or_default();
        if mine != their
            && !(mine.is_empty() && !ours.has_measurements(measured_arcs))
            && !(their.is_empty() && !theirs.has_measurements(measured_arcs))
        {
            return Err(DataError::new(format!(
                "Conflicting file tracer name for {}: {} vs {}",
                py_repr(path),
                py_repr(&mine),
                py_repr(&their)
            )));
        }
    }

    let other_has_arcs = other.files.iter().any(|(_, f)| !f.arcs.is_empty());
    let other_has_lines = other.files.iter().any(|(_, f)| !f.lines.is_empty());
    if other_has_arcs && main.has_lines {
        return Err(DataError::new(
            "Can't add branch measurements to existing line data".to_string(),
        ));
    }
    if other_has_lines && main.has_arcs {
        return Err(DataError::new(
            "Can't add line measurements to existing branch data".to_string(),
        ));
    }

    let contexts: Vec<usize> = other.contexts.iter().map(|c| main.context_id(c)).collect();
    for path in &mapped {
        main.file_mut(path);
    }
    if other_has_arcs && !main.has_arcs {
        main.has_arcs = true;
        main.meta.push(("has_arcs".to_string(), "1".to_string()));
    }
    if other_has_lines && !main.has_lines && !main.has_arcs {
        main.has_lines = true;
        main.meta.push(("has_arcs".to_string(), "0".to_string()));
    }
    for ((_, theirs), path) in other.files.iter().zip(&mapped) {
        let ours = main.file_mut(path);
        for &(ctx, from, to) in &theirs.arcs {
            ours.arcs.insert((contexts[ctx], from, to));
        }
        for (ctx, bits) in &theirs.lines {
            numbits_union_into(ours.lines.entry(contexts[*ctx]).or_default(), bits);
        }
        if ours.tracer.is_none() && theirs.tracer.is_some() {
            ours.tracer = theirs.tracer.clone();
        }
    }
    Ok(())
}

pub fn numbits_union_into(target: &mut Vec<u8>, bits: &[u8]) {
    if target.len() < bits.len() {
        target.resize(bits.len(), 0);
    }
    for (t, b) in target.iter_mut().zip(bits) {
        *t |= b;
    }
}

// coverage.py's numbits: bit `n` of the blob is set when line `n` ran.
pub fn numbits_to_nums(numbits: &[u8]) -> impl Iterator<Item = i32> + '_ {
    numbits.iter().enumerate().flat_map(|(byte_index, byte)| {
        (0..8)
            .filter(move |bit| byte & (1 << bit) != 0)
            .map(move |bit| (byte_index * 8 + bit) as i32)
    })
}
