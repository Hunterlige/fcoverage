// coverage.py configuration: `.coveragerc`, `setup.cfg`, `tox.ini`, and TOML.

use std::env;
use std::fs;
use std::path::Path;
use std::sync::LazyLock;

use regex::{Captures, Regex};
use toml::{Table, Value};

use crate::pyregex;

#[derive(Clone)]
pub struct Config {
    pub data_file: String,
    pub parallel: bool,
    pub plugins: Vec<String>,
    pub relative_files: bool,
    pub source: Option<Vec<String>>,
    pub exclude_list: Vec<String>,
    pub partial_list: Vec<String>,
    pub partial_always_list: Vec<String>,
    pub fail_under: f64,
    pub format: Option<String>,
    pub ignore_errors: bool,
    pub precision: usize,
    pub report_contexts: Option<Vec<String>>,
    pub report_include: Option<Vec<String>>,
    pub report_omit: Option<Vec<String>>,
    pub show_missing: bool,
    pub skip_covered: bool,
    pub skip_empty: bool,
    pub sort: Option<String>,
    pub extra_css: Option<String>,
    pub html_dir: String,
    pub html_skip_covered: Option<bool>,
    pub html_skip_empty: Option<bool>,
    pub html_title: String,
    pub show_contexts: bool,
    pub xml_output: String,
    pub xml_package_depth: usize,
    pub json_output: String,
    pub json_pretty_print: bool,
    pub json_show_contexts: bool,
    pub lcov_output: String,
    pub lcov_line_checksums: bool,
    pub paths: Vec<(String, Vec<String>)>,
    // What coverage.py's `CoverageConfig` holds beyond the fields above: the
    // HTML report hashes all of it to decide whether old pages are reusable.
    pub provenance: Provenance,
}

#[derive(Clone, Default)]
pub struct Provenance {
    pub attempted: Vec<String>,
    pub read: Vec<String>,
    pub used: Option<(String, Vec<u8>)>,
    // Every option read from a config file, in the order it was set.
    pub settings: Vec<(&'static str, &'static str, Setting)>,
    // Where the `COVERAGE_FORCE_CONFIG` file's settings start in `settings`.
    pub forced_from: Option<usize>,
    pub cli_include: Option<Vec<String>>,
    pub cli_omit: Option<Vec<String>>,
    pub cli_debug: Option<Vec<String>>,
}

impl Default for Config {
    fn default() -> Self {
        let strings = |items: &[&str]| items.iter().map(|s| s.to_string()).collect();
        Config {
            data_file: ".coverage".to_string(),
            parallel: false,
            plugins: Vec::new(),
            relative_files: false,
            source: None,
            exclude_list: strings(&[
                r"#\s*(pragma|PRAGMA)[:\s]?\s*(no|NO)\s*(cover|COVER)",
                r"^\s*(((async )?def .*?)?[\])]+(\s*->.*?)?:\s*)?\.\.\.\s*(#|$)",
                r"^\s*if (typing\.)?TYPE_CHECKING:",
            ]),
            partial_list: strings(&[r"#\s*(pragma|PRAGMA)[:\s]?\s*(no|NO)\s*(branch|BRANCH)"]),
            partial_always_list: strings(&[
                r"^\s*while (True|1|False|0):",
                r"^\s*if (True|1|False|0):",
            ]),
            fail_under: 0.0,
            format: None,
            ignore_errors: false,
            precision: 0,
            report_contexts: None,
            report_include: None,
            report_omit: None,
            show_missing: false,
            skip_covered: false,
            skip_empty: false,
            sort: None,
            extra_css: None,
            html_dir: "htmlcov".to_string(),
            html_skip_covered: None,
            html_skip_empty: None,
            html_title: "Coverage report".to_string(),
            show_contexts: false,
            xml_output: "coverage.xml".to_string(),
            xml_package_depth: 99,
            json_output: "coverage.json".to_string(),
            json_pretty_print: false,
            json_show_contexts: false,
            lcov_output: "coverage.lcov".to_string(),
            lcov_line_checksums: false,
            paths: Vec::new(),
            provenance: Provenance::default(),
        }
    }
}

