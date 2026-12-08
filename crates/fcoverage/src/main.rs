// fcoverage: coverage.py's command line, with the reports written in Rust.

mod analysis;
mod arcs;
mod cli;
mod combine;
mod config;
mod data;
mod dump;
mod html;
mod json;
mod lcov;
mod paths;
mod pyregex;
mod regions;
mod report;
mod results;
mod source;
mod statements;
mod summary;
mod tokens;
mod xml;

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use rayon::prelude::*;

use analysis::{AnalysisError, FileAnalysis, Regexes};
use cli::{Command, Options, Parsed};
use combine::Target;
use config::Config;
use data::CoverageData;
use paths::{GlobMatcher, PathAliases};
use pyregex::LineRegex;
use report::Results;

const EXIT_ERROR: u8 = 1;
const EXIT_FAIL_UNDER: u8 = 2;

// One file a report covers, analyzed.
pub struct FileOutcome {
    // The morf: the path as the data file recorded it, or as the command line named it.
    pub measured_name: String,
    // coverage.py's `FileReporter.filename`.
    pub filename: String,
    // `FileReporter.relative_filename()`.
    pub relname: String,
    pub outcome: Result<(FileAnalysis, Results), AnalysisError>,
    // Each line's contexts, when the report shows them.
    pub contexts: Option<BTreeMap<i32, BTreeSet<String>>>,
}

pub struct Reported<'a> {
    pub file: &'a FileOutcome,
    pub analysis: &'a FileAnalysis,
    pub results: &'a Results,
}

pub fn warn(message: &str) {
    eprintln!("CoverageWarning: {message}");
}

pub fn warn_slug(message: &str, slug: &str) {
    warn(&format!(
        "{message} ({slug}); see https://coverage.readthedocs.io/en/{}/messages.html#warning-{slug}",
        data::COVERAGE_VERSION
    ));
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    match cli::parse(&args) {
        Parsed::Help(text) => {
            println!("{text}");
            println!("{}", cli::doc_line());
            ExitCode::SUCCESS
        }
        Parsed::Error(message) => {
            eprintln!("{message}");
            eprintln!("Use 'fcoverage help' for help.");
            println!("{}", cli::doc_line());
            ExitCode::from(EXIT_ERROR)
        }
        Parsed::Run(command, options, args) => match run(command, *options, args) {
            Ok(code) => code,
            Err(message) => {
                let _ = std::io::stdout().flush();
                println!("{message}");
                ExitCode::from(EXIT_ERROR)
            }
        },
    }
}

fn current_dir() -> Result<PathBuf, String> {
    let cwd =
        env::current_dir().map_err(|err| format!("Couldn't find the current directory: {err}"))?;
    Ok(cwd.canonicalize().unwrap_or(cwd))
}

fn run(command: Command, options: Options, args: Vec<String>) -> Result<ExitCode, String> {
    match command {
        Command::Run | Command::Debug => delegate(command, &args),
        Command::Erase => {
            let cwd = current_dir()?;
            let config = load_config(&cwd, &options)?;
            erase(&config, &cwd);
            Ok(ExitCode::SUCCESS)
        }
        Command::Combine => {
            let cwd = current_dir()?;
            let config = load_config(&cwd, &options)?;
            let mut target = if options.append {
                Target::load(&config.data_file)?
            } else {
                Target::fresh(&config.data_file)
            };
            let mut aliases = PathAliases::new(&config.paths, config.relative_files, &cwd)?;
            let message =
                combine::combine(&mut target, &args, &mut aliases, true, options.keep, &cwd)?;
            target.save()?;
            if let Some(message) = message
                && !options.quiet
            {
                eprintln!("{message}");
            }
            Ok(ExitCode::SUCCESS)
        }
        Command::Help => unreachable!("help is handled while parsing"),
        Command::Html | Command::Json | Command::Lcov | Command::Report | Command::Xml => {
            report_command(command, options, args)
        }
    }
}

