//! File-name handling from coverage.py's `files.py` and `misc.py`.

use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

/// coverage.py's `join_regex`.
fn join_regex(patterns: &[String]) -> String {
    match patterns {
        [only] => only.clone(),
        _ => patterns
            .iter()
            .map(|p| format!("(?:{p})"))
            .collect::<Vec<_>>()
            .join("|"),
    }
}

/// coverage.py's `abs_file`: absolute, symlinks resolved as far as the path
/// exists, `.` and `..` folded.
pub fn abs_file(path: &str, cwd: &Path) -> String {
    let absolute = cwd.join(path);
    if let Ok(real) = absolute.canonicalize() {
        return real.to_string_lossy().into_owned();
    }
    // Like `os.path.realpath`, resolve the part that exists and keep the rest.
    let mut resolved = PathBuf::new();
    let mut exists = true;
    for component in absolute.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                resolved.pop();
            }
            other => {
                resolved.push(other);
                if exists {
                    match resolved.canonicalize() {
                        Ok(real) => resolved = real,
                        Err(_) => exists = false,
                    }
                }
            }
        }
    }
    resolved.to_string_lossy().into_owned()
}

/// coverage.py's `source_for_file`.
pub fn source_for_file(filename: &str) -> &str {
    if filename.ends_with(".pyc") || filename.ends_with(".pyo") {
        &filename[..filename.len() - 1]
    } else {
        filename
    }
}

/// coverage.py's `PythonFileReporter.should_be_python`.
pub fn should_be_python(filename: &str) -> bool {
    match Path::new(filename).extension() {
        None => true,
        Some(extension) => extension.to_string_lossy().starts_with("py"),
    }
}

/// coverage.py's `GlobMatcher` over `prep_patterns(patterns)`.
pub struct GlobMatcher {
    regex: Regex,
}

impl GlobMatcher {
    pub fn new(patterns: &[String], cwd: &Path) -> Result<GlobMatcher, String> {
        let mut prepped = Vec::new();
        for pattern in patterns {
            prepped.push(glob_to_regex(pattern)?);
            if !pattern.starts_with(['*', '?']) {
                prepped.push(glob_to_regex(&abs_file(pattern, cwd))?);
            }
        }
        let joined = format!(r"\A(?:{})\z", join_regex(&prepped));
        let regex = Regex::new(&joined)
            .map_err(|err| format!("file patterns {patterns:?} don't make a valid regex: {err}"))?;
        Ok(GlobMatcher { regex })
    }

    pub fn matches(&self, path: &str) -> bool {
        self.regex.is_match(path)
    }
}