enum Kind {
    Boolean,
    Integer,
    Float,
    Text,
    File,
    List,
    RegexList,
}

use Kind::{Boolean, File, Float, Integer, List, RegexList, Text};

// coverage.py's `CONFIG_FILE_OPTIONS`, in its order.
const OPTIONS: &[(&str, &str, Kind)] = &[
    ("run", "branch", Boolean),
    ("run", "command_line", Text),
    ("run", "concurrency", List),
    ("run", "context", Text),
    ("run", "core", Text),
    ("run", "cover_pylib", Boolean),
    ("run", "data_file", File),
    ("run", "debug", List),
    ("run", "debug_file", File),
    ("run", "disable_warnings", List),
    ("run", "dynamic_context", Text),
    ("run", "parallel", Boolean),
    ("run", "patch", List),
    ("run", "plugins", List),
    ("run", "relative_files", Boolean),
    ("run", "include", List),
    ("run", "omit", List),
    ("run", "sigterm", Boolean),
    ("run", "source", List),
    ("run", "source_pkgs", List),
    ("run", "source_dirs", List),
    ("run", "timid", Boolean),
    ("run", "_crash", Text),
    ("report", "exclude_lines", RegexList),
    ("report", "exclude_also", RegexList),
    ("report", "fail_under", Float),
    ("report", "format", Text),
    ("report", "ignore_errors", Boolean),
    ("report", "include_namespace_packages", Boolean),
    ("report", "partial_branches_always", RegexList),
    ("report", "partial_branches", RegexList),
    ("report", "partial_also", RegexList),
    ("report", "precision", Integer),
    ("report", "contexts", List),
    ("report", "include", List),
    ("report", "omit", List),
    ("report", "show_missing", Boolean),
    ("report", "skip_covered", Boolean),
    ("report", "skip_empty", Boolean),
    ("report", "sort", Text),
    ("html", "extra_css", Text),
    ("html", "directory", File),
    ("html", "skip_covered", Boolean),
    ("html", "skip_empty", Boolean),
    ("html", "title", Text),
    ("html", "show_contexts", Boolean),
    ("xml", "output", File),
    ("xml", "package_depth", Integer),
    ("json", "output", File),
    ("json", "pretty_print", Boolean),
    ("json", "show_contexts", Boolean),
    ("lcov", "output", File),
    ("lcov", "line_checksums", Boolean),
];

#[derive(Clone)]
pub enum Setting {
    Boolean(bool),
    Integer(i64),
    Float(f64),
    Text(String),
    List(Vec<String>),
}

enum Raw {
    Toml(Value),
    Ini(String),
}

// One config file, flattened to sections of options in file order.
struct Parsed {
    toml: bool,
    our_file: bool,
    sections: Vec<(String, Vec<(String, Raw)>)>,
}

impl Parsed {
    fn real_section(&self, section: &str) -> Option<&(String, Vec<(String, Raw)>)> {
        let prefixes: &[&str] = match (self.toml, self.our_file) {
            (true, true) => &["tool.coverage.", ""],
            (true, false) => &["tool.coverage."],
            (false, true) => &["coverage:", ""],
            (false, false) => &["coverage:"],
        };
        prefixes.iter().find_map(|prefix| {
            let name = format!("{prefix}{section}");
            self.sections.iter().find(|(real, _)| *real == name)
        })
    }
}

