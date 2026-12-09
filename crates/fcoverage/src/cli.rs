// coverage.py's command line, as its `optparse` parsers read it.

use crate::data::COVERAGE_VERSION;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Command {
    Combine,
    Debug,
    Erase,
    Help,
    Html,
    Json,
    Lcov,
    Report,
    Run,
    Xml,
}

impl Command {
    fn from_name(name: &str) -> Option<Command> {
        Some(match name {
            "combine" => Command::Combine,
            "debug" => Command::Debug,
            "erase" => Command::Erase,
            "help" => Command::Help,
            "html" => Command::Html,
            "json" => Command::Json,
            "lcov" => Command::Lcov,
            "report" => Command::Report,
            "run" => Command::Run,
            "xml" => Command::Xml,
            _ => return None,
        })
    }

    fn help_text(self) -> &'static str {
        match self {
            Command::Combine => include_str!("help/combine.txt"),
            Command::Debug => include_str!("help/debug.txt"),
            Command::Erase => include_str!("help/erase.txt"),
            Command::Help => include_str!("help/help.txt"),
            Command::Html => include_str!("help/html.txt"),
            Command::Json => include_str!("help/json.txt"),
            Command::Lcov => include_str!("help/lcov.txt"),
            Command::Report => include_str!("help/report.txt"),
            Command::Run => include_str!("help/run.txt"),
            Command::Xml => include_str!("help/xml.txt"),
        }
    }
}

#[derive(Default, Debug)]
pub struct Options {
    pub append: bool,
    pub contexts: Option<String>,
    pub data_file: Option<String>,
    pub debug: Option<String>,
    pub directory: Option<String>,
    pub fail_under: Option<f64>,
    pub format: Option<String>,
    pub help: bool,
    pub ignore_errors: bool,
    pub include: Option<String>,
    pub keep: bool,
    pub keep_combined: bool,
    pub omit: Option<String>,
    pub outfile: Option<String>,
    pub precision: Option<i64>,
    pub pretty_print: bool,
    pub quiet: bool,
    pub rcfile: Option<String>,
    pub show_contexts: bool,
    pub show_missing: bool,
    pub skip_covered: Option<bool>,
    pub skip_empty: bool,
    pub sort: Option<String>,
    pub title: Option<String>,
    pub version: bool,
}

