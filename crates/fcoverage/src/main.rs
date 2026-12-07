//! fcoverage: `coverage xml` and `coverage json`, faster.

mod analysis;
mod arcs;
mod config;
mod data;
mod dump;
mod json;
mod paths;
mod pyregex;
mod regions;
mod report;
mod source;
mod statements;
mod tokens;
mod xml;

use std::env;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use rayon::prelude::*;

use analysis::{AnalysisError, FileAnalysis, Regexes};
use config::Config;
use paths::GlobMatcher;
use pyregex::LineRegex;
use report::{Measured, Results};

const COMMANDS: &str = "\
Usage: fcoverage <command> [options]

Write the report `coverage xml` or `coverage json` writes, from the same data
file and config.

Commands:
    help        Get help on using fcoverage.
    json        Create a JSON report of coverage results.
    xml         Create an XML report of coverage results.

Use \"fcoverage help <command>\" for detailed help on any command.
";

const USAGE: &str = "\
Usage: fcoverage xml [options]
       fcoverage json [options]

Write the report `coverage xml` or `coverage json` writes, from the same data
file and config.

Options:
  --data-file=INFILE    Read coverage data from this file. Defaults to '.coverage'.
                        [env: COVERAGE_FILE]
  -o OUTFILE            Write the report to this file. Defaults to 'coverage.xml'
                        or 'coverage.json'.
  --rcfile=RCFILE       Read configuration from this TOML file. Defaults to
                        'pyproject.toml'. [env: COVERAGE_RCFILE]
  --fail-under=MIN      Exit with a status of 2 if the total coverage is less than MIN.
  -i, --ignore-errors   Ignore errors while reading source files.
  --include=PAT1,PAT2   Include only files whose paths match one of these patterns.
  --omit=PAT1,PAT2      Omit files whose paths match one of these patterns.
  --skip-empty          xml only: skip files with no code.
  --pretty-print        json only: format the JSON for human readers.
  -q, --quiet           Don't print messages about what is happening.
  --dump-analysis=FILE  Debugging: write each file's analysis as JSON Lines.
  -h, --help            Show this message.
";

const EXIT_ERROR: u8 = 1;
const EXIT_FAIL_UNDER: u8 = 2;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Command {
    Xml,
    Json,
}

#[derive(Default)]
struct Options {
    command: Option<Command>,
    data_file: Option<String>,
    output: Option<String>,
    rcfile: Option<String>,
    fail_under: Option<f64>,
    ignore_errors: bool,
    include: Option<Vec<String>>,
    omit: Option<Vec<String>>,
    skip_empty: bool,
    pretty_print: bool,
    show_contexts: bool,
    quiet: bool,
    dump_analysis: Option<String>,
    help: bool,
}

fn parse_args(args: &[String]) -> Result<Options, String> {
    let mut options = Options::default();
    let mut args = args.iter();
    let command = match args.next().map(String::as_str) {
        Some("xml") => Command::Xml,
        Some("json") => Command::Json,
        Some("help") => {
            options.help = true;
            options.command = match args.next().map(String::as_str) {
                Some("xml") => Some(Command::Xml),
                Some("json") => Some(Command::Json),
                None => None,
                Some(other) => return Err(format!("Unknown command: {other:?}\n\n{COMMANDS}")),
            };
            return Ok(options);
        }
        Some("-h" | "--help") | None => {
            options.help = true;
            return Ok(options);
        }
        Some(other) => return Err(format!("Unknown command: {other:?}\n\n{COMMANDS}")),
    };
    options.command = Some(command);
    let list = |value: String| {
        value
            .split(',')
            .map(|item| item.trim().to_string())
            .collect()
    };
    while let Some(arg) = args.next() {
        let (name, inline) = match arg.split_once('=') {
            Some((name, value)) if name.starts_with("--") => (name, Some(value.to_string())),
            _ => (arg.as_str(), None),
        };
        let mut value = || {
            inline
                .clone()
                .or_else(|| args.next().cloned())
                .ok_or_else(|| format!("{name} option requires 1 argument"))
        };
        match (command, name) {
            (_, "--data-file") => options.data_file = Some(value()?),
            (_, "-o") => options.output = Some(value()?),
            (_, "--rcfile") => options.rcfile = Some(value()?),
            (_, "--fail-under") => {
                let text = value()?;
                let min = text.parse().map_err(|_| {
                    format!("option --fail-under: invalid floating-point value: {text:?}")
                })?;
                options.fail_under = Some(min);
            }
            (_, "--include") => options.include = Some(list(value()?)),
            (_, "--omit") => options.omit = Some(list(value()?)),
            (_, "-i" | "--ignore-errors") => options.ignore_errors = true,
            (Command::Xml, "--skip-empty") => options.skip_empty = true,
            (Command::Json, "--pretty-print") => options.pretty_print = true,
            (Command::Json, "--show-contexts") => options.show_contexts = true,
            (_, "-q" | "--quiet") => options.quiet = true,
            (_, "--dump-analysis") => options.dump_analysis = Some(value()?),
            (_, "-h" | "--help") => options.help = true,
            _ => return Err(format!("no such option: {arg}\n\n{USAGE}")),
        }
    }
    Ok(options)
}

