//! Reading a coverage.py SQLite data file (schema version 7).

use std::collections::HashMap;

use rusqlite::{Connection, OpenFlags};

use crate::report::Measured;

const SCHEMA_VERSION: i64 = 7;

pub struct CoverageData {
    /// Whether the file records arcs (branch coverage) or just lines.
    pub has_arcs: bool,
    /// Measured file paths, as recorded, with what was measured in each.
    pub files: HashMap<String, Measured>,
}

pub fn read(path: &str) -> Result<CoverageData, String> {
    let not_ours =
        |err: rusqlite::Error| format!("Data file '{path}' isn't a coverage data file: {err}");
    let failed = |err: rusqlite::Error| format!("Couldn't use data file '{path}': {err}");

    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let db = Connection::open_with_flags(path, flags).map_err(not_ours)?;
    let version: i64 = db
        .query_row("select version from coverage_schema", [], |row| row.get(0))
        .map_err(not_ours)?;
    if version != SCHEMA_VERSION {
        return Err(format!(
            "Couldn't use data file '{path}': wrong schema: {version} instead of {SCHEMA_VERSION}"
        ));
    }
    let has_arcs = db
        .query_row("select value from meta where key = 'has_arcs'", [], |row| {
            row.get::<_, rusqlite::types::Value>(0)
        })
        .map(|value| match value {
            rusqlite::types::Value::Integer(n) => n != 0,
            rusqlite::types::Value::Text(text) => text.trim().parse::<i64>().is_ok_and(|n| n != 0),
            _ => false,
        })
        .or_else(|err| match err {
            rusqlite::Error::QueryReturnedNoRows => Ok(false),
            err => Err(failed(err)),
        })?;

    let mut by_id: HashMap<i64, (String, Measured)> = HashMap::new();
    {
        let mut query = db.prepare("select id, path from file").map_err(failed)?;
        let mut rows = query.query([]).map_err(failed)?;
        while let Some(row) = rows.next().map_err(failed)? {
            let id: i64 = row.get(0).map_err(failed)?;
            let path: String = row.get(1).map_err(failed)?;
            by_id.insert(id, (path, Measured::default()));
        }
    }
    if has_arcs {
        let mut query = db
            .prepare("select distinct file_id, fromno, tono from arc")
            .map_err(failed)?;
        let mut rows = query.query([]).map_err(failed)?;
        while let Some(row) = rows.next().map_err(failed)? {
            let id: i64 = row.get(0).map_err(failed)?;
            if let Some((_, measured)) = by_id.get_mut(&id) {
                measured
                    .arcs
                    .push((row.get(1).map_err(failed)?, row.get(2).map_err(failed)?));
            }
        }
    } else {
        let mut query = db
            .prepare("select file_id, numbits from line_bits")
            .map_err(failed)?;
        let mut rows = query.query([]).map_err(failed)?;
        while let Some(row) = rows.next().map_err(failed)? {
            let id: i64 = row.get(0).map_err(failed)?;
            let numbits: Vec<u8> = row.get(1).map_err(failed)?;
            if let Some((_, measured)) = by_id.get_mut(&id) {
                measured.lines.extend(numbits_to_nums(&numbits));
            }
        }
    }
    Ok(CoverageData {
        has_arcs,
        files: by_id.into_values().collect(),
    })
}

/// coverage.py's numbits: bit `n` of the blob is set when line `n` ran.
fn numbits_to_nums(numbits: &[u8]) -> impl Iterator<Item = i32> + '_ {
    numbits.iter().enumerate().flat_map(|(byte_index, byte)| {
        (0..8)
            .filter(move |bit| byte & (1 << bit) != 0)
            .map(move |bit| (byte_index * 8 + bit) as i32)
    })
}