#[derive(Clone, Copy)]
enum Value {
    Flag,
    Text,
    Float,
    Int,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Dest {
    Append,
    Contexts,
    DataFile,
    Debug,
    Directory,
    FailUnder,
    Format,
    Help,
    IgnoreErrors,
    Include,
    Keep,
    KeepCombined,
    Omit,
    Outfile,
    Precision,
    PrettyPrint,
    Quiet,
    Rcfile,
    ShowContexts,
    ShowMissing,
    SkipCovered,
    NoSkipCovered,
    SkipEmpty,
    Sort,
    Title,
    Version,
}

struct Spec {
    short: Option<char>,
    long: Option<&'static str>,
    dest: Dest,
    value: Value,
}

const fn spec(short: Option<char>, long: Option<&'static str>, dest: Dest, value: Value) -> Spec {
    Spec {
        short,
        long,
        dest,
        value,
    }
}

const APPEND: Spec = spec(Some('a'), Some("--append"), Dest::Append, Value::Flag);
const CONTEXTS: Spec = spec(None, Some("--contexts"), Dest::Contexts, Value::Text);
const DATA_FILE: Spec = spec(None, Some("--data-file"), Dest::DataFile, Value::Text);
const DEBUG: Spec = spec(None, Some("--debug"), Dest::Debug, Value::Text);
const DIRECTORY: Spec = spec(Some('d'), Some("--directory"), Dest::Directory, Value::Text);
const FAIL_UNDER: Spec = spec(None, Some("--fail-under"), Dest::FailUnder, Value::Float);
const FORMAT: Spec = spec(None, Some("--format"), Dest::Format, Value::Text);
const HELP: Spec = spec(Some('h'), Some("--help"), Dest::Help, Value::Flag);
const IGNORE_ERRORS: Spec = spec(
    Some('i'),
    Some("--ignore-errors"),
    Dest::IgnoreErrors,
    Value::Flag,
);
const INCLUDE: Spec = spec(None, Some("--include"), Dest::Include, Value::Text);
const KEEP: Spec = spec(None, Some("--keep"), Dest::Keep, Value::Flag);
const KEEP_COMBINED: Spec = spec(
    None,
    Some("--keep-combined"),
    Dest::KeepCombined,
    Value::Flag,
);
const OMIT: Spec = spec(None, Some("--omit"), Dest::Omit, Value::Text);
const OUTFILE: Spec = spec(Some('o'), None, Dest::Outfile, Value::Text);
const PRECISION: Spec = spec(None, Some("--precision"), Dest::Precision, Value::Int);
const PRETTY_PRINT: Spec = spec(None, Some("--pretty-print"), Dest::PrettyPrint, Value::Flag);
const QUIET: Spec = spec(Some('q'), Some("--quiet"), Dest::Quiet, Value::Flag);
const RCFILE: Spec = spec(None, Some("--rcfile"), Dest::Rcfile, Value::Text);
const SHOW_CONTEXTS: Spec = spec(
    None,
    Some("--show-contexts"),
    Dest::ShowContexts,
    Value::Flag,
);
const SHOW_MISSING: Spec = spec(
    Some('m'),
    Some("--show-missing"),
    Dest::ShowMissing,
    Value::Flag,
);
const SKIP_COVERED: Spec = spec(None, Some("--skip-covered"), Dest::SkipCovered, Value::Flag);
const NO_SKIP_COVERED: Spec = spec(
    None,
    Some("--no-skip-covered"),
    Dest::NoSkipCovered,
    Value::Flag,
);
const SKIP_EMPTY: Spec = spec(None, Some("--skip-empty"), Dest::SkipEmpty, Value::Flag);
const SORT: Spec = spec(None, Some("--sort"), Dest::Sort, Value::Text);
const TITLE: Spec = spec(None, Some("--title"), Dest::Title, Value::Text);
const VERSION: Spec = spec(None, Some("--version"), Dest::Version, Value::Flag);

fn specs(command: Option<Command>) -> Vec<&'static Spec> {
    let global = [&DEBUG, &HELP, &RCFILE];
    let own: Vec<&'static Spec> = match command {
        None => return vec![&HELP, &VERSION],
        Some(Command::Combine) => vec![&APPEND, &DATA_FILE, &KEEP, &QUIET],
        Some(Command::Debug | Command::Help | Command::Run) => vec![],
        Some(Command::Erase) => vec![&DATA_FILE],
        Some(Command::Html) => vec![
            &CONTEXTS,
            &DIRECTORY,
            &DATA_FILE,
            &FAIL_UNDER,
            &IGNORE_ERRORS,
            &INCLUDE,
            &KEEP_COMBINED,
            &OMIT,
            &PRECISION,
            &QUIET,
            &SHOW_CONTEXTS,
            &SKIP_COVERED,
            &NO_SKIP_COVERED,
            &SKIP_EMPTY,
            &TITLE,
        ],
        Some(Command::Json) => vec![
            &CONTEXTS,
            &DATA_FILE,
            &FAIL_UNDER,
            &IGNORE_ERRORS,
            &INCLUDE,
            &KEEP_COMBINED,
            &OMIT,
            &OUTFILE,
            &PRETTY_PRINT,
            &QUIET,
            &SHOW_CONTEXTS,
        ],
        Some(Command::Lcov) => vec![
            &DATA_FILE,
            &FAIL_UNDER,
            &IGNORE_ERRORS,
            &INCLUDE,
            &KEEP_COMBINED,
            &OUTFILE,
            &OMIT,
            &QUIET,
        ],
        Some(Command::Report) => vec![
            &CONTEXTS,
            &DATA_FILE,
            &FAIL_UNDER,
            &FORMAT,
            &IGNORE_ERRORS,
            &INCLUDE,
            &KEEP_COMBINED,
            &OMIT,
            &PRECISION,
            &SORT,
            &SHOW_MISSING,
            &SKIP_COVERED,
            &NO_SKIP_COVERED,
            &SKIP_EMPTY,
        ],
        Some(Command::Xml) => vec![
            &DATA_FILE,
            &FAIL_UNDER,
            &IGNORE_ERRORS,
            &INCLUDE,
            &KEEP_COMBINED,
            &OMIT,
            &OUTFILE,
            &QUIET,
            &SKIP_EMPTY,
        ],
    };
    let mut all = own;
    all.extend(global);
    all
}

