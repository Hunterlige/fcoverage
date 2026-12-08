// coverage.py's `misc.Hasher`: SHA3-256 over a typed serialization of Python
// values, and the configuration fingerprint `IncrementalChecker` compares.

use std::env;

use sha3::{Digest, Sha3_256};

use crate::config::{Config, Setting};
use crate::json::float_repr;

pub enum Py<'a> {
    None,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(&'a str),
    Bytes(&'a [u8]),
    List(Vec<Py<'a>>),
    Tuple(Vec<Py<'a>>),
    // Already in sorted key order.
    Dict(Vec<(Py<'a>, Py<'a>)>),
    // Already sorted.
    Set(Vec<Py<'a>>),
    // An object with no hashable attributes: only its type counts.
    Opaque(&'static str),
}

pub struct Hasher(Sha3_256);

impl Hasher {
    pub fn new() -> Hasher {
        Hasher(Sha3_256::new())
    }

    fn raw(&mut self, bytes: &[u8]) {
        self.0.update(bytes);
    }

    pub fn update(&mut self, value: &Py) {
        let class = match value {
            Py::None => "<class 'NoneType'>",
            Py::Bool(_) => "<class 'bool'>",
            Py::Int(_) => "<class 'int'>",
            Py::Float(_) => "<class 'float'>",
            Py::Str(_) => "<class 'str'>",
            Py::Bytes(_) => "<class 'bytes'>",
            Py::List(_) => "<class 'list'>",
            Py::Tuple(_) => "<class 'tuple'>",
            Py::Dict(_) => "<class 'dict'>",
            Py::Set(_) => "<class 'set'>",
            Py::Opaque(class) => class,
        };
        self.raw(class.as_bytes());
        match value {
            Py::None | Py::Opaque(_) => {}
            Py::Bool(b) => self.raw(if *b { b"True" } else { b"False" }),
            Py::Int(i) => self.raw(i.to_string().as_bytes()),
            Py::Float(f) => {
                let mut text = String::new();
                float_repr(*f, &mut text);
                self.raw(text.as_bytes());
            }
            Py::Str(s) => {
                self.raw(format!("{}:", s.chars().count()).as_bytes());
                self.raw(s.as_bytes());
            }
            Py::Bytes(b) => {
                self.raw(format!("{}:", b.len()).as_bytes());
                self.raw(b);
            }
            Py::List(items) | Py::Tuple(items) | Py::Set(items) => {
                for item in items {
                    self.update(item);
                }
            }
            Py::Dict(items) => {
                for (key, value) in items {
                    self.update(key);
                    self.update(value);
                }
            }
        }
        self.raw(b".");
    }

    pub fn str(&mut self, s: &str) {
        self.update(&Py::Str(s));
    }

    pub fn hexdigest(self, len: usize) -> String {
        let digest = self.0.finalize();
        let mut out = String::with_capacity(64);
        for byte in digest {
            out.push_str(&format!("{byte:02x}"));
        }
        out.truncate(len);
        out
    }
}

pub fn sha3_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(64);
    for byte in Sha3_256::digest(bytes) {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

// `CoverageConfig.CONFIG_FILE_OPTIONS`.
const CONFIG_FILE_OPTIONS: &[(&str, &str, &str)] = &[
    ("branch", "run:branch", "boolean"),
    ("command_line", "run:command_line", ""),
    ("concurrency", "run:concurrency", "list"),
    ("context", "run:context", ""),
    ("core", "run:core", ""),
    ("cover_pylib", "run:cover_pylib", "boolean"),
    ("data_file", "run:data_file", "file"),
    ("debug", "run:debug", "list"),
    ("debug_file", "run:debug_file", "file"),
    ("disable_warnings", "run:disable_warnings", "list"),
    ("dynamic_context", "run:dynamic_context", ""),
    ("parallel", "run:parallel", "boolean"),
    ("patch", "run:patch", "list"),
    ("plugins", "run:plugins", "list"),
    ("relative_files", "run:relative_files", "boolean"),
    ("run_include", "run:include", "list"),
    ("run_omit", "run:omit", "list"),
    ("sigterm", "run:sigterm", "boolean"),
    ("source", "run:source", "list"),
    ("source_pkgs", "run:source_pkgs", "list"),
    ("source_dirs", "run:source_dirs", "list"),
    ("timid", "run:timid", "boolean"),
    ("_crash", "run:_crash", ""),
    ("exclude_list", "report:exclude_lines", "regexlist"),
    ("exclude_also", "report:exclude_also", "regexlist"),
    ("fail_under", "report:fail_under", "float"),
    ("format", "report:format", ""),
    ("ignore_errors", "report:ignore_errors", "boolean"),
    (
        "include_namespace_packages",
        "report:include_namespace_packages",
        "boolean",
    ),
    (
        "partial_always_list",
        "report:partial_branches_always",
        "regexlist",
    ),
    ("partial_list", "report:partial_branches", "regexlist"),
    ("partial_also", "report:partial_also", "regexlist"),
    ("precision", "report:precision", "int"),
    ("report_contexts", "report:contexts", "list"),
    ("report_include", "report:include", "list"),
    ("report_omit", "report:omit", "list"),
    ("show_missing", "report:show_missing", "boolean"),
    ("skip_covered", "report:skip_covered", "boolean"),
    ("skip_empty", "report:skip_empty", "boolean"),
    ("sort", "report:sort", ""),
    ("extra_css", "html:extra_css", ""),
    ("html_dir", "html:directory", "file"),
    ("html_skip_covered", "html:skip_covered", "boolean"),
    ("html_skip_empty", "html:skip_empty", "boolean"),
    ("html_title", "html:title", ""),
    ("show_contexts", "html:show_contexts", "boolean"),
    ("xml_output", "xml:output", "file"),
    ("xml_package_depth", "xml:package_depth", "int"),
    ("json_output", "json:output", "file"),
    ("json_pretty_print", "json:pretty_print", "boolean"),
    ("json_show_contexts", "json:show_contexts", "boolean"),
    ("lcov_output", "lcov:output", "file"),
    ("lcov_line_checksums", "lcov:line_checksums", "boolean"),
];

fn strs<'a>(items: &'a [String]) -> Py<'a> {
    Py::List(items.iter().map(|s| Py::Str(s)).collect())
}

fn opt_strs<'a>(items: &'a Option<Vec<String>>) -> Py<'a> {
    items.as_deref().map_or(Py::None, strs)
}

fn or<'a>(value: Option<Py<'a>>, default: Py<'a>) -> Py<'a> {
    value.unwrap_or(default)
}

fn opt_str<'a>(value: &'a Option<String>) -> Py<'a> {
    value.as_deref().map_or(Py::None, Py::Str)
}