// `coverage run` and `coverage debug` run in coverage.py itself.
fn delegate(command: Command, args: &[String]) -> Result<ExitCode, String> {
    let name = if command == Command::Run {
        "run"
    } else {
        "debug"
    };
    let python = env::var_os("FCOVERAGE_PYTHON")
        .map(PathBuf::from)
        .or_else(|| {
            let exe = env::current_exe().ok()?;
            let dir = exe.parent()?;
            ["python", "python3"]
                .iter()
                .map(|n| dir.join(n))
                .find(|p| p.exists())
        })
        .unwrap_or_else(|| PathBuf::from("python3"));
    let mut child = std::process::Command::new(&python);
    child.args(["-m", "coverage", name]).args(args);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let err = child.exec();
        Err(format!(
            "Couldn't run coverage.py with {}: {err}",
            python.display()
        ))
    }
    #[cfg(not(unix))]
    {
        let status = child
            .status()
            .map_err(|err| format!("Couldn't run coverage.py with {}: {err}", python.display()))?;
        Ok(ExitCode::from(status.code().unwrap_or(1) as u8))
    }
}

fn load_config(cwd: &Path, options: &Options) -> Result<Config, String> {
    let mut config = config::load(cwd, options.rcfile.as_deref())?;
    if let Some(data_file) = &options.data_file
        && !data_file.is_empty()
    {
        config.data_file = data_file.clone();
    }
    Ok(config)
}

fn erase(config: &Config, cwd: &Path) {
    let _ = fs::remove_file(cwd.join(&config.data_file));
    if config.parallel {
        let absolute = combine::abs_path(&config.data_file, cwd);
        if let Some((dir, local)) = absolute.rsplit_once('/') {
            let prefix = format!("{local}.");
            if let Ok(entries) = fs::read_dir(if dir.is_empty() { "/" } else { dir }) {
                for entry in entries.flatten() {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    if name.starts_with(&prefix)
                        && (local.starts_with('.') || !name.starts_with('.'))
                    {
                        let _ = fs::remove_file(entry.path());
                    }
                }
            }
        }
    }
}

fn apply_report_options(
    config: &mut Config,
    command: Command,
    options: &Options,
) -> Result<(), String> {
    if options.ignore_errors {
        config.ignore_errors = true;
    }
    if let Some(include) = cli::unshell_list(&options.include) {
        config.provenance.cli_include = Some(include.clone());
        config.report_include = Some(include);
    }
    if let Some(omit) = cli::unshell_list(&options.omit) {
        config.provenance.cli_omit = Some(omit.clone());
        config.report_omit = Some(omit);
    }
    config.provenance.cli_debug = cli::unshell_list(&options.debug);
    if let Some(contexts) = cli::unshell_list(&options.contexts) {
        config.report_contexts = Some(contexts);
    }
    if let Some(precision) = options.precision {
        config.precision = usize::try_from(precision)
            .map_err(|_| format!("Precision must not be negative: {precision}"))?;
    }
    match command {
        Command::Report => {
            if options.show_missing {
                config.show_missing = true;
            }
            if let Some(skip) = options.skip_covered {
                config.skip_covered = skip;
            }
            if options.skip_empty {
                config.skip_empty = true;
            }
            if let Some(sort) = &options.sort {
                config.sort = Some(sort.clone());
            }
            if let Some(format) = &options.format {
                config.format = Some(format.clone());
            }
        }
        Command::Html => {
            if let Some(directory) = &options.directory {
                config.html_dir = directory.clone();
            }
            if let Some(title) = &options.title {
                config.html_title = title.clone();
            }
            if let Some(skip) = options.skip_covered {
                config.html_skip_covered = Some(skip);
            }
            if options.skip_empty {
                config.html_skip_empty = Some(true);
            }
            if options.show_contexts {
                config.show_contexts = true;
            }
        }
        Command::Xml => {
            if let Some(outfile) = &options.outfile {
                config.xml_output = outfile.clone();
            }
            if options.skip_empty {
                config.skip_empty = true;
            }
        }
        Command::Json => {
            if let Some(outfile) = &options.outfile {
                config.json_output = outfile.clone();
            }
            if options.pretty_print {
                config.json_pretty_print = true;
            }
            if options.show_contexts {
                config.json_show_contexts = true;
            }
        }
        Command::Lcov => {
            if let Some(outfile) = &options.outfile {
                config.lcov_output = outfile.clone();
            }
        }
        _ => {}
    }
    Ok(())
}