pub enum Parsed {
    // Print this to stdout, then the documentation line; exit 0.
    Help(String),
    // Print this to stderr with the usage hint; exit 1.
    Error(String),
    Run(Command, Box<Options>, Vec<String>),
}

pub fn version_line() -> String {
    format!(
        "fcoverage, version {} (coverage.py {COVERAGE_VERSION} reports)",
        env!("CARGO_PKG_VERSION")
    )
}

pub fn doc_line() -> String {
    format!("Full documentation is at https://coverage.readthedocs.io/en/{COVERAGE_VERSION}")
}

fn topic(name: &str) -> String {
    match name {
        "help" => include_str!("help/topic.txt").replace("{version}", &version_line()),
        "version" => version_line(),
        _ => format!("Don't know topic {}", crate::config::py_repr(name)),
    }
}

pub fn parse(argv: &[String]) -> Parsed {
    let Some(first) = argv.first() else {
        return Parsed::Help(format!(
            "Fast coverage.py reports, {}.\nUse 'fcoverage help' for help.",
            version_line()
        ));
    };
    let (command, rest) = if first.starts_with('-') {
        (None, argv)
    } else {
        match Command::from_name(first) {
            Some(command) => (Some(command), &argv[1..]),
            None => {
                return Parsed::Error(format!(
                    "Unknown command: {}",
                    crate::config::py_repr(first)
                ));
            }
        }
    };
    if command == Some(Command::Run) || command == Some(Command::Debug) {
        return Parsed::Run(command.unwrap(), Box::default(), rest.to_vec());
    }
    let (options, args) = match parse_options(command, rest) {
        Ok(parsed) => parsed,
        Err(message) => return Parsed::Error(message),
    };
    if options.help {
        return Parsed::Help(match command {
            None => topic("help"),
            Some(command) => format!("{}\n", command.help_text().trim_end()),
        });
    }
    if command == Some(Command::Help) {
        if args.is_empty() {
            return Parsed::Help(topic("help"));
        }
        let mut shown = Vec::new();
        for arg in &args {
            match Command::from_name(arg) {
                Some(command) => shown.push(format!("{}\n", command.help_text().trim_end())),
                None => shown.push(topic(arg)),
            }
        }
        return Parsed::Help(shown.join(&format!("\n{}\n", doc_line())));
    }
    if options.version {
        return Parsed::Help(topic("version"));
    }
    match command {
        Some(command) => Parsed::Run(command, Box::new(options), args),
        None => Parsed::Help(topic("help")),
    }
}

fn parse_options(
    command: Option<Command>,
    argv: &[String],
) -> Result<(Options, Vec<String>), String> {
    let specs = specs(command);
    let mut options = Options::default();
    let mut i = 0;
    while i < argv.len() {
        let arg = &argv[i];
        i += 1;
        if arg == "--" {
            return Ok((options, argv[i..].to_vec()));
        }
        if let Some(long) = arg.strip_prefix("--") {
            let (name, inline) = match long.split_once('=') {
                Some((name, value)) => (format!("--{name}"), Some(value.to_string())),
                None => (arg.clone(), None),
            };
            let spec = match_long(&specs, &name)?;
            let shown = spec.long.unwrap();
            let value = match spec.value {
                Value::Flag => {
                    if inline.is_some() {
                        return Err(format!("{shown} option does not take a value"));
                    }
                    None
                }
                _ => match inline {
                    Some(value) => Some(value),
                    None if i < argv.len() => {
                        i += 1;
                        Some(argv[i - 1].clone())
                    }
                    None => return Err(format!("{shown} option requires 1 argument")),
                },
            };
            store(&mut options, spec, shown, value)?;
        } else if arg.len() > 1 && arg.starts_with('-') {
            let chars: Vec<char> = arg[1..].chars().collect();
            let mut j = 0;
            while j < chars.len() {
                let c = chars[j];
                j += 1;
                let shown = format!("-{c}");
                let Some(spec) = specs.iter().find(|s| s.short == Some(c)) else {
                    return Err(format!("no such option: {shown}"));
                };
                let value = match spec.value {
                    Value::Flag => None,
                    _ => {
                        if j < chars.len() {
                            let rest: String = chars[j..].iter().collect();
                            j = chars.len();
                            Some(rest)
                        } else if i < argv.len() {
                            i += 1;
                            Some(argv[i - 1].clone())
                        } else {
                            return Err(format!("{shown} option requires 1 argument"));
                        }
                    }
                };
                store(&mut options, spec, &shown, value)?;
            }
        } else {
            return Ok((options, argv[i - 1..].to_vec()));
        }
    }
    Ok((options, Vec::new()))
}

