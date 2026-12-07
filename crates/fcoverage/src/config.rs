//! coverage.py configuration, as far as `coverage xml` and `coverage json` read it.
//!
//! Every option coverage.py knows is listed in `OPTIONS`. One that would change
//! the XML report and that fcoverage doesn't implement is an error, not a
//! silent difference.

use std::env;
use std::fs;
use std::path::Path;
use std::sync::LazyLock;

use regex::{Captures, Regex};
use toml::{Table, Value};

pub struct Config {
    pub data_file: String,
    pub exclude_list: Vec<String>,
    pub partial_list: Vec<String>,
    pub partial_always_list: Vec<String>,
    pub ignore_errors: bool,
    pub report_include: Vec<String>,
    pub report_omit: Vec<String>,
    pub skip_empty: bool,
    pub fail_under: f64,
    pub precision: usize,
    pub xml_output: String,
    pub xml_package_depth: usize,
    pub json_output: String,
    pub json_pretty_print: bool,
    pub json_show_contexts: bool,
}

impl Default for Config {
    fn default() -> Self {
        let strings = |items: &[&str]| items.iter().map(|s| s.to_string()).collect();
        Config {
            data_file: ".coverage".to_string(),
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
            ignore_errors: false,
            report_include: Vec::new(),
            report_omit: Vec::new(),
            skip_empty: false,
            fail_under: 0.0,
            precision: 0,
            xml_output: "coverage.xml".to_string(),
            xml_package_depth: 99,
            json_output: "coverage.json".to_string(),
            json_pretty_print: false,
            json_show_contexts: false,
        }
    }
}

enum Kind {
    Boolean,
    Integer,
    Float,
    Text,
    List,
}

enum Effect {
    /// Read into `Config`.
    Used,
    /// Has no bearing on `coverage xml` or `coverage json`.
    Unrelated,
    /// Changes the reports in a way fcoverage doesn't implement; allowed
    /// only at the value that leaves the report alone.
    Unsupported,
}

use Effect::{Unrelated, Unsupported, Used};
use Kind::{Boolean, Float, Integer, List, Text};

/// coverage.py's `CONFIG_FILE_OPTIONS`.
const OPTIONS: &[(&str, &str, Kind, Effect)] = &[
    ("run", "branch", Boolean, Unrelated),
    ("run", "command_line", Text, Unrelated),
    ("run", "concurrency", List, Unrelated),
    ("run", "context", Text, Unrelated),
    ("run", "core", Text, Unrelated),
    ("run", "cover_pylib", Boolean, Unrelated),
    ("run", "data_file", Text, Used),
    ("run", "debug", List, Unrelated),
    ("run", "debug_file", Text, Unrelated),
    ("run", "disable_warnings", List, Unrelated),
    ("run", "dynamic_context", Text, Unrelated),
    ("run", "parallel", Boolean, Unrelated),
    ("run", "patch", List, Unrelated),
    ("run", "plugins", List, Unsupported),
    ("run", "relative_files", Boolean, Unsupported),
    ("run", "include", List, Unrelated),
    ("run", "omit", List, Unrelated),
    ("run", "sigterm", Boolean, Unrelated),
    ("run", "source", List, Unsupported),
    ("run", "source_pkgs", List, Unrelated),
    ("run", "source_dirs", List, Unrelated),
    ("run", "timid", Boolean, Unrelated),
    ("run", "_crash", Text, Unrelated),
    ("report", "exclude_lines", List, Used),
    ("report", "exclude_also", List, Used),
    ("report", "fail_under", Float, Used),
    ("report", "format", Text, Unrelated),
    ("report", "ignore_errors", Boolean, Used),
    ("report", "include_namespace_packages", Boolean, Unrelated),
    ("report", "partial_branches_always", List, Used),
    ("report", "partial_branches", List, Used),
    ("report", "partial_also", List, Used),
    ("report", "precision", Integer, Used),
    ("report", "contexts", List, Unsupported),
    ("report", "include", List, Used),
    ("report", "omit", List, Used),
    ("report", "show_missing", Boolean, Unrelated),
    ("report", "skip_covered", Boolean, Unrelated),
    ("report", "skip_empty", Boolean, Used),
    ("report", "sort", Text, Unrelated),
    ("html", "extra_css", Text, Unrelated),
    ("html", "directory", Text, Unrelated),
    ("html", "skip_covered", Boolean, Unrelated),
    ("html", "skip_empty", Boolean, Unrelated),
    ("html", "title", Text, Unrelated),
    ("html", "show_contexts", Boolean, Unrelated),
    ("xml", "output", Text, Used),
    ("xml", "package_depth", Integer, Used),
    ("json", "output", Text, Used),
    ("json", "pretty_print", Boolean, Used),
    ("json", "show_contexts", Boolean, Used),
    ("lcov", "output", Text, Unrelated),
    ("lcov", "line_checksums", Boolean, Unrelated),
];