/// One measured file, analyzed.
struct FileOutcome {
    /// The path as the data file recorded it.
    measured_name: String,
    /// coverage.py's `FileReporter.filename`: absolute, symlinks resolved.
    filename: String,
    outcome: Result<(FileAnalysis, Results), AnalysisError>,
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    match run(&args) {
        Ok(code) => code,
        Err(message) => {
            println!("{message}");
            ExitCode::from(EXIT_ERROR)
        }
    }
}

fn run(args: &[String]) -> Result<ExitCode, String> {
    let options = parse_args(args)?;
    let command = match (options.command, options.help) {
        (Some(command), false) => command,
        (Some(_), true) => {
            print!("{USAGE}");
            return Ok(ExitCode::SUCCESS);
        }
        (None, _) => {
            print!("{COMMANDS}");
            return Ok(ExitCode::SUCCESS);
        }
    };
    let cwd =
        env::current_dir().map_err(|err| format!("Couldn't find the current directory: {err}"))?;
    let cwd = cwd.canonicalize().unwrap_or(cwd);

    let mut config = config::load(&cwd, options.rcfile.as_deref())?;
    if let Some(data_file) = options.data_file {
        config.data_file = data_file;
    }
    if let Some(fail_under) = options.fail_under {
        config.fail_under = fail_under;
    }
    if let Some(include) = options.include {
        config.report_include = include;
    }
    if let Some(omit) = options.omit {
        config.report_omit = omit;
    }
    config.ignore_errors |= options.ignore_errors;
    config.skip_empty |= options.skip_empty;
    config.json_pretty_print |= options.pretty_print;
    config.json_show_contexts |= options.show_contexts;
    let output = options.output.unwrap_or_else(|| match command {
        Command::Xml => config.xml_output.clone(),
        Command::Json => config.json_output.clone(),
    });
    if command == Command::Json && config.json_show_contexts {
        return Err(
            "show_contexts changes the JSON report and fcoverage doesn't implement it".to_string(),
        );
    }
    if !(0.0..=100.0).contains(&config.fail_under) {
        return Err(format!(
            "fail_under={} is invalid. Must be between 0 and 100.",
            config.fail_under
        ));
    }

    if !Path::new(&config.data_file).exists() {
        return Err("No data to report.".to_string());
    }
    let data = data::read(&config.data_file)?;
    let outcomes = analyze_all(&config, &data, &cwd, command == Command::Json)?;

    if let Some(path) = &options.dump_analysis {
        dump::write(path, &outcomes).map_err(|err| format!("Couldn't write {path}: {err}"))?;
    }

    let reported = reportable(&config, &outcomes)?;
    let relative_dir = format!("{}/", cwd.to_string_lossy().trim_end_matches('/'));
    let (document, total, report_type) = match command {
        Command::Xml => {
            let (document, total) = build_xml(&config, &reported, data.has_arcs, &relative_dir);
            (document, total, "XML report")
        }
        Command::Json => {
            let (document, total) = build_json(&config, &reported, data.has_arcs, &relative_dir);
            (document, total, "JSON report")
        }
    };
    if output == "-" {
        std::io::stdout()
            .write_all(document.as_bytes())
            .map_err(|err| format!("Couldn't write the report: {err}"))?;
    } else {
        let path = PathBuf::from(&output);
        if let Some(parent) = path.parent().filter(|dir| !dir.as_os_str().is_empty()) {
            fs::create_dir_all(parent)
                .map_err(|err| format!("Couldn't create {}: {err}", parent.display()))?;
        }
        fs::write(&path, document)
            .map_err(|err| format!("Couldn't write {}: {err}", path.display()))?;
        if !options.quiet {
            eprintln!("Wrote {report_type} to {output}");
        }
    }

    if let Some(message) = fail_under_message(total, config.fail_under, config.precision) {
        println!("Coverage failure: {message}");
        return Ok(ExitCode::from(EXIT_FAIL_UNDER));
    }
    Ok(ExitCode::SUCCESS)
}