fn match_long<'a>(specs: &[&'a Spec], name: &str) -> Result<&'a Spec, String> {
    if let Some(spec) = specs.iter().find(|s| s.long == Some(name)) {
        return Ok(spec);
    }
    let mut candidates: Vec<&Spec> = specs
        .iter()
        .copied()
        .filter(|s| s.long.is_some_and(|long| long.starts_with(name)))
        .collect();
    match candidates.len() {
        0 => Err(format!("no such option: {name}")),
        1 => Ok(candidates[0]),
        _ => {
            candidates.sort_by_key(|s| s.long);
            let names: Vec<&str> = candidates.iter().filter_map(|s| s.long).collect();
            Err(format!("ambiguous option: {name} ({}?)", names.join(", ")))
        }
    }
}

fn store(
    options: &mut Options,
    spec: &Spec,
    shown: &str,
    value: Option<String>,
) -> Result<(), String> {
    let text = || value.clone().unwrap_or_default();
    let repr = |v: &str| crate::config::py_repr(v);
    match spec.dest {
        Dest::Append => options.append = true,
        Dest::Contexts => options.contexts = Some(text()),
        Dest::DataFile => options.data_file = Some(text()),
        Dest::Debug => options.debug = Some(text()),
        Dest::Directory => options.directory = Some(text()),
        Dest::FailUnder => {
            let v = text();
            let parsed = v
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|_| !v.trim().is_empty() && !v.contains("__"));
            options.fail_under = Some(parsed.ok_or_else(|| {
                format!("option {shown}: invalid floating-point value: {}", repr(&v))
            })?);
        }
        Dest::Format => options.format = Some(text()),
        Dest::Help => options.help = true,
        Dest::IgnoreErrors => options.ignore_errors = true,
        Dest::Include => options.include = Some(text()),
        Dest::Keep => options.keep = true,
        Dest::KeepCombined => options.keep_combined = true,
        Dest::Omit => options.omit = Some(text()),
        Dest::Outfile => options.outfile = Some(text()),
        Dest::Precision => {
            let v = text();
            options.precision = Some(
                v.trim()
                    .parse::<i64>()
                    .map_err(|_| format!("option {shown}: invalid integer value: {}", repr(&v)))?,
            );
        }
        Dest::PrettyPrint => options.pretty_print = true,
        Dest::Quiet => options.quiet = true,
        Dest::Rcfile => options.rcfile = Some(text()),
        Dest::ShowContexts => options.show_contexts = true,
        Dest::ShowMissing => options.show_missing = true,
        Dest::SkipCovered => options.skip_covered = Some(true),
        Dest::NoSkipCovered => options.skip_covered = Some(false),
        Dest::SkipEmpty => options.skip_empty = true,
        Dest::Sort => options.sort = Some(text()),
        Dest::Title => options.title = Some(text()),
        Dest::Version => options.version = true,
    }
    Ok(())
}

// `unshell_list`: None for a missing or empty value.
pub fn unshell_list(value: &Option<String>) -> Option<Vec<String>> {
    value
        .as_deref()
        .filter(|v| !v.is_empty())
        .map(|v| v.split(',').map(str::to_string).collect())
}