enum Setting {
    Boolean(bool),
    Integer(i64),
    Float(f64),
    Text(String),
    List(Vec<String>),
}

/// Finds and reads the configuration the way `read_coverage_config` does.
pub fn load(cwd: &Path, rcfile: Option<&str>) -> Result<Config, String> {
    if env::var_os("COVERAGE_FORCE_CONFIG").is_some_and(|value| !value.is_empty()) {
        return Err("COVERAGE_FORCE_CONFIG is not supported".to_string());
    }
    let rcfile = rcfile
        .map(str::to_string)
        .or_else(|| {
            env::var("COVERAGE_RCFILE")
                .ok()
                .filter(|value| !value.is_empty())
        })
        .filter(|name| name != ".coveragerc");

    let mut config = Config::default();
    let mut also = (Vec::new(), Vec::new());
    match rcfile {
        Some(name) => {
            if !read_toml(&cwd.join(&name), &name, true, &mut config, &mut also)? {
                return Err(format!("Couldn't read '{name}' as a config file"));
            }
        }
        None => 'found: {
            if cwd.join(".coveragerc").exists() {
                return Err(unsupported_ini(".coveragerc"));
            }
            if read_toml(
                &cwd.join(".coveragerc.toml"),
                ".coveragerc.toml",
                true,
                &mut config,
                &mut also,
            )? {
                break 'found;
            }
            for name in ["setup.cfg", "tox.ini"] {
                let has_settings = fs::read_to_string(cwd.join(name))
                    .is_ok_and(|text| text.lines().any(|line| line.starts_with("[coverage:")));
                if has_settings {
                    return Err(unsupported_ini(name));
                }
            }
            read_toml(
                &cwd.join("pyproject.toml"),
                "pyproject.toml",
                false,
                &mut config,
                &mut also,
            )?;
        }
    }
    if let Some(data_file) = env::var("COVERAGE_FILE")
        .ok()
        .filter(|value| !value.is_empty())
    {
        config.data_file = data_file;
    }
    config.exclude_list.extend(also.0);
    config.partial_list.extend(also.1);
    Ok(config)
}

fn unsupported_ini(name: &str) -> String {
    format!(
        "coverage.py would read its settings from {name}, but fcoverage only reads TOML \
         (pyproject.toml, .coveragerc.toml, or --rcfile FILE.toml)"
    )
}

/// Reads one TOML file. Returns whether it held any coverage settings (or, for
/// a file that is ours alone, whether it could be read at all).
fn read_toml(
    path: &Path,
    name: &str,
    our_file: bool,
    config: &mut Config,
    also: &mut (Vec<String>, Vec<String>),
) -> Result<bool, String> {
    if path.extension().is_none_or(|extension| extension != "toml") {
        return Err(unsupported_ini(name));
    }
    let Ok(text) = fs::read_to_string(path) else {
        return Ok(false);
    };
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let data: Table = text
        .parse()
        .map_err(|err| format!("Couldn't read config file {name}: {err}"))?;
    let invalid = |msg: String| format!("Couldn't read config file {name}: {msg}");

    let mut any_set = false;
    let mut known_sections: Vec<(&str, String, &Table)> = Vec::new();
    for (section, option, kind, effect) in OPTIONS {
        let Some((real_section, table)) = find_section(&data, section, our_file) else {
            continue;
        };
        if !known_sections.iter().any(|(known, ..)| known == section) {
            known_sections.push((section, real_section.clone(), table));
        }
        let Some(value) = table.get(*option) else {
            continue;
        };
        any_set = true;
        let setting = convert(&real_section, option, kind, value).map_err(invalid)?;
        match effect {
            Used => {
                apply(config, also, section, option, setting, &real_section).map_err(invalid)?
            }
            Unrelated => {}
            Unsupported => {
                let is_default = match &setting {
                    Setting::Boolean(value) => !value,
                    Setting::List(items) => items.is_empty(),
                    _ => false,
                };
                if !is_default {
                    return Err(format!(
                        "[{real_section}] {option} in {name} changes the report and \
                         fcoverage doesn't implement it"
                    ));
                }
            }
        }
    }
    for (section, real_section, table) in known_sections {
        for unknown in table.keys() {
            if !OPTIONS
                .iter()
                .any(|(s, option, ..)| *s == section && option == unknown)
            {
                eprintln!(
                    "fcoverage warning: Unrecognized option '[{real_section}] {unknown}=' in config file {name}"
                );
            }
        }
    }
    if find_section(&data, "paths", our_file).is_some_and(|(_, paths)| !paths.is_empty()) {
        return Err(format!(
            "[paths] in {name} remaps file names and fcoverage doesn't implement it"
        ));
    }
    Ok(our_file || any_set)
}