/// Analyzes every measured file the report keeps, in parallel. The result is
/// in coverage.py's reporting order.
fn analyze_all(
    config: &Config,
    data: &data::CoverageData,
    cwd: &Path,
    want_regions: bool,
) -> Result<Vec<FileOutcome>, String> {
    let regexes = Regexes {
        exclude: match config.exclude_list.as_slice() {
            [] => None,
            patterns => Some(LineRegex::new(patterns)?),
        },
        partial: LineRegex::new(
            &[
                config.partial_list.as_slice(),
                config.partial_always_list.as_slice(),
            ]
            .concat(),
        )?,
    };
    let include = match config.report_include.as_slice() {
        [] => None,
        patterns => Some(GlobMatcher::new(patterns, cwd)?),
    };
    let omit = match config.report_omit.as_slice() {
        [] => None,
        patterns => Some(GlobMatcher::new(patterns, cwd)?),
    };

    let nothing = Measured::default();
    let mut outcomes: Vec<FileOutcome> =
        data.files
            .par_iter()
            .map_init(
                || regexes.clone(),
                |regexes, (measured_name, _)| {
                    let filename = paths::abs_file(paths::source_for_file(measured_name), cwd);
                    if include
                        .as_ref()
                        .is_some_and(|matcher| !matcher.matches(&filename))
                        || omit
                            .as_ref()
                            .is_some_and(|matcher| matcher.matches(&filename))
                    {
                        return None;
                    }
                    // coverage.py looks the measurements up by the resolved name, so a
                    // file recorded through a symlink reports as never run.
                    let measured = data.files.get(&filename).unwrap_or(&nothing);
                    let outcome =
                        analysis::analyze_file(&filename, regexes, data.has_arcs, want_regions)
                            .map(|analysis| {
                                let results = report::results(&analysis, measured);
                                (analysis, results)
                            });
                    Some(FileOutcome {
                        measured_name: measured_name.clone(),
                        filename,
                        outcome,
                    })
                },
            )
            .flatten()
            .collect();
    if outcomes.is_empty() {
        return Err("No data to report.".to_string());
    }
    outcomes.sort_by(|a, b| (&a.filename, &a.measured_name).cmp(&(&b.filename, &b.measured_name)));
    Ok(outcomes)
}

/// coverage.py's `get_analysis_to_report` error policy: the files a report
/// shows, or the error that stops it.
fn reportable<'a>(
    config: &Config,
    outcomes: &'a [FileOutcome],
) -> Result<Vec<(&'a FileOutcome, &'a FileAnalysis, &'a Results)>, String> {
    let mut reported = Vec::with_capacity(outcomes.len());
    for file in outcomes {
        let filename = &file.filename;
        match &file.outcome {
            Ok((analysis, results)) => reported.push((file, analysis, results)),
            Err(AnalysisError::NotPython(message)) => {
                // A file that was never meant to be Python is skipped quietly.
                if paths::should_be_python(filename) {
                    if !config.ignore_errors {
                        return Err(message.clone());
                    }
                    eprintln!(
                        "fcoverage warning: Couldn't parse Python file '{filename}' (couldnt-parse)"
                    );
                }
            }
            Err(err @ (AnalysisError::NoSource(message) | AnalysisError::Other(message))) => {
                if !config.ignore_errors {
                    return Err(match err {
                        AnalysisError::NoSource(_) => format!(
                            "{}; see https://coverage.readthedocs.io/en/{}/messages.html#error-no-source",
                            message.trim_end_matches('.'),
                            xml::COVERAGE_VERSION,
                        ),
                        _ => message.clone(),
                    });
                }
                eprintln!(
                    "fcoverage warning: Couldn't parse '{filename}': {message} (couldnt-parse)"
                );
            }
        }
    }
    Ok(reported)
}