enum Rewrite {
    Forbidden,
    To(&'static str),
    Itself,
    Escaped,
}

/// coverage.py's `G2RX_TOKENS`: the first token that matches at a position wins.
static GLOB_TOKENS: LazyLock<Vec<(Regex, Rewrite)>> = LazyLock::new(|| {
    const ANY_DIRS: &str = r"(.*[/\\])?";
    [
        (r"\*\*\*+", Rewrite::Forbidden),
        (r"[^/]+\*\*+", Rewrite::Forbidden),
        (r"\*\*+[^/]+", Rewrite::Forbidden),
        (r"\*\*/\*\*", Rewrite::Forbidden),
        (r"^\*+/", Rewrite::To(ANY_DIRS)),
        (r"/\*+$", Rewrite::To(r"[/\\].*")),
        (r"\*\*/", Rewrite::To(ANY_DIRS)),
        (r"/", Rewrite::To(r"[/\\]")),
        (r"\*", Rewrite::To(r"[^/\\]*")),
        (r"\?", Rewrite::To(r"[^/\\]")),
        (r"\[.*?\]", Rewrite::Itself),
        (r"[a-zA-Z0-9_-]+", Rewrite::Itself),
        (r"[\[\]]", Rewrite::Forbidden),
        (r"[\s\S]", Rewrite::Escaped),
    ]
    .into_iter()
    .map(|(token, rewrite)| (Regex::new(token).unwrap(), rewrite))
    .collect()
});

/// coverage.py's `_glob_to_regex`.
fn glob_to_regex(pattern: &str) -> Result<String, String> {
    let pattern = pattern.replace('\\', "/");
    let pattern = if pattern.contains('/') {
        pattern
    } else {
        format!("**/{pattern}")
    };
    let mut out = String::new();
    let mut pos = 0;
    while pos < pattern.len() {
        let (found, rewrite) = GLOB_TOKENS
            .iter()
            .find_map(|(token, rewrite)| {
                let found = token.find_at(&pattern, pos)?;
                (found.start() == pos).then_some((found, rewrite))
            })
            .expect("the last token matches any character");
        match rewrite {
            Rewrite::Forbidden => {
                return Err(format!("File pattern can't include {:?}", found.as_str()));
            }
            Rewrite::To(replacement) => out.push_str(replacement),
            Rewrite::Itself => out.push_str(found.as_str()),
            Rewrite::Escaped => out.push_str(&regex::escape(found.as_str())),
        }
        pos = found.end();
    }
    Ok(out)
}

/// coverage.py's `_human_key`: digit runs compare as numbers.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
pub struct HumanKey {
    chunks: Vec<Chunk>,
    text: String,
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Chunk {
    Text(String),
    /// Leading zeros dropped, so length then digits orders by value.
    Number(usize, String),
}

impl HumanKey {
    pub fn new(text: &str) -> HumanKey {
        // `re.split(r"(\d+)", text)`: text and digit runs alternate, text first and last.
        let mut chunks = Vec::new();
        let mut rest = text;
        loop {
            let split = rest
                .find(|c: char| c.is_ascii_digit())
                .unwrap_or(rest.len());
            chunks.push(Chunk::Text(rest[..split].to_string()));
            rest = &rest[split..];
            if rest.is_empty() {
                break;
            }
            let split = rest
                .find(|c: char| !c.is_ascii_digit())
                .unwrap_or(rest.len());
            let digits = rest[..split].trim_start_matches('0');
            chunks.push(Chunk::Number(digits.len(), digits.to_string()));
            rest = &rest[split..];
            if rest.is_empty() {
                chunks.push(Chunk::Text(String::new()));
                break;
            }
        }
        HumanKey {
            chunks,
            text: text.to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{HumanKey, glob_to_regex};

    #[test]
    fn globs_translate_as_coverage_py_does() {
        // Each expected regex is coverage.py's own `_glob_to_regex(glob)`.
        let cases = [
            ("*.py", r"(.*[/\\])?[^/\\]*\.py"),
            ("a/*.py", r"a[/\\][^/\\]*\.py"),
            ("*/b/*.py", r"(.*[/\\])?b[/\\][^/\\]*\.py"),
            ("**/c.py", r"(.*[/\\])?c\.py"),
            ("a/**/b.py", r"a[/\\](.*[/\\])?b\.py"),
            ("x/*", r"x[/\\].*"),
            ("file?.py", r"(.*[/\\])?file[^/\\]\.py"),
            ("[abc].py", r"(.*[/\\])?[abc]\.py"),
            ("a.b/c+d.py", r"a\.b[/\\]c\+d\.py"),
            ("/abs/*", r"[/\\]abs[/\\].*"),
            ("dir/**", r"dir[/\\].*"),
        ];
        for (glob, expected) in cases {
            assert_eq!(glob_to_regex(glob).as_deref(), Ok(expected), "{glob}");
        }
    }

    #[test]
    fn bad_globs_are_rejected_as_coverage_py_rejects_them() {
        let cases = [
            ("a***b", "a***"),
            ("x**", "x**"),
            ("**x", "**/**"),
            ("**/**", "**/**"),
            ("a[b", "["),
        ];
        for (glob, culprit) in cases {
            let expected = format!("File pattern can't include {culprit:?}");
            assert_eq!(glob_to_regex(glob), Err(expected), "{glob}");
        }
    }

    #[test]
    fn names_sort_as_human_sorted_sorts_them() {
        // The expected order is coverage.py's own `human_sorted` of the same names.
        let expected = [
            "", "9", "10", "A", "a", "a1b2", "a1b10", "a9", "a10", "a.b9", "a.b10", "a.b.c",
            "b/a9.py", "b/a10.py", "x001y", "x1y",
        ];
        let mut names = expected;
        names.reverse();
        names.sort_by_cached_key(|name| HumanKey::new(name));
        assert_eq!(names, expected);
    }
}