// Finds and reads the configuration the way `read_coverage_config` does.
pub fn load(cwd: &Path, rcfile: Option<&str>) -> Result<Config, String> {
    let mut config_file = rcfile.map(str::to_string);
    if config_file.as_deref() == Some(".coveragerc") {
        config_file = None;
    }
    let mut specified = config_file.is_some();
    if !specified
        && let Ok(rcfile) = env::var("COVERAGE_RCFILE")
        && !rcfile.is_empty()
    {
        config_file = Some(rcfile);
        specified = true;
    }
    let config_file = config_file.unwrap_or_else(|| ".coveragerc".to_string());
    let tries = [
        (config_file.as_str(), true, specified),
        (".coveragerc.toml", true, false),
        ("setup.cfg", false, false),
        ("tox.ini", false, false),
        ("pyproject.toml", false, false),
    ];

    let mut config = Config::default();
    let mut also = (Vec::new(), Vec::new());
    for (name, our_file, specified) in tries {
        if from_file(cwd, name, our_file, &mut config, &mut also)? {
            break;
        }
        if specified {
            return Err(format!("Couldn't read {} as a config file", py_repr(name)));
        }
    }
    if let Ok(data_file) = env::var("COVERAGE_FILE")
        && !data_file.is_empty()
    {
        config.data_file = data_file;
    }
    if let Ok(force) = env::var("COVERAGE_FORCE_CONFIG")
        && !force.is_empty()
    {
        config.provenance.forced_from = Some(config.provenance.settings.len());
        from_file(cwd, &force, true, &mut config, &mut also)?;
    }
    config.exclude_list.extend(also.0);
    config.partial_list.extend(also.1);
    config.paths = config
        .paths
        .into_iter()
        .map(|(name, paths)| (name, paths.iter().map(|p| expand_user(p)).collect()))
        .collect();
    if !config.plugins.is_empty() {
        return Err(format!(
            "run.plugins is set ({}): plugins are Python code, and fcoverage can't run them",
            config.plugins.join(", ")
        ));
    }
    Ok(config)
}

// coverage.py's `CoverageConfig.from_file`. Returns whether the file was used.
fn from_file(
    cwd: &Path,
    name: &str,
    our_file: bool,
    config: &mut Config,
    also: &mut (Vec<String>, Vec<String>),
) -> Result<bool, String> {
    config.provenance.attempted.push(abs_path(cwd, name));
    let Ok(bytes) = fs::read(cwd.join(name)) else {
        return Ok(false);
    };
    config.provenance.read.push(abs_path(cwd, name));
    let text = String::from_utf8_lossy(&bytes);
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let invalid = |msg: String| format!("Couldn't read config file {name}: {msg}");
    let parsed = if name.ends_with(".toml") {
        let data: Table = text.parse().map_err(|err| invalid(format!("{err}")))?;
        let parsed = Parsed {
            toml: true,
            our_file,
            sections: flatten_toml(&data),
        };
        // `TomlConfigParser.read` ignores a pyproject.toml with no coverage table.
        if !our_file && !has_coverage_table(&data) {
            return Ok(false);
        }
        parsed
    } else {
        Parsed {
            toml: false,
            our_file,
            sections: parse_ini(text, name).map_err(invalid)?,
        }
    };

    let mut any_set = false;
    for (section, option, kind) in OPTIONS {
        let Some((real_section, options)) = parsed.real_section(section) else {
            continue;
        };
        let Some((_, raw)) = options.iter().find(|(key, _)| key == option) else {
            continue;
        };
        any_set = true;
        let setting = convert(real_section, option, kind, raw).map_err(invalid)?;
        config
            .provenance
            .settings
            .push((section, option, setting.clone()));
        apply(config, also, section, option, setting, real_section).map_err(invalid)?;
    }
    for section in ["run", "report", "html", "xml", "json", "lcov"] {
        let Some((real_section, options)) = parsed.real_section(section) else {
            continue;
        };
        let mut unknown: Vec<&str> = options
            .iter()
            .map(|(key, _)| key.as_str())
            .filter(|key| {
                !OPTIONS
                    .iter()
                    .any(|(s, option, _)| *s == section && option == key)
            })
            .collect();
        unknown.dedup();
        for key in unknown {
            crate::warn(&format!(
                "Unrecognized option '[{real_section}] {key}=' in config file {name}"
            ));
        }
    }
    if let Some((real_section, options)) = parsed.real_section("paths") {
        for (key, raw) in options {
            let Setting::List(paths) = convert(real_section, key, &List, raw).map_err(invalid)?
            else {
                unreachable!()
            };
            match config.paths.iter_mut().find(|(name, _)| name == key) {
                Some(entry) => entry.1 = paths,
                None => config.paths.push((key.clone(), paths)),
            }
            any_set = true;
        }
    }
    let used = our_file || any_set;
    if used {
        config.provenance.used = Some((abs_path(cwd, name), bytes.clone()));
    }
    Ok(used)
}