/// coverage.py's `TomlConfigParser._get_section`.
fn find_section<'a>(data: &'a Table, section: &str, our_file: bool) -> Option<(String, &'a Table)> {
    let prefixes: &[&str] = if our_file {
        &["tool.coverage.", ""]
    } else {
        &["tool.coverage."]
    };
    prefixes.iter().find_map(|prefix| {
        let real_section = format!("{prefix}{section}");
        let mut table = data;
        for part in real_section.split('.') {
            table = table.get(part)?.as_table()?;
        }
        Some((real_section, table))
    })
}

fn convert(section: &str, option: &str, kind: &Kind, value: &Value) -> Result<Setting, String> {
    let wrong = |wanted: &str| format!("Option [{section}]{option} is not {wanted}: {value}");
    let substituted = |text: &str| substitute_variables(text);
    Ok(match (kind, value) {
        (Boolean, Value::Boolean(value)) => Setting::Boolean(*value),
        (Boolean, Value::String(text)) => match substituted(text)?.as_str() {
            "true" => Setting::Boolean(true),
            "false" => Setting::Boolean(false),
            _ => {
                return Err(format!(
                    "Option [{section}]{option} couldn't convert to a boolean: {value}"
                ));
            }
        },
        (Boolean, _) => return Err(wrong("a boolean")),
        (Integer, Value::Integer(value)) => Setting::Integer(*value),
        (Integer, Value::String(text)) => {
            Setting::Integer(substituted(text)?.trim().parse().map_err(|_| {
                format!("Option [{section}]{option} couldn't convert to an integer: {value}")
            })?)
        }
        (Integer, _) => return Err(wrong("an integer")),
        (Float, Value::Float(value)) => Setting::Float(*value),
        (Float, Value::Integer(value)) => Setting::Float(*value as f64),
        (Float, Value::String(text)) => {
            Setting::Float(substituted(text)?.trim().parse().map_err(|_| {
                format!("Option [{section}]{option} couldn't convert to a float: {value}")
            })?)
        }
        (Float, _) => return Err(wrong("a float")),
        (Text, Value::String(text)) => Setting::Text(substituted(text)?),
        (Text, _) => return Err(wrong("a string")),
        (List, Value::Array(items)) => Setting::List(
            items
                .iter()
                .map(|item| match item {
                    Value::String(text) => substituted(text),
                    _ => Err(wrong("a list of strings")),
                })
                .collect::<Result<_, _>>()?,
        ),
        (List, _) => return Err(wrong("a list")),
    })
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
        ("run", "data_file", Setting::Text(value)) => config.data_file = expand_user(&value),
        ("report", "exclude_lines", Setting::List(value)) => config.exclude_list = value,
        ("report", "exclude_also", Setting::List(value)) => also.0 = value,
        ("report", "partial_branches", Setting::List(value)) => config.partial_list = value,
        ("report", "partial_branches_always", Setting::List(value)) => {
            config.partial_always_list = value;
        }
        ("report", "partial_also", Setting::List(value)) => also.1 = value,
        ("report", "fail_under", Setting::Float(value)) => config.fail_under = value,
        ("report", "ignore_errors", Setting::Boolean(value)) => config.ignore_errors = value,
        ("report", "precision", Setting::Integer(value)) => config.precision = non_negative(value)?,
        ("report", "include", Setting::List(value)) => config.report_include = value,
        ("report", "omit", Setting::List(value)) => config.report_omit = value,
        ("report", "skip_empty", Setting::Boolean(value)) => config.skip_empty = value,
        ("xml", "output", Setting::Text(value)) => config.xml_output = expand_user(&value),
        ("xml", "package_depth", Setting::Integer(value)) => {
            config.xml_package_depth = non_negative(value)?;
        }
        ("json", "output", Setting::Text(value)) => config.json_output = expand_user(&value),
        ("json", "pretty_print", Setting::Boolean(value)) => config.json_pretty_print = value,
        ("json", "show_contexts", Setting::Boolean(value)) => config.json_show_contexts = value,
        _ => unreachable!("every Used option has an arm with its declared kind"),
    }
    Ok(())
}

fn expand_user(path: &str) -> String {
    match (path.strip_prefix("~/"), env::var("HOME")) {
        (Some(rest), Ok(home)) => format!("{home}/{rest}"),
        _ => path.to_string(),
    }
}

static DOLLAR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\$(?:(?P<dollar>\$)|(?P<word1>\w+)|\{(?P<word2>\w+)(?:(?P<strict>\?)|-(?P<defval>[^}]*))?\})")
        .unwrap()
});

/// coverage.py's `substitute_variables`: `$VAR`, `${VAR}`, `${VAR?}`, `${VAR-default}`, `$$`.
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
        Some(word) => Err(format!("Variable {word} is undefined: {text:?}")),
        None => Ok(replaced.into_owned()),
    }
}
