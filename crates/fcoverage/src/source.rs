//! Reading Python source the way coverage.py's `get_python_source` does.

use std::fs;
use std::io::ErrorKind;

use regex::bytes::Regex;
use std::sync::LazyLock;

#[derive(Debug)]
pub enum SourceError {
    NoSource(String),
    Other(String),
}

pub struct Source {
    pub text: String,
    line_starts: Vec<u32>,
}

impl Source {
    pub fn read(filename: &str) -> Result<Source, SourceError> {
        let bytes = match fs::read(filename) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == ErrorKind::NotFound => {
                return Err(SourceError::NoSource(format!(
                    "No source for code: '{filename}'."
                )));
            }
            Err(err) => {
                return Err(SourceError::NoSource(format!(
                    "No source for code: '{filename}': {err}"
                )));
            }
        };
        let text = decode(&normalize_newlines(bytes))
            .map_err(|msg| SourceError::Other(format!("{msg} in '{filename}'")))?;
        Ok(Source::from_text(text))
    }

    pub fn from_text(mut text: String) -> Source {
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        let mut line_starts = vec![0];
        line_starts.extend(
            text.bytes()
                .enumerate()
                .filter(|(_, b)| *b == b'\n')
                .map(|(i, _)| i as u32 + 1),
        );
        Source { text, line_starts }
    }

    /// The 1-based line holding byte `offset`.
    pub fn line_of(&self, offset: u32) -> i32 {
        self.line_starts.partition_point(|&start| start <= offset) as i32
    }

    pub fn line_count(&self) -> usize {
        self.line_starts.len()
    }

    /// `len(text.splitlines())`. The text always ends with a line break, and
    /// `\r` is already gone, so each break ends exactly one line.
    pub fn splitlines_count(&self) -> usize {
        self.text
            .chars()
            .filter(|c| {
                matches!(
                    c,
                    '\n' | '\x0b'
                        | '\x0c'
                        | '\x1c'
                        | '\x1d'
                        | '\x1e'
                        | '\u{85}'
                        | '\u{2028}'
                        | '\u{2029}'
                )
            })
            .count()
    }
}

/// `\r\n` and `\r` become `\n`, and form feeds become spaces (bpo-19035).
fn normalize_newlines(bytes: Vec<u8>) -> Vec<u8> {
    if !bytes.iter().any(|b| matches!(b, b'\r' | b'\x0c')) {
        return bytes;
    }
    let mut out = Vec::with_capacity(bytes.len());
    let mut iter = bytes.iter().copied().peekable();
    while let Some(b) = iter.next() {
        match b {
            b'\r' => {
                if iter.peek() == Some(&b'\n') {
                    iter.next();
                }
                out.push(b'\n');
            }
            b'\x0c' => out.push(b' '),
            _ => out.push(b),
        }
    }
    out
}

enum Encoding {
    Utf8,
    Latin1,
}

static COOKIE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[ \t\x0c]*#.*?coding[:=][ \t]*([-\w.]+)").unwrap());
static BLANK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[ \t\x0c]*(?:[#\r\n]|$)").unwrap());

/// PEP 263 detection, as `tokenize.detect_encoding` does it.
fn detect_encoding(bytes: &[u8]) -> Result<Encoding, String> {
    let mut lines = bytes.split_inclusive(|b| *b == b'\n');
    for _ in 0..2 {
        let Some(line) = lines.next() else { break };
        if let Some(found) = COOKIE.captures(line) {
            let name = String::from_utf8_lossy(&found[1])
                .to_lowercase()
                .replace('_', "-");
            return match name.as_str() {
                "utf-8" | "utf8" | "utf-8-sig" | "ascii" | "us-ascii" => Ok(Encoding::Utf8),
                "latin-1" | "latin1" | "iso-8859-1" | "iso-latin-1" | "l1" => Ok(Encoding::Latin1),
                _ if name.starts_with("utf-8-") => Ok(Encoding::Utf8),
                _ if name.starts_with("latin-1-") || name.starts_with("iso-8859-1-") => {
                    Ok(Encoding::Latin1)
                }
                _ => Err(format!("unsupported source encoding {name:?}")),
            };
        }
        if !BLANK.is_match(line) {
            break;
        }
    }
    Ok(Encoding::Utf8)
}

fn decode(bytes: &[u8]) -> Result<String, String> {
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    Ok(match detect_encoding(bytes)? {
        Encoding::Utf8 => String::from_utf8_lossy(bytes).into_owned(),
        Encoding::Latin1 => bytes.iter().map(|b| *b as char).collect(),
    })
}