fn setting(value: &Setting) -> Py<'_> {
    match value {
        Setting::Boolean(b) => Py::Bool(*b),
        Setting::Integer(i) => Py::Int(*i),
        Setting::Float(f) => Py::Float(*f),
        Setting::Text(s) => Py::Str(s),
        Setting::List(items) => strs(items),
    }
}

// The configuration coverage.py's `HtmlReporter` hashes, which is every
// attribute of its `CoverageConfig` once the command line is applied.
pub fn hash_config(hasher: &mut Hasher, config: &Config) {
    let provenance = &config.provenance;
    let forced_from = provenance.forced_from.unwrap_or(provenance.settings.len());
    // A config file's value for an attribute Config doesn't keep. The
    // forced file's settings win over everything else.
    let lookup = |attr: &str, forced: bool| -> Option<Py<'_>> {
        let (_, place, _) = CONFIG_FILE_OPTIONS.iter().find(|(a, ..)| *a == attr)?;
        let (section, option) = place.split_once(':')?;
        let range = if forced {
            &provenance.settings[forced_from..]
        } else {
            &provenance.settings[..forced_from]
        };
        range
            .iter()
            .rev()
            .find(|(s, o, _)| *s == section && *o == option)
            .map(|(.., value)| setting(value))
    };
    let from_files = |attr: &str| lookup(attr, true).or_else(|| lookup(attr, false));
    let file_bool = |attr: &str| or(from_files(attr), Py::Bool(false));
    let file_list = |attr: &str| or(from_files(attr), Py::List(Vec::new()));
    let file_text = |attr: &str| or(from_files(attr), Py::None);

    let core_env = env::var("COVERAGE_CORE").ok().filter(|v| !v.is_empty());
    let core = lookup("core", true)
        .or_else(|| core_env.as_deref().map(Py::Str))
        .or_else(|| lookup("core", false))
        .unwrap_or(Py::None);
    let mut debug: Vec<String> = Vec::new();
    if let Some(Setting::List(items)) = provenance
        .settings
        .iter()
        .rev()
        .find(|(s, o, _)| *s == "run" && *o == "debug")
        .map(|(.., value)| value)
    {
        debug = items.clone();
    }
    if let Ok(debugs) = env::var("COVERAGE_DEBUG")
        && !debugs.is_empty()
    {
        debug.extend(debugs.split(',').map(|d| d.trim().to_string()));
    }
    if let Some(cli) = &provenance.cli_debug {
        debug = cli.clone();
    }
    let patch = file_list("patch");
    let subprocess = matches!(&patch, Py::List(items) if items.iter().any(|i| matches!(i, Py::Str("subprocess"))));
    let mut paths: Vec<&(String, Vec<String>)> = config.paths.iter().collect();
    paths.sort_by(|a, b| a.0.cmp(&b.0));
    let run_include = match &provenance.cli_include {
        Some(items) => strs(items),
        None => file_list("run_include"),
    };
    let run_omit = match &provenance.cli_omit {
        Some(items) => strs(items),
        None => file_list("run_omit"),
    };
    let options: Vec<Py> = CONFIG_FILE_OPTIONS
        .iter()
        .map(|(attr, place, kind)| {
            let mut items = vec![Py::Str(attr), Py::Str(place)];
            if !kind.is_empty() {
                items.push(Py::Str(kind));
            }
            Py::Tuple(items)
        })
        .collect();
    let concurrency_choices = [
        "eventlet",
        "gevent",
        "greenlet",
        "multiprocessing",
        "thread",
    ];

    let attributes: Vec<(&str, Py)> = vec![
        (
            "CONCURRENCY_CHOICES",
            Py::Set(concurrency_choices.iter().map(|s| Py::Str(s)).collect()),
        ),
        ("CONFIG_FILE_OPTIONS", Py::Tuple(options)),
        ("LIGHT_THREADS", Py::Opaque("<class 'frozenset'>")),
        ("MUST_BE_LIST", Py::Opaque("<class 'frozenset'>")),
        ("SERIALIZE_ABSPATH", Py::Opaque("<class 'frozenset'>")),
        ("_abc_impl", Py::Opaque("<class '_abc._abc_data'>")),
        (
            "_config_contents",
            provenance
                .used
                .as_ref()
                .map_or(Py::None, |(_, bytes)| Py::Bytes(bytes)),
        ),
        ("_crash", file_text("_crash")),
        ("_include", Py::None),
        ("_is_protocol", Py::Bool(false)),
        ("_is_runtime_protocol", Py::Bool(false)),
        ("_omit", Py::None),
        ("branch", file_bool("branch")),
        ("command_line", file_text("command_line")),
        ("concurrency", file_list("concurrency")),
        (
            "config_file",
            provenance
                .used
                .as_ref()
                .map_or(Py::None, |(path, _)| Py::Str(path)),
        ),
        ("config_files_attempted", strs(&provenance.attempted)),
        ("config_files_read", strs(&provenance.read)),
        ("context", file_text("context")),
        ("core", core),
        ("cover_pylib", file_bool("cover_pylib")),
        ("data_file", Py::Str(&config.data_file)),
        (
            "debug",
            Py::List(debug.iter().map(|s| Py::Str(s)).collect()),
        ),
        ("debug_file", file_text("debug_file")),
        ("disable_warnings", file_list("disable_warnings")),
        ("dynamic_context", file_text("dynamic_context")),
        ("exclude_also", file_list("exclude_also")),
        ("exclude_list", strs(&config.exclude_list)),
        ("extra_css", opt_str(&config.extra_css)),
        ("fail_under", or(from_files("fail_under"), Py::Float(0.0))),
        ("format", opt_str(&config.format)),
        ("html_dir", Py::Str(&config.html_dir)),
        (
            "html_skip_covered",
            config.html_skip_covered.map_or(Py::None, Py::Bool),
        ),
        (
            "html_skip_empty",
            config.html_skip_empty.map_or(Py::None, Py::Bool),
        ),
        ("html_title", Py::Str(&config.html_title)),
        ("ignore_errors", Py::Bool(config.ignore_errors)),
        (
            "include_namespace_packages",
            file_bool("include_namespace_packages"),
        ),
        ("json_output", Py::Str(&config.json_output)),
        ("json_pretty_print", Py::Bool(config.json_pretty_print)),
        ("json_show_contexts", Py::Bool(config.json_show_contexts)),
        ("lcov_line_checksums", Py::Bool(config.lcov_line_checksums)),
        ("lcov_output", Py::Str(&config.lcov_output)),
        ("parallel", Py::Bool(config.parallel || subprocess)),
        ("partial_also", file_list("partial_also")),
        ("partial_always_list", strs(&config.partial_always_list)),
        ("partial_list", strs(&config.partial_list)),
        ("patch", patch),
        (
            "paths",
            Py::Dict(
                paths
                    .iter()
                    .map(|(name, values)| (Py::Str(name), strs(values)))
                    .collect(),
            ),
        ),
        ("plugin_options", Py::Dict(Vec::new())),
        ("plugins", strs(&config.plugins)),
        ("precision", Py::Int(config.precision as i64)),
        ("relative_files", Py::Bool(config.relative_files)),
        ("report_contexts", opt_strs(&config.report_contexts)),
        ("report_include", opt_strs(&config.report_include)),
        ("report_omit", opt_strs(&config.report_omit)),
        ("run_include", run_include),
        ("run_omit", run_omit),
        ("show_contexts", Py::Bool(config.show_contexts)),
        ("show_missing", Py::Bool(config.show_missing)),
        ("sigterm", file_bool("sigterm")),
        ("skip_covered", Py::Bool(config.skip_covered)),
        ("skip_empty", Py::Bool(config.skip_empty)),
        ("sort", opt_str(&config.sort)),
        ("source", opt_strs(&config.source)),
        ("source_dirs", file_list("source_dirs")),
        ("source_pkgs", file_list("source_pkgs")),
        ("timid", file_bool("timid")),
        ("xml_output", Py::Str(&config.xml_output)),
        (
            "xml_package_depth",
            Py::Int(config.xml_package_depth as i64),
        ),
    ];

    hasher.raw(b"<class 'coverage.config.CoverageConfig'>");
    for (name, value) in &attributes {
        hasher.str(name);
        hasher.update(value);
    }
    hasher.raw(b".");
}
