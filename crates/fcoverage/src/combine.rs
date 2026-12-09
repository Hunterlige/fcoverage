// coverage.py's `combine_parallel_data`, with every input read in parallel.

use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::sync::LazyLock;

use rayon::prelude::*;
use regex::Regex;

use crate::data::{self, CoverageData, DataError};
use crate::paths::PathAliases;

static SUFFIX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\.([^.]+)\.pid(\d+)\.X(\w{6})x(\.H(?P<hash>\w{10}h))?$").unwrap()
});

pub struct Target {
    pub filename: String,
    pub data: CoverageData,
    // Whether the data file was loaded, or will be started fresh on first use.
    pub used: bool,
    pub dirty: bool,
}

impl Target {
    // `Coverage.load()`: the data file if it exists, else nothing yet.
    pub fn load(filename: &str) -> Result<Target, DataError> {
        if Path::new(filename).exists() {
            Ok(Target {
                filename: filename.to_string(),
                data: data::read(filename)?,
                used: true,
                dirty: false,
            })
        } else {
            Ok(Target::fresh(filename))
        }
    }

    pub fn fresh(filename: &str) -> Target {
        Target {
            filename: filename.to_string(),
            data: CoverageData::default(),
            used: false,
            dirty: false,
        }
    }

    fn start_using(&mut self) {
        if !self.used {
            let _ = fs::remove_file(&self.filename);
            self.data = CoverageData::default();
            self.data.meta = vec![("version".to_string(), data::COVERAGE_VERSION.to_string())];
            self.used = true;
            self.dirty = true;
        }
    }

    pub fn save(&mut self) -> Result<(), String> {
        if self.dirty {
            data::write(&self.filename, &self.data)?;
            self.dirty = false;
        }
        Ok(())
    }
}

// `combinable_files`: absolute paths, sorted.
fn combinable_files(
    data_file: &str,
    data_paths: &[String],
    cwd: &Path,
) -> Result<Vec<String>, String> {
    let absolute = abs_path(data_file, cwd);
    let (data_dir, local) = match absolute.rsplit_once('/') {
        Some((dir, local)) => (
            if dir.is_empty() {
                "/".to_string()
            } else {
                dir.to_string()
            },
            local.to_string(),
        ),
        None => (cwd.to_string_lossy().into_owned(), absolute.clone()),
    };
    let dirs = if data_paths.is_empty() {
        vec![data_dir]
    } else {
        data_paths.to_vec()
    };
    let mut files = Vec::new();
    for p in &dirs {
        let path = cwd.join(p);
        if path.is_file() {
            files.push(abs_path(p, cwd));
        } else if path.is_dir() {
            let dir = abs_path(p, cwd);
            let prefix = format!("{local}.");
            if let Ok(entries) = fs::read_dir(&path) {
                for entry in entries.flatten() {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    // `glob` skips hidden names only when the pattern doesn't start with a dot.
                    if name.starts_with(&prefix)
                        && (local.starts_with('.') || !name.starts_with('.'))
                    {
                        files.push(format!("{}/{name}", dir.trim_end_matches('/')));
                    }
                }
            }
        } else {
            return Err(format!("Couldn't combine from non-existent path '{p}'"));
        }
    }
    files.retain(|f| !f.ends_with("-journal"));
    files.sort();
    Ok(files)
}

// `os.path.abspath`: absolute and normalized, symlinks kept.
pub fn abs_path(path: &str, cwd: &Path) -> String {
    let joined = if path.starts_with('/') {
        path.to_string()
    } else {
        format!("{}/{path}", cwd.to_string_lossy())
    };
    let mut parts: Vec<&str> = Vec::new();
    for part in joined.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    format!("/{}", parts.join("/"))
}

enum Key {
    Named(String),
    Content(u64),
}

fn plural(n: usize, thing: &str) -> String {
    if n == 1 {
        format!("{n} {thing}")
    } else {
        format!("{n} {thing}s")
    }
}

// Merges the parallel data files into `target`. On an error, what was merged
// so far is saved first, as coverage.py commits each file as it goes.
pub fn combine(
    target: &mut Target,
    data_paths: &[String],
    aliases: &mut PathAliases,
    strict: bool,
    keep: bool,
    cwd: &Path,
) -> Result<Option<String>, String> {
    let files = combinable_files(&target.filename, data_paths, cwd)?;
    if strict && files.is_empty() {
        return Err("No data to combine".to_string());
    }
    if files.is_empty() {
        return Ok(None);
    }

    type Loaded = (
        Option<Key>,
        Option<Vec<u8>>,
        Result<CoverageData, DataError>,
    );
    let loaded: Vec<Loaded> = files
        .par_iter()
        .map(|f| {
            let named = SUFFIX
                .captures(f)
                .and_then(|m| m.name("hash").map(|h| h.as_str().to_string()));
            let (key, bytes) = match named {
                Some(hash) => (Some(Key::Named(hash)), None),
                None => match fs::read(f) {
                    Ok(bytes) => {
                        let mut hasher = DefaultHasher::new();
                        bytes.hash(&mut hasher);
                        (Some(Key::Content(hasher.finish())), Some(bytes))
                    }
                    Err(_) => (None, None),
                },
            };
            (key, bytes, data::read(f))
        })
        .collect();

    let mut named_seen: HashMap<String, ()> = HashMap::new();
    let mut content_seen: HashMap<u64, Vec<usize>> = HashMap::new();
    let mut map_cache: HashMap<String, String> = HashMap::new();
    let (mut combined, mut skipped, mut errored) = (0, 0, 0);
    let main_name = abs_path(&target.filename, cwd);
    for (i, (f, (key, bytes, read))) in files.iter().zip(&loaded).enumerate() {
        if *f == target.filename {
            continue;
        }
        let duplicate = match key {
            Some(Key::Named(hash)) => named_seen.insert(hash.clone(), ()).is_some(),
            Some(Key::Content(hash)) => {
                let earlier = content_seen.entry(*hash).or_default();
                let same = earlier.iter().any(|&j| loaded[j].1 == *bytes);
                if !same {
                    earlier.push(i);
                }
                same
            }
            None => false,
        };
        let mut delete = !keep;
        if duplicate {
            skipped += 1;
        } else {
            match read {
                Err(err) => {
                    errored += 1;
                    crate::warn(&err.shown());
                    delete = false;
                }
                Ok(new) => {
                    target.start_using();
                    let mut map = |path: &str| {
                        map_cache
                            .entry(path.to_string())
                            .or_insert_with(|| aliases.map(path))
                            .clone()
                    };
                    if let Err(err) = data::update(&mut target.data, &main_name, new, f, &mut map) {
                        target.save()?;
                        return Err(err.shown());
                    }
                    target.dirty = true;
                    combined += 1;
                }
            }
        }
        if delete {
            let _ = fs::remove_file(f);
        }
    }
    if strict && combined == 0 {
        target.save()?;
        return Err("No usable data files".to_string());
    }
    let message = (combined + skipped + errored > 0).then(|| {
        let mut msg = format!("Combined {}", plural(combined, "file"));
        if skipped > 0 {
            msg.push_str(&format!(", skipped {skipped}"));
        }
        if errored > 0 {
            msg.push_str(&format!(", {} errored", plural(errored, "file")));
        }
        msg
    });
    Ok(message)
}