/// coverage.py's `XmlReporter.report`.
fn build_xml(
    config: &Config,
    reported: &[(&FileOutcome, &FileAnalysis, &Results)],
    has_arcs: bool,
    relative_dir: &str,
) -> (String, f64) {
    let mut source_paths: Vec<String> = Vec::new();
    let mut xml_report = xml::Report::default();

    for (file, analysis, results) in reported {
        let filename = &file.filename;
        if config.skip_empty && analysis.statements.is_empty() {
            continue;
        }

        let under_source = source_paths.iter().find(|source_path| {
            filename
                .strip_prefix(source_path.as_str())
                .is_some_and(|rest| rest.starts_with('/'))
        });
        let rel_name = match under_source {
            Some(source_path) => filename[source_path.len() + 1..].to_string(),
            None => {
                let rel_name = filename.strip_prefix(relative_dir).unwrap_or(filename);
                let source_path =
                    filename[..filename.len() - rel_name.len()].trim_end_matches(['/', '\\']);
                source_paths.push(source_path.to_string());
                rel_name.to_string()
            }
        };
        let rel_name = xml::neutralize_control(&rel_name);
        let lines = xml::class_lines(analysis, results);
        xml_report.add_class(&rel_name, config.xml_package_depth, has_arcs, &lines);
    }

    let timestamp_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    xml_report.render(&source_paths, has_arcs, timestamp_ms)
}

/// coverage.py's `JsonReporter.report`. It keeps empty files whatever
/// `skip_empty` says, as coverage.py does.
fn build_json(
    config: &Config,
    reported: &[(&FileOutcome, &FileAnalysis, &Results)],
    has_arcs: bool,
    relative_dir: &str,
) -> (String, f64) {
    let mut report = json::Report::new(has_arcs, config.precision);
    for (file, analysis, results) in reported {
        // `relative_filename` of the name as measured, not as resolved.
        let name = paths::source_for_file(&file.measured_name);
        let key = name.strip_prefix(relative_dir).unwrap_or(name);
        report.add_file(key, analysis, results);
    }
    // `datetime.now().isoformat()`: local time, microseconds only when nonzero.
    let now = chrono::Local::now();
    let mut timestamp = now.format("%Y-%m-%dT%H:%M:%S").to_string();
    let micros = now.timestamp_subsec_micros() % 1_000_000;
    if micros != 0 {
        timestamp.push_str(&format!(".{micros:06}"));
    }
    report.render(config.json_pretty_print, &timestamp)
}

/// coverage.py's `should_fail_under` and `format_fail_under_msg`.
fn fail_under_message(total: f64, fail_under: f64, precision: usize) -> Option<String> {
    // Use at least the decimal places the threshold itself is written with.
    let precision = if fail_under == fail_under.trunc() {
        precision
    } else {
        let written = format!("{fail_under}");
        precision.max(
            written
                .split_once('.')
                .map_or(0, |(_, decimals)| decimals.len()),
        )
    };
    let round = |value: f64| {
        format!("{value:.precision$}")
            .parse::<f64>()
            .unwrap_or(value)
    };
    let shown_fail_under = format!("{fail_under:.precision$}");
    if fail_under == 100.0 && total != 100.0 {
        // Never show a near-miss as a rounded-up 100.
        let near_zero = 1.0 / 10f64.powi(precision as i32);
        let shown = if 0.0 < total && total < near_zero {
            near_zero
        } else if 100.0 - near_zero < total && total < 100.0 {
            100.0 - near_zero
        } else {
            round(total)
        };
        return Some(format!(
            "total of {shown:.precision$} is less than fail-under={shown_fail_under}"
        ));
    }
    if round(total) < fail_under {
        return Some(format!(
            "total of {:.precision$} is less than fail-under={shown_fail_under}",
            round(total)
        ));
    }
    None
}