// `os.path.abspath`.
fn abs_path(cwd: &Path, name: &str) -> String {
    let joined = if name.starts_with('/') {
        name.to_string()
    } else {
        format!("{}/{name}", cwd.to_string_lossy())
    };
    let mut parts: Vec<&str> = Vec::new();
    for part in joined.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    format!("/{}", parts.join("/"))
}

fn has_coverage_table(data: &Table) -> bool {
    data.get("tool")
        .and_then(Value::as_table)
        .is_some_and(|tool| tool.contains_key("coverage"))
}

fn flatten_toml(data: &Table) -> Vec<(String, Vec<(String, Raw)>)> {
    fn walk(prefix: &str, table: &Table, out: &mut Vec<(String, Vec<(String, Raw)>)>) {
        out.push((
            prefix.to_string(),
            table
                .iter()
                .map(|(key, value)| (key.clone(), Raw::Toml(value.clone())))
                .collect(),
        ));
        for (key, value) in table {
            if let Value::Table(inner) = value {
                let name = if prefix.is_empty() {
                    key.clone()
                } else {
                    format!("{prefix}.{key}")
                };
                walk(&name, inner, out);
            }
        }
    }
    let mut out = Vec::new();
    walk("", data, &mut out);
    out
}

// `configparser.ConfigParser(interpolation=None)` reading one file.
type Section<T> = (String, Vec<(String, T)>);

fn parse_ini(text: &str, name: &str) -> Result<Vec<Section<Raw>>, String> {
    let mut sections: Vec<Section<Vec<String>>> = Vec::new();
    let mut defaults: Vec<(String, Vec<String>)> = Vec::new();
    // Which list the cursor points at: None, defaults, or a section index.
    enum Cursor {
        None,
        Defaults,
        Section(usize),
    }
    let mut cursor = Cursor::None;
    let mut optname: Option<String> = None;
    let mut indent_level = 0usize;
    let mut errors: Vec<(usize, String)> = Vec::new();

    for (index, line) in text.split_inclusive('\n').enumerate() {
        let lineno = index + 1;
        let raw_line = line.trim_end_matches(['\n', '\r']);
        let stripped = raw_line.trim();
        let comment = stripped.starts_with('#') || stripped.starts_with(';');
        let clean = if comment { "" } else { stripped };
        let current = match cursor {
            Cursor::None => None,
            Cursor::Defaults => Some(&mut defaults),
            Cursor::Section(i) => Some(&mut sections[i].1),
        };
        if clean.is_empty() {
            if !comment
                && let (Some(options), Some(opt)) = (current, &optname)
                && let Some((_, values)) = options.iter_mut().find(|(key, _)| key == opt)
            {
                values.push(String::new());
            }
            continue;
        }
        let cur_indent = raw_line.len() - raw_line.trim_start().len();
        if let (Some(options), Some(opt)) = (current, &optname)
            && cur_indent > indent_level
        {
            if let Some((_, values)) = options.iter_mut().find(|(key, _)| key == opt) {
                values.push(clean.to_string());
            }
            continue;
        }
        indent_level = cur_indent;
        if let Some(header) = clean
            .strip_prefix('[')
            .and_then(|rest| rest.rfind(']').map(|end| &rest[..end]))
            .filter(|header| !header.is_empty())
        {
            if header == "DEFAULT" {
                cursor = Cursor::Defaults;
            } else if sections.iter().any(|(existing, _)| existing == header) {
                return Err(format!(
                    "While reading from {} [line {lineno:2}]: section {} already exists",
                    py_repr(name),
                    py_repr(header)
                ));
            } else {
                sections.push((header.to_string(), Vec::new()));
                cursor = Cursor::Section(sections.len() - 1);
            }
            optname = None;
            continue;
        }
        let section_name = match cursor {
            Cursor::None => {
                return Err(format!(
                    "File contains no section headers.\nfile: {}, line: {lineno}\n{}",
                    py_repr(name),
                    py_repr(line)
                ));
            }
            Cursor::Defaults => "DEFAULT".to_string(),
            Cursor::Section(i) => sections[i].0.clone(),
        };
        let delimiter = clean.find(['=', ':']);
        let parsed = delimiter.map(|at| (clean[..at].trim_end(), clean[at + 1..].trim()));
        match parsed {
            Some((option, value)) if !option.is_empty() => {
                let key = option.to_lowercase();
                let options = match cursor {
                    Cursor::Defaults => &mut defaults,
                    Cursor::Section(i) => &mut sections[i].1,
                    Cursor::None => unreachable!(),
                };
                if options.iter().any(|(existing, _)| *existing == key) {
                    return Err(format!(
                        "While reading from {} [line {lineno:2}]: option {} in section {} already exists",
                        py_repr(name),
                        py_repr(&key),
                        py_repr(&section_name)
                    ));
                }
                options.push((key.clone(), vec![value.to_string()]));
                optname = Some(key);
            }
            _ => {
                errors.push((lineno, line.to_string()));
                optname = None;
            }
        }
    }
    if !errors.is_empty() {
        let mut message = format!("Source contains parsing errors: {}", py_repr(name));
        for (lineno, line) in errors {
            message.push_str(&format!("\n\t[line {lineno:2}]: {}", py_repr(&line)));
        }
        return Err(message);
    }
    let join = |values: Vec<String>| values.join("\n").trim_end().to_string();
    let defaults: Vec<(String, String)> = defaults
        .into_iter()
        .map(|(key, values)| (key, join(values)))
        .collect();
    Ok(sections
        .into_iter()
        .map(|(section, options)| {
            let mut out: Vec<(String, Raw)> = options
                .into_iter()
                .map(|(key, values)| (key, Raw::Ini(join(values))))
                .collect();
            for (key, value) in &defaults {
                if !out.iter().any(|(existing, _)| existing == key) {
                    out.push((key.clone(), Raw::Ini(value.clone())));
                }
            }
            (section, out)
        })
        .collect())
}

