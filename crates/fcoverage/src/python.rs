//! The Python that coverage.py would run under.
//!
//! coverage.py learns which lines hold statements by compiling the source, so
//! its reports depend on the Python version that writes them. fcoverage models
//! the compilers of 3.11 to 3.15 and asks the same interpreter `run` uses.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

pub use ruff_python_ast::PythonVersion;

const OLDEST: PythonVersion = PythonVersion::PY311;
const NEWEST: PythonVersion = PythonVersion::PY315;

/// `FCOVERAGE_PYTHON`, else the `python` next to the fcoverage binary, else `python3`.
pub fn interpreter() -> PathBuf {
    env::var_os("FCOVERAGE_PYTHON")
        .map(PathBuf::from)
        .or_else(|| {
            let exe = env::current_exe().ok()?;
            let dir = exe.parent()?;
            ["python", "python3"]
                .iter()
                .map(|n| dir.join(n))
                .find(|p| p.exists())
        })
        .unwrap_or_else(|| PathBuf::from("python3"))
}

pub fn version() -> Result<PythonVersion, String> {
    let python = interpreter();
    let version = match venv_version(&python) {
        Some(version) => version,
        None => ask(&python)?,
    };
    if !(OLDEST..=NEWEST).contains(&version) {
        return Err(format!(
            "fcoverage supports Python {OLDEST} to {NEWEST}, but {} is Python {version}. \
             Set FCOVERAGE_PYTHON to the Python that runs your tests.",
            python.display()
        ));
    }
    Ok(version)
}

/// A virtual environment records its version in `pyvenv.cfg`, which is
/// cheaper to read than starting the interpreter.
fn venv_version(python: &Path) -> Option<PythonVersion> {
    let cfg = fs::read_to_string(python.parent()?.parent()?.join("pyvenv.cfg")).ok()?;
    cfg.lines().find_map(|line| {
        let (key, value) = line.split_once('=')?;
        matches!(key.trim(), "version" | "version_info")
            .then(|| parse(value.trim()))
            .flatten()
    })
}

fn ask(python: &Path) -> Result<PythonVersion, String> {
    let output = Command::new(python)
        .args([
            "-I",
            "-S",
            "-c",
            "import sys; print('%d.%d' % sys.version_info[:2])",
        ])
        .output()
        .map_err(|err| {
            format!(
                "Couldn't run {} to learn its version: {err}. \
                 Set FCOVERAGE_PYTHON to the Python that runs your tests.",
                python.display()
            )
        })?;
    String::from_utf8(output.stdout)
        .ok()
        .and_then(|out| parse(out.trim()))
        .ok_or_else(|| format!("Couldn't learn the version of {}", python.display()))
}

/// `3.13` or `3.13.5` or `3.14.0rc2`.
fn parse(text: &str) -> Option<PythonVersion> {
    let mut parts = text.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor: String = parts
        .next()?
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    Some(PythonVersion {
        major,
        minor: minor.parse().ok()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_versions() {
        assert_eq!(parse("3.11.15"), Some(PythonVersion::PY311));
        assert_eq!(parse("3.15.0rc2"), Some(PythonVersion::PY315));
        assert_eq!(parse("3.13"), Some(PythonVersion::PY313));
        assert_eq!(parse("three"), None);
    }
}