// Loads the data file and merges any parallel data files into it, as every
// report command does first.
fn load_data(config: &Config, keep: bool, quiet: bool, cwd: &Path) -> Result<CoverageData, String> {
    let mut target = if config.parallel && !Path::new(&config.data_file).exists() {
        Target::fresh(&config.data_file)
    } else {
        Target::load(&config.data_file)?
    };
    let mut aliases = PathAliases::new(&config.paths, config.relative_files, cwd)?;
    let message = combine::combine(&mut target, &[], &mut aliases, false, keep, cwd)?;
    target.save()?;
    if let Some(message) = message
        && !quiet
    {
        eprintln!("{message}");
    }
    let mut data = target.data;
    if !config.paths.is_empty() {
        let mut aliases = PathAliases::new(&config.paths, config.relative_files, cwd)?;
        let mut mapped = CoverageData::default();
        let mut map = |path: &str| aliases.map(path);
        data::update(&mut mapped, "", &data, "", &mut map)?;
        data = mapped;
    }
    Ok(data)
}

fn output_path(config: &Config, command: Command) -> Option<&str> {
    match command {
        Command::Xml => Some(&config.xml_output),
        Command::Json => Some(&config.json_output),
        Command::Lcov => Some(&config.lcov_output),
        _ => None,
    }
}

fn report_command(
    command: Command,
    options: Options,
    args: Vec<String>,
) -> Result<ExitCode, String> {
    let cwd = current_dir()?;
    let mut config = load_config(&cwd, &options)?;
    let data = load_data(&config, options.keep_combined, options.quiet, &cwd)?;
    apply_report_options(&mut config, command, &options)?;
    if let Some(fail_under) = options.fail_under {
        config.fail_under = fail_under;
    }

    let analyzed = analyze_all(&config, &data, &args, &cwd, command);
    let outcomes = match analyzed.and_then(|outcomes| {
        if let Ok(path) = env::var("FCOVERAGE_DUMP_ANALYSIS") {
            dump::write(&path, &outcomes).map_err(|err| format!("Couldn't write {path}: {err}"))?;
        }
        Ok(outcomes)
    }) {
        Ok(outcomes) => outcomes,
        Err(message) => {
            discard_output(&config, command);
            return Err(message);
        }
    };
    let reported = match reportable(&config, &outcomes) {
        Ok(reported) => reported,
        Err(message) => {
            discard_output(&config, command);
            return Err(message);
        }
    };

    let relative_dir = format!("{}/", cwd.to_string_lossy().trim_end_matches('/'));
    let has_arcs = data.has_arcs;
    let total = match command {
        Command::Xml => {
            let (document, total) = build_xml(&config, &reported, has_arcs, &relative_dir, &cwd);
            write_report(&config.xml_output, &document, "XML report", options.quiet)?;
            total
        }
        Command::Json => {
            let (document, total) = build_json(&config, &reported, has_arcs);
            write_report(&config.json_output, &document, "JSON report", options.quiet)?;
            total
        }
        Command::Lcov => {
            let (document, total) = lcov::render(&config, &reported, has_arcs);
            write_report(&config.lcov_output, &document, "LCOV report", options.quiet)?;
            total
        }
        Command::Report => {
            let (text, total) = summary::render(&config, &reported, has_arcs)?;
            let mut stdout = std::io::stdout().lock();
            stdout
                .write_all(text.as_bytes())
                .map_err(|err| format!("Couldn't write the report: {err}"))?;
            total
        }
        Command::Html => html::write(&config, &reported, has_arcs, &data, &cwd, options.quiet)?,
        _ => unreachable!(),
    };

    if let Some(message) = fail_under_message(total, config.fail_under, config.precision) {
        println!("Coverage failure: {message}");
        return Ok(ExitCode::from(EXIT_FAIL_UNDER));
    }
    Ok(ExitCode::SUCCESS)
}