// Python's `repr` of a string.
pub fn py_repr(text: &str) -> String {
    let quote = if text.contains('\'') && !text.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::with_capacity(text.len() + 2);
    out.push(quote);
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == quote => {
                out.push('\\');
                out.push(c);
            }
            c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                out.push_str(&format!("\\x{:02x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push(quote);
    out
}

fn toml_repr(value: &Value) -> String {
    match value {
        Value::String(text) => py_repr(text),
        Value::Boolean(true) => "True".to_string(),
        Value::Boolean(false) => "False".to_string(),
        other => other.to_string(),
    }
}

// Python's `int(text)`.
fn py_int(text: &str) -> Option<i64> {
    let text = text.trim();
    let (sign, digits) = match text.strip_prefix('-') {
        Some(rest) => (-1, rest),
        None => (1, text.strip_prefix('+').unwrap_or(text)),
    };
    if digits.is_empty()
        || digits.starts_with('_')
        || digits.ends_with('_')
        || digits.contains("__")
        || !digits.chars().all(|c| c.is_ascii_digit() || c == '_')
    {
        return None;
    }
    digits
        .replace('_', "")
        .parse::<i64>()
        .ok()
        .map(|n| sign * n)
}

// Python's `float(text)`.
fn py_float(text: &str) -> Option<f64> {
    let text = text.trim();
    let lower = text.to_ascii_lowercase();
    let unsigned = lower.trim_start_matches(['+', '-']);
    if matches!(unsigned, "inf" | "infinity" | "nan") {
        return lower.parse().ok();
    }
    if text.contains("__") || text.starts_with('_') || text.ends_with('_') {
        return None;
    }
    text.replace('_', "").parse().ok()
}

fn convert(section: &str, option: &str, kind: &Kind, raw: &Raw) -> Result<Setting, String> {
    match raw {
        Raw::Toml(value) => convert_toml(section, option, kind, value),
        Raw::Ini(value) => convert_ini(section, option, kind, value),
    }
}

fn convert_ini(section: &str, option: &str, kind: &Kind, value: &str) -> Result<Setting, String> {
    let value = substitute_variables(value)?;
    Ok(match kind {
        Boolean => match value.to_lowercase().as_str() {
            "1" | "yes" | "true" | "on" => Setting::Boolean(true),
            "0" | "no" | "false" | "off" => Setting::Boolean(false),
            _ => return Err(format!("Not a boolean: {value}")),
        },
        Integer => Setting::Integer(py_int(&value).ok_or_else(|| {
            format!(
                "invalid literal for int() with base 10: {}",
                py_repr(&value)
            )
        })?),
        Float => Setting::Float(
            py_float(&value)
                .ok_or_else(|| format!("could not convert string to float: {}", py_repr(&value)))?,
        ),
        Text => Setting::Text(value),
        File => Setting::Text(expand_user(&value)),
        List => Setting::List(
            value
                .split('\n')
                .flat_map(|line| line.split(','))
                .map(str::trim)
                .filter(|item| !item.is_empty())
                .map(str::to_string)
                .collect(),
        ),
        RegexList => Setting::List(process_regexlist(
            section,
            option,
            value.lines().map(str::to_string).collect(),
        )?),
    })
}

fn convert_toml(
    section: &str,
    option: &str,
    kind: &Kind,
    value: &Value,
) -> Result<Setting, String> {
    let shown = toml_repr(value);
    let wrong = |wanted: &str| format!("Option [{section}]{option} is not {wanted}: {shown}");
    let cant =
        |wanted: &str| format!("Option [{section}]{option} couldn't convert to {wanted}: {shown}");
    let list = || -> Result<Vec<String>, String> {
        let Value::Array(items) = value else {
            return Err(wrong("a list"));
        };
        items
            .iter()
            .map(|item| match item {
                Value::String(text) => substitute_variables(text),
                other => Err(format!(
                    "Option [{section}]{option} is not a list of strings: {}",
                    toml_repr(other)
                )),
            })
            .collect()
    };
    Ok(match (kind, value) {
        (Boolean, Value::Boolean(value)) => Setting::Boolean(*value),
        (Boolean, Value::String(text)) => match substitute_variables(text)?.as_str() {
            "true" => Setting::Boolean(true),
            "false" => Setting::Boolean(false),
            _ => return Err(cant("a boolean")),
        },
        (Boolean, _) => return Err(wrong("a boolean")),
        (Integer, Value::Integer(value)) => Setting::Integer(*value),
        (Integer, Value::String(text)) => Setting::Integer(
            py_int(&substitute_variables(text)?).ok_or_else(|| cant("an integer"))?,
        ),
        (Integer, _) => return Err(wrong("an integer")),
        (Float, Value::Float(value)) => Setting::Float(*value),
        (Float, Value::Integer(value)) => Setting::Float(*value as f64),
        (Float, Value::String(text)) => {
            Setting::Float(py_float(&substitute_variables(text)?).ok_or_else(|| cant("a float"))?)
        }
        (Float, _) => return Err(wrong("a float")),
        (Text, Value::String(text)) => Setting::Text(substitute_variables(text)?),
        (Text, other) => Setting::Text(toml_repr(other)),
        (File, Value::String(text)) => Setting::Text(expand_user(&substitute_variables(text)?)),
        (File, _) => return Err(wrong("a string")),
        (List, _) => Setting::List(list()?),
        (RegexList, _) => Setting::List(process_regexlist(section, option, list()?)?),
    })
}

// coverage.py's `process_regexlist`.
fn process_regexlist(
    section: &str,
    option: &str,
    values: Vec<String>,
) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for value in values {
        let value = value.trim();
        if let Err(err) = pyregex::check(value) {
            return Err(format!(
                "Invalid [{section}].{option} value {}: {err}",
                py_repr(value)
            ));
        }
        if !value.is_empty() {
            out.push(value.to_string());
        }
    }
    Ok(out)
}

fn apply(
    config: &mut Config,
    also: &mut (Vec<String>, Vec<String>),
    section: &str,
    option: &str,
    setting: Setting,
    real_section: &str,
) -> Result<(), String> {
    let non_negative = |value: i64| {
        usize::try_from(value)
            .map_err(|_| format!("Option [{real_section}]{option} must not be negative: {value}"))
    };
    match (section, option, setting) {
        ("run", "data_file", Setting::Text(value)) => config.data_file = value,
        ("run", "parallel", Setting::Boolean(value)) => config.parallel = value,
        ("run", "plugins", Setting::List(value)) => config.plugins = value,
        ("run", "relative_files", Setting::Boolean(value)) => config.relative_files = value,
        ("run", "source", Setting::List(value)) => config.source = Some(value),
        ("report", "exclude_lines", Setting::List(value)) => config.exclude_list = value,
        ("report", "exclude_also", Setting::List(value)) => also.0 = value,
        ("report", "partial_branches", Setting::List(value)) => config.partial_list = value,
        ("report", "partial_branches_always", Setting::List(value)) => {
            config.partial_always_list = value;
        }
        ("report", "partial_also", Setting::List(value)) => also.1 = value,
        ("report", "fail_under", Setting::Float(value)) => config.fail_under = value,
        ("report", "format", Setting::Text(value)) => config.format = Some(value),
        ("report", "ignore_errors", Setting::Boolean(value)) => config.ignore_errors = value,
        ("report", "precision", Setting::Integer(value)) => config.precision = non_negative(value)?,
        ("report", "contexts", Setting::List(value)) => config.report_contexts = Some(value),
        ("report", "include", Setting::List(value)) => config.report_include = Some(value),
        ("report", "omit", Setting::List(value)) => config.report_omit = Some(value),
        ("report", "show_missing", Setting::Boolean(value)) => config.show_missing = value,
        ("report", "skip_covered", Setting::Boolean(value)) => config.skip_covered = value,
        ("report", "skip_empty", Setting::Boolean(value)) => config.skip_empty = value,
        ("report", "sort", Setting::Text(value)) => config.sort = Some(value),
        ("html", "extra_css", Setting::Text(value)) => config.extra_css = Some(value),
        ("html", "directory", Setting::Text(value)) => config.html_dir = value,
        ("html", "skip_covered", Setting::Boolean(value)) => config.html_skip_covered = Some(value),
        ("html", "skip_empty", Setting::Boolean(value)) => config.html_skip_empty = Some(value),
        ("html", "title", Setting::Text(value)) => config.html_title = value,
        ("html", "show_contexts", Setting::Boolean(value)) => config.show_contexts = value,
        ("xml", "output", Setting::Text(value)) => config.xml_output = value,
        ("xml", "package_depth", Setting::Integer(value)) => {
            config.xml_package_depth = non_negative(value)?;
        }
        ("json", "output", Setting::Text(value)) => config.json_output = value,
        ("json", "pretty_print", Setting::Boolean(value)) => config.json_pretty_print = value,
        ("json", "show_contexts", Setting::Boolean(value)) => config.json_show_contexts = value,
        ("lcov", "output", Setting::Text(value)) => config.lcov_output = value,
        ("lcov", "line_checksums", Setting::Boolean(value)) => config.lcov_line_checksums = value,
        _ => {}
    }
    Ok(())
}

// `os.path.expanduser`.
pub fn expand_user(path: &str) -> String {
    if path == "~" {
        return env::var("HOME").unwrap_or_else(|_| path.to_string());
    }
    match (path.strip_prefix("~/"), env::var("HOME")) {
        (Some(rest), Ok(home)) => format!("{}/{rest}", home.trim_end_matches('/')),
        _ => path.to_string(),
    }
}

static DOLLAR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\$(?:(?P<dollar>\$)|(?P<word1>\w+)|\{(?P<word2>\w+)(?:(?P<strict>\?)|-(?P<defval>[^}]*))?\})")
        .unwrap()
});

// coverage.py's `substitute_variables`: `$VAR`, `${VAR}`, `${VAR?}`, `${VAR-default}`, `$$`.
fn substitute_variables(text: &str) -> Result<String, String> {
    let mut undefined = None;
    let replaced = DOLLAR.replace_all(text, |found: &Captures| {
        if found.name("dollar").is_some() {
            return "$".to_string();
        }
        let word = found
            .name("word1")
            .or(found.name("word2"))
            .map_or("", |m| m.as_str());
        match env::var(word) {
            Ok(value) => value,
            Err(_) if found.name("strict").is_some() => {
                undefined = Some(word.to_string());
                String::new()
            }
            Err(_) => found
                .name("defval")
                .map_or(String::new(), |m| m.as_str().to_string()),
        }
    });
    match undefined {
        Some(word) => Err(format!("Variable {word} is undefined: {}", py_repr(text))),
        None => Ok(replaced.into_owned()),
    }
}