// `render_report` opens the output file before reporting and deletes it when
// the report fails.
fn discard_output(config: &Config, command: Command) {
    if let Some(path) = output_path(config, command)
        && path != "-"
    {
        let path = Path::new(path);
        if let Some(parent) = path.parent().filter(|dir| !dir.as_os_str().is_empty()) {
            let _ = fs::create_dir_all(parent);
        }
        let _ = fs::remove_file(path);
    }
}

fn write_report(
    output: &str,
    document: &str,
    report_type: &str,
    quiet: bool,
) -> Result<(), String> {
    if output == "-" {
        std::io::stdout()
            .write_all(document.as_bytes())
            .map_err(|err| format!("Couldn't write the report: {err}"))?;
        return Ok(());
    }
    let path = PathBuf::from(output);
    if let Some(parent) = path.parent().filter(|dir| !dir.as_os_str().is_empty()) {
        fs::create_dir_all(parent)
            .map_err(|err| format!("Couldn't create {}: {err}", parent.display()))?;
    }
    fs::write(&path, document)
        .map_err(|err| format!("Couldn't write {}: {err}", path.display()))?;
    if !quiet {
        eprintln!("Wrote {report_type} to {output}");
    }
    Ok(())
}

// Analyzes every file the report covers, in parallel, in coverage.py's
// reporting order.
fn analyze_all(
    config: &Config,
    data: &CoverageData,
    morfs: &[String],
    cwd: &Path,
    command: Command,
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
    let matcher = |patterns: &Option<Vec<String>>| -> Result<Option<GlobMatcher>, String> {
        match patterns.as_deref() {
            None | Some([]) => Ok(None),
            Some(patterns) => GlobMatcher::new(patterns, cwd).map(Some),
        }
    };
    let include = matcher(&config.report_include)?;
    let omit = matcher(&config.report_omit)?;

    let uses_contexts = matches!(command, Command::Json | Command::Report | Command::Html);
    let allowed = if uses_contexts {
        data.query_contexts(config.report_contexts.as_deref())?
    } else {
        None
    };
    let show_contexts = match command {
        Command::Json => config.json_show_contexts,
        Command::Html => config.show_contexts,
        _ => false,
    };
    let want_regions = matches!(command, Command::Json | Command::Html | Command::Lcov);

    let names: Vec<&str> = if morfs.is_empty() {
        data.files.iter().map(|(name, _)| name.as_str()).collect()
    } else {
        morfs.iter().map(String::as_str).collect()
    };
    let mut selected: Vec<(String, String, String)> = names
        .into_iter()
        .filter_map(|morf| {
            let source = paths::source_for_file(morf);
            let filename = if config.relative_files {
                source.to_string()
            } else {
                paths::abs_file(source, cwd)
            };
            let excluded = include.as_ref().is_some_and(|m| !m.matches(&filename))
                || omit.as_ref().is_some_and(|m| m.matches(&filename));
            let relname = paths::relative_filename(source, cwd).to_string();
            (!excluded).then(|| (filename, morf.to_string(), relname))
        })
        .collect();
    if selected.is_empty() {
        return Err("No data to report.".to_string());
    }
    selected.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));

    let nothing = data::FileData::default();
    let outcomes = selected
        .into_par_iter()
        .map_init(
            || regexes.clone(),
            |regexes, (filename, morf, relname)| {
                let key = if config.relative_files {
                    paths::relative_filename(&filename, cwd).to_string()
                } else {
                    filename.clone()
                };
                let file = data.file(&key).unwrap_or(&nothing);
                let measured = data.measured(file, allowed.as_deref());
                let outcome =
                    analysis::analyze_file(&filename, regexes, data.has_arcs, want_regions).map(
                        |analysis| {
                            let results = report::results(&analysis, &measured);
                            (analysis, results)
                        },
                    );
                let contexts =
                    show_contexts.then(|| data.contexts_by_lineno(file, allowed.as_deref()));
                FileOutcome {
                    measured_name: morf,
                    filename,
                    relname,
                    outcome,
                    contexts,
                }
            },
        )
        .collect();
    Ok(outcomes)
}

// coverage.py's `get_analysis_to_report` error policy: the files a report
// shows, or the error that stops it.
fn reportable<'a>(
    config: &Config,
    outcomes: &'a [FileOutcome],
) -> Result<Vec<Reported<'a>>, String> {
    let mut reported = Vec::with_capacity(outcomes.len());
    for file in outcomes {
        let filename = &file.filename;
        match &file.outcome {
            Ok((analysis, results)) => reported.push(Reported {
                file,
                analysis,
                results,
            }),
            Err(AnalysisError::NotPython(message)) => {
                // A file that was never meant to be Python is skipped quietly.
                if paths::should_be_python(filename) {
                    if !config.ignore_errors {
                        return Err(message.clone());
                    }
                    warn_slug(
                        &format!("Couldn't parse Python file '{filename}'"),
                        "couldnt-parse",
                    );
                }
            }
            Err(err @ (AnalysisError::NoSource(message) | AnalysisError::Other(message))) => {
                if !config.ignore_errors {
                    return Err(match err {
                        AnalysisError::NoSource(_) => format!(
                            "{}; see https://coverage.readthedocs.io/en/{}/messages.html#error-no-source",
                            message.trim_end_matches('.'),
                            data::COVERAGE_VERSION,
                        ),
                        _ => message.clone(),
                    });
                }
                warn_slug(
                    format!("Couldn't parse '{filename}': {message}").trim_end(),
                    "couldnt-parse",
                );
            }
        }
    }
    Ok(reported)
}

// coverage.py's `XmlReporter.report`.
fn build_xml(
    config: &Config,
    reported: &[Reported],
    has_arcs: bool,
    relative_dir: &str,
    cwd: &Path,
) -> (String, f64) {
    let mut source_paths: Vec<String> = Vec::new();
    for src in config.source.iter().flatten() {
        if cwd.join(src).exists() {
            let src = if config.relative_files {
                src.trim_end_matches(['/', '\\']).to_string()
            } else {
                paths::abs_file(src, cwd)
            };
            if !source_paths.contains(&src) {
                source_paths.push(src);
            }
        }
    }
    let mut xml_report = xml::Report::default();
    let _ = relative_dir;

    for item in reported {
        let filename = item.file.filename.replace('\\', "/");
        if config.skip_empty && item.analysis.statements.is_empty() {
            continue;
        }
        let under_source = source_paths.iter().find(|source_path| {
            let source_path = if config.relative_files {
                (*source_path).clone()
            } else {
                paths::abs_file(source_path, cwd)
            };
            filename.starts_with(&format!("{}/", source_path.replace('\\', "/")))
        });
        let rel_name = match under_source {
            Some(source_path) => filename[source_path.len() + 1..].to_string(),
            None => {
                let rel_name = item.file.relname.replace('\\', "/");
                let source_path = item.file.filename
                    [..item.file.filename.len().saturating_sub(rel_name.len())]
                    .trim_end_matches(['/', '\\']);
                if !source_paths.iter().any(|s| s == source_path) {
                    source_paths.push(source_path.to_string());
                }
                rel_name
            }
        };
        let rel_name = xml::neutralize_control(&rel_name);
        let lines = xml::class_lines(item.analysis, item.results);
        xml_report.add_class(
            &rel_name,
            config.xml_package_depth,
            &cwd.to_string_lossy(),
            has_arcs,
            &lines,
        );
    }

    let timestamp_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    xml_report.render(&source_paths, has_arcs, timestamp_ms)
}

// coverage.py's `JsonReporter.report`. It keeps empty files whatever
// `skip_empty` says, as coverage.py does.
fn build_json(config: &Config, reported: &[Reported], has_arcs: bool) -> (String, f64) {
    let mut report = json::Report::new(has_arcs, config.precision, config.json_show_contexts);
    for item in reported {
        report.add_file(
            &item.file.relname,
            item.analysis,
            item.results,
            item.file.contexts.as_ref(),
        );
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

// coverage.py's `should_fail_under` and `format_fail_under_msg`.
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
