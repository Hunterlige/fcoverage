// coverage.py's `html.py`: the `htmlcov/` directory.

mod arcdesc;
mod highlight;
mod pyhash;
mod templite;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;
use std::fs;
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use rayon::prelude::*;
use ruff_python_parser::{parse_module, parse_unchecked_source};

use crate::python::PythonVersion;
use serde_json::Value as Json;

use crate::Reported;
use crate::config::Config;
use crate::data::{COVERAGE_VERSION, CoverageData};
use crate::paths::{self, HumanKey};
use crate::regions::RegionKind;
use crate::results::{Analysis, Numbers, display_covered, percent};
use crate::source::Source;
use crate::statements;
use highlight::escape_into;
use pyhash::{Hasher, Py};
use templite::{Context, Node};

const PYFILE_HTML: &str = include_str!("../htmlfiles/pyfile.html");
const INDEX_HTML: &str = include_str!("../htmlfiles/index.html");
const STATIC_FILES: [(&str, &[u8]); 4] = [
    ("style.css", include_bytes!("../htmlfiles/style.css")),
    (
        "coverage_html.js",
        include_bytes!("../htmlfiles/coverage_html.js"),
    ),
    (
        "keybd_closed.png",
        include_bytes!("../htmlfiles/keybd_closed.png"),
    ),
    (
        "favicon_32.png",
        include_bytes!("../htmlfiles/favicon_32.png"),
    ),
];
const STATUS_FORMAT: i64 = 5;
const STATUS_NOTE: &str = "This file is an internal implementation detail to speed up HTML report \
generation. Its format can change at any time. You might be looking for the JSON report: \
https://coverage.rtfd.io/cmd.html#cmd-json";
const EMPTY_CONTEXT: &str = "(empty)";

// coverage.py's `Numbers`, with the two fields the HTML report adds.
#[derive(Clone, Copy, Default)]
struct Nums {
    precision: usize,
    files: usize,
    n: Numbers,
}

impl Nums {
    fn add(&mut self, other: &Nums) {
        self.files += other.files;
        self.n.add(other.n);
    }

    fn write(&self, field: NumField, out: &mut String) {
        let n = &self.n;
        let ratio = |out: &mut String, num: usize, den: usize| {
            let _ = write!(out, "{num} {den}");
        };
        let _ = match field {
            NumField::Statements => write!(out, "{}", n.statements),
            NumField::Missing => write!(out, "{}", n.missing),
            NumField::Excluded => write!(out, "{}", n.excluded),
            NumField::Executed => write!(out, "{}", n.executed()),
            NumField::Branches => write!(out, "{}", n.branches),
            NumField::Partial => write!(out, "{}", n.partial_branches),
            NumField::PcCovered => {
                out.push_str(&display_covered(n.pc_covered(), self.precision));
                Ok(())
            }
            NumField::PcStatements => {
                out.push_str(&display_covered(
                    percent(n.executed(), n.statements),
                    self.precision,
                ));
                Ok(())
            }
            NumField::PcBranches => {
                out.push_str(&display_covered(
                    percent(n.executed_branches(), n.branches),
                    self.precision,
                ));
                Ok(())
            }
            NumField::RatioStatements => {
                ratio(out, n.executed(), n.statements);
                Ok(())
            }
            NumField::RatioBranches => {
                ratio(out, n.executed_branches(), n.branches);
                Ok(())
            }
            NumField::RatioCovered => {
                ratio(
                    out,
                    n.executed() + n.executed_branches(),
                    n.statements + n.branches,
                );
                Ok(())
            }
        };
    }

    fn json(&self, out: &mut String) {
        let n = &self.n;
        let _ = write!(
            out,
            "{{\"precision\":{},\"n_files\":{},\"n_statements\":{},\"n_excluded\":{},\
             \"n_missing\":{},\"n_branches\":{},\"n_partial_branches\":{},\"n_missing_branches\":{}}}",
            self.precision,
            self.files,
            n.statements,
            n.excluded,
            n.missing,
            n.branches,
            n.partial_branches,
            n.missing_branches
        );
    }

    fn from_json(value: &Json) -> Option<Nums> {
        let field =
            |name: &str| -> Option<usize> { usize::try_from(value.get(name)?.as_u64()?).ok() };
        Some(Nums {
            precision: field("precision")?,
            files: field("n_files")?,
            n: Numbers {
                statements: field("n_statements")?,
                excluded: field("n_excluded")?,
                missing: field("n_missing")?,
                branches: field("n_branches")?,
                partial_branches: field("n_partial_branches")?,
                missing_branches: field("n_missing_branches")?,
            },
        })
    }
}

#[derive(Clone, Copy)]
enum NumField {
    Statements,
    Missing,
    Excluded,
    Executed,
    Branches,
    Partial,
    PcCovered,
    PcStatements,
    PcBranches,
    RatioStatements,
    RatioBranches,
    RatioCovered,
}

fn num_field(name: &str) -> Option<NumField> {
    Some(match name {
        "n_statements" => NumField::Statements,
        "n_missing" => NumField::Missing,
        "n_excluded" => NumField::Excluded,
        "n_executed" => NumField::Executed,
        "n_branches" => NumField::Branches,
        "n_partial_branches" => NumField::Partial,
        "pc_covered_str" => NumField::PcCovered,
        "pc_statements_str" => NumField::PcStatements,
        "pc_branches_str" => NumField::PcBranches,
        "ratio_statements|pair" => NumField::RatioStatements,
        "ratio_branches|pair" => NumField::RatioBranches,
        "ratio_covered|pair" => NumField::RatioCovered,
        _ => return None,
    })
}

#[derive(Clone, Default)]
struct IndexItem {
    url: String,
    file: String,
    description: String,
    nums: Nums,
}

struct IndexPage {
    noun: &'static str,
    plural: &'static str,
    filename: &'static str,
    summaries: Vec<IndexItem>,
    totals: Nums,
    skipped_covered: usize,
    skipped_empty: usize,
}

impl IndexPage {
    fn new(
        noun: &'static str,
        plural: &'static str,
        filename: &'static str,
        precision: usize,
    ) -> IndexPage {
        IndexPage {
            noun,
            plural,
            filename,
            summaries: Vec::new(),
            totals: Nums {
                precision,
                ..Nums::default()
            },
            skipped_covered: 0,
            skipped_empty: 0,
        }
    }

    // `HtmlReporter.should_report`.
    fn should_report(&mut self, nums: &Nums, skip_covered: bool, skip_empty: bool) -> bool {
        self.totals.add(nums);
        if skip_covered && nums.n.missing == 0 && nums.n.partial_branches == 0 {
            self.skipped_covered += 1;
            return false;
        }
        if skip_empty && nums.n.statements == 0 {
            self.skipped_empty += 1;
            return false;
        }
        true
    }
}

// What the templates share: `HtmlReporter.template_globals`.
struct Globals {
    title: String,
    time_stamp: String,
    has_arcs: bool,
    extra_css: Option<String>,
    statics: HashMap<&'static str, String>,
    version: PythonVersion,
}

// `files.flat_rootname`.
fn flat_rootname(filename: &str) -> String {
    let split = filename.rfind(['/', '\\']).map_or(0, |i| i + 1);
    let (head, base) = filename.split_at(split);
    let trimmed = head.trim_end_matches(['/', '\\']);
    let dirname = if trimmed.is_empty() { head } else { trimmed };
    let prefix = if dirname.is_empty() {
        String::new()
    } else {
        format!("z_{}_", &pyhash::sha3_hex(dirname.as_bytes())[..16])
    };
    format!("{prefix}{}", base.replace('.', "_"))
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    escape_into(text, &mut out);
    out
}

fn pretty_file(text: &str, out: &mut String) {
    for c in text.chars() {
        match c {
            '/' | '\\' => {
                out.push_str("<span class=\"sep\">");
                out.push(c);
                out.push_str("</span>");
            }
            c => out.push(c),
        }
    }
}

fn plural(n: usize, thing: &str, things: &str) -> String {
    format!("{n} {}", if n == 1 { thing } else { things })
}

const HTML_SAFE: &[u8] =
    b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789!#$%'()*+,-./:;=?@[]^_`{|}~";

fn encode_int(mut n: usize) -> String {
    if n == 0 {
        return (HTML_SAFE[0] as char).to_string();
    }
    let mut out = String::new();
    while n > 0 {
        out.push(HTML_SAFE[n % HTML_SAFE.len()] as char);
        n /= HTML_SAFE.len();
    }
    out
}

// One source line of a file's page: `LineData`.
struct LineData {
    number: usize,
    html: String,
    css_class: &'static str,
    contexts: Vec<String>,
    contexts_label: String,
    context_list: bool,
    context_str: String,
    annotate: Option<String>,
    annotate_long: Option<String>,
}

#[derive(Clone, Copy)]
enum PyVar {
    RelativeFilename,
    RelativeFilenamePretty,
    Nums(NumField),
    Static(&'static str),
    ExtraCss,
    ContextsJson,
    HasArcs,
    Category(&'static str),
    PrevHtml,
    NextHtml,
    Url,
    Version,
    TimeStamp,
    Lines,
    LineCssClass,
    LineNumber,
    LineHtml,
    LineContextList,
    LineAnnotate,
    LineAnnotateLong,
    LineContexts,
    LineContextsLabel,
    LineContextStr,
}

fn static_var(expr: &str) -> Option<&'static str> {
    Some(match expr {
        "statics.favicon_32_png" => "favicon_32_png",
        "statics.style_css" => "style_css",
        "statics.extra_css" => "extra_css",
        "statics.coverage_html_js" => "coverage_html_js",
        "statics.keybd_closed_png" => "keybd_closed_png",
        _ => return None,
    })
}

fn category_class(category: &str) -> &'static str {
    match category {
        "exc" => "exc show_exc",
        "mis" => "mis show_mis",
        "par" => "par run show_par",
        "run" => "run",
        "exc2" => "exc exc2 show_exc",
        "mis2" => "mis mis2 show_mis",
        "par2" => "par par2 ru2 show_par",
        "run2" => "run run2",
        _ => "pln",
    }
}

fn resolve_pyfile(expr: &str) -> Option<PyVar> {
    if let Some(name) = static_var(expr) {
        return Some(PyVar::Static(name));
    }
    if let Some(field) = expr.strip_prefix("nums.").and_then(num_field) {
        return Some(PyVar::Nums(field));
    }
    if let Some(category) = expr.strip_prefix("category.") {
        return Some(PyVar::Category(category_class(category)));
    }
    Some(match expr {
        "relative_filename|escape" => PyVar::RelativeFilename,
        "relative_filename|escape|pretty_file" => PyVar::RelativeFilenamePretty,
        "extra_css" => PyVar::ExtraCss,
        "contexts_json" => PyVar::ContextsJson,
        "has_arcs" => PyVar::HasArcs,
        "prev_html|escape" => PyVar::PrevHtml,
        "next_html|escape" => PyVar::NextHtml,
        "__url__" => PyVar::Url,
        "__version__" => PyVar::Version,
        "time_stamp" => PyVar::TimeStamp,
        "line in lines" => PyVar::Lines,
        "line.css_class" => PyVar::LineCssClass,
        "line.number" => PyVar::LineNumber,
        "line.html" => PyVar::LineHtml,
        "line.context_list" => PyVar::LineContextList,
        "line.annotate" => PyVar::LineAnnotate,
        "line.annotate_long" => PyVar::LineAnnotateLong,
        "line.contexts" => PyVar::LineContexts,
        "line.contexts_label" => PyVar::LineContextsLabel,
        "line.context_str" => PyVar::LineContextStr,
        _ => return None,
    })
}

#[derive(Clone, Copy)]
enum IndexVar {
    Title,
    Static(&'static str),
    ExtraCss,
    Totals(NumField),
    Region(NumField),
    RegionNoun,
    HasArcs,
    SkipCovered,
    IndexButtons,
    ButtonCurrent,
    ButtonUrl,
    ButtonLabel,
    Url,
    Version,
    TimeStamp,
    Regions,
    RegionUrl,
    RegionFile,
    RegionDescription,
    SkippedCoveredMsg,
    SkippedEmptyMsg,
    FinalHtml,
    FirstHtml,
}

fn resolve_index(expr: &str) -> Option<IndexVar> {
    if let Some(name) = static_var(expr) {
        return Some(IndexVar::Static(name));
    }
    if let Some(field) = expr.strip_prefix("totals.").and_then(num_field) {
        return Some(IndexVar::Totals(field));
    }
    if let Some(field) = expr.strip_prefix("region.nums.").and_then(num_field) {
        return Some(IndexVar::Region(field));
    }
    Some(match expr {
        "title|escape" => IndexVar::Title,
        "extra_css" => IndexVar::ExtraCss,
        "region_noun" => IndexVar::RegionNoun,
        "has_arcs" => IndexVar::HasArcs,
        "skip_covered" => IndexVar::SkipCovered,
        "ibtn in index_buttons" => IndexVar::IndexButtons,
        "ibtn.current" => IndexVar::ButtonCurrent,
        "ibtn.url" => IndexVar::ButtonUrl,
        "ibtn.label" => IndexVar::ButtonLabel,
        "__url__" => IndexVar::Url,
        "__version__" => IndexVar::Version,
        "time_stamp" => IndexVar::TimeStamp,
        "region in regions" => IndexVar::Regions,
        "region.url|escape" => IndexVar::RegionUrl,
        "region.file|escape|pretty_file" => IndexVar::RegionFile,
        "region.description" => IndexVar::RegionDescription,
        "skipped_covered_msg" => IndexVar::SkippedCoveredMsg,
        "skipped_empty_msg" => IndexVar::SkippedEmptyMsg,
        "final_html|escape" => IndexVar::FinalHtml,
        "first_html|escape" => IndexVar::FirstHtml,
        _ => return None,
    })
}

static PYFILE: LazyLock<Vec<Node<PyVar>>> =
    LazyLock::new(|| templite::compile(PYFILE_HTML, resolve_pyfile));
static INDEX: LazyLock<Vec<Node<IndexVar>>> =
    LazyLock::new(|| templite::compile(INDEX_HTML, resolve_index));

fn url() -> String {
    format!("https://coverage.readthedocs.io/en/{COVERAGE_VERSION}")
}

struct PyfileContext<'a> {
    globals: &'a Globals,
    relative_filename: &'a str,
    nums: &'a Nums,
    lines: &'a [LineData],
    contexts_json: Option<&'a str>,
    prev_html: &'a str,
    next_html: &'a str,
    line: usize,
}

impl Context for PyfileContext<'_> {
    type Var = PyVar;

    fn write(&self, var: PyVar, out: &mut String) {
        let line = || &self.lines[self.line];
        match var {
            PyVar::RelativeFilename => escape_into(self.relative_filename, out),
            PyVar::RelativeFilenamePretty => pretty_file(&escape(self.relative_filename), out),
            PyVar::Nums(field) => self.nums.write(field, out),
            PyVar::Static(name) => out.push_str(&self.globals.statics[name]),
            PyVar::ExtraCss => out.push_str(if self.globals.extra_css.is_some() {
                "True"
            } else {
                "False"
            }),
            PyVar::ContextsJson => out.push_str(self.contexts_json.unwrap_or("None")),
            PyVar::HasArcs => out.push_str(if self.globals.has_arcs {
                "True"
            } else {
                "False"
            }),
            PyVar::Category(class) => out.push_str(class),
            PyVar::PrevHtml => escape_into(self.prev_html, out),
            PyVar::NextHtml => escape_into(self.next_html, out),
            PyVar::Url => out.push_str(&url()),
            PyVar::Version => out.push_str(COVERAGE_VERSION),
            PyVar::TimeStamp => out.push_str(&self.globals.time_stamp),
            PyVar::Lines | PyVar::LineContextList | PyVar::LineContexts => {
                unreachable!("not a value in pyfile.html")
            }
            PyVar::LineCssClass => out.push_str(line().css_class),
            PyVar::LineNumber => {
                let _ = write!(out, "{}", line().number);
            }
            PyVar::LineHtml => out.push_str(&line().html),
            PyVar::LineAnnotate => out.push_str(line().annotate.as_deref().unwrap_or("None")),
            PyVar::LineAnnotateLong => {
                out.push_str(line().annotate_long.as_deref().unwrap_or("None"))
            }
            PyVar::LineContextsLabel => out.push_str(&line().contexts_label),
            PyVar::LineContextStr => out.push_str(&line().context_str),
        }
    }

    fn truthy(&self, var: PyVar) -> bool {
        let line = || &self.lines[self.line];
        match var {
            PyVar::ExtraCss => self.globals.extra_css.is_some(),
            PyVar::ContextsJson => self.contexts_json.is_some(),
            PyVar::HasArcs => self.globals.has_arcs,
            PyVar::LineContextList => line().context_list,
            PyVar::LineAnnotate => line().annotate.is_some(),
            PyVar::LineContexts => !line().contexts.is_empty(),
            PyVar::LineContextStr => !line().context_str.is_empty(),
            _ => unreachable!("not a condition in pyfile.html"),
        }
    }

    fn count(&self, _list: PyVar) -> usize {
        self.lines.len()
    }

    fn enter(&mut self, _list: PyVar, index: usize) {
        self.line = index;
    }
}

struct IndexButton {
    label: String,
    url: &'static str,
    current: bool,
}

struct IndexContext<'a> {
    globals: &'a Globals,
    page: &'a IndexPage,
    skip_covered: bool,
    skipped_covered_msg: String,
    skipped_empty_msg: String,
    first_html: &'a str,
    final_html: &'a str,
    buttons: Vec<IndexButton>,
    button: usize,
    region: usize,
}

impl Context for IndexContext<'_> {
    type Var = IndexVar;

    fn write(&self, var: IndexVar, out: &mut String) {
        let region = || &self.page.summaries[self.region];
        let button = || &self.buttons[self.button];
        match var {
            IndexVar::Title => escape_into(&self.globals.title, out),
            IndexVar::Static(name) => out.push_str(&self.globals.statics[name]),
            IndexVar::Totals(field) => self.page.totals.write(field, out),
            IndexVar::Region(field) => region().nums.write(field, out),
            IndexVar::RegionNoun => {
                if self.page.noun != "file" {
                    out.push_str(self.page.noun);
                }
            }
            IndexVar::ButtonUrl => out.push_str(button().url),
            IndexVar::ButtonLabel => out.push_str(&button().label),
            IndexVar::Url => out.push_str(&url()),
            IndexVar::Version => out.push_str(COVERAGE_VERSION),
            IndexVar::TimeStamp => out.push_str(&self.globals.time_stamp),
            IndexVar::RegionUrl => escape_into(&region().url, out),
            IndexVar::RegionFile => pretty_file(&escape(&region().file), out),
            IndexVar::RegionDescription => out.push_str(&region().description),
            IndexVar::SkippedCoveredMsg => out.push_str(&self.skipped_covered_msg),
            IndexVar::SkippedEmptyMsg => out.push_str(&self.skipped_empty_msg),
            IndexVar::FinalHtml => escape_into(self.final_html, out),
            IndexVar::FirstHtml => escape_into(self.first_html, out),
            IndexVar::ExtraCss
            | IndexVar::HasArcs
            | IndexVar::SkipCovered
            | IndexVar::IndexButtons
            | IndexVar::ButtonCurrent
            | IndexVar::Regions => unreachable!("not a value in index.html"),
        }
    }

    fn truthy(&self, var: IndexVar) -> bool {
        match var {
            IndexVar::ExtraCss => self.globals.extra_css.is_some(),
            IndexVar::RegionNoun => self.page.noun != "file",
            IndexVar::HasArcs => self.globals.has_arcs,
            IndexVar::SkipCovered => self.skip_covered,
            IndexVar::ButtonCurrent => self.buttons[self.button].current,
            IndexVar::ButtonUrl => !self.buttons[self.button].url.is_empty(),
            IndexVar::SkippedCoveredMsg => !self.skipped_covered_msg.is_empty(),
            IndexVar::SkippedEmptyMsg => !self.skipped_empty_msg.is_empty(),
            _ => unreachable!("not a condition in index.html"),
        }
    }

    fn count(&self, list: IndexVar) -> usize {
        match list {
            IndexVar::IndexButtons => self.buttons.len(),
            _ => self.page.summaries.len(),
        }
    }

    fn enter(&mut self, list: IndexVar, index: usize) {
        match list {
            IndexVar::IndexButtons => self.button = index,
            _ => self.region = index,
        }
    }
}

// `IncrementalChecker`: what the last run wrote, to skip unchanged pages.
#[derive(Default)]
struct Status {
    globals: String,
    // Keyed by flat root name, in insertion order.
    files: Vec<(String, String, IndexItem)>,
    index: HashMap<String, usize>,
}

impl Status {
    fn read(directory: &Path) -> Status {
        let parsed = fs::read(directory.join("status.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Json>(&bytes).ok());
        parsed
            .and_then(|status| Status::from_json(&status))
            .unwrap_or_default()
    }

    fn from_json(status: &Json) -> Option<Status> {
        if status.get("format")?.as_i64()? != STATUS_FORMAT
            || status.get("version")?.as_str()? != COVERAGE_VERSION
        {
            return None;
        }
        let mut out = Status {
            globals: status.get("globals")?.as_str()?.to_string(),
            ..Status::default()
        };
        for (name, info) in status.get("files")?.as_object()? {
            let index = info.get("index")?;
            let text =
                |key: &str| -> Option<String> { Some(index.get(key)?.as_str()?.to_string()) };
            let item = IndexItem {
                url: text("url")?,
                file: text("file")?,
                description: text("description")?,
                nums: Nums::from_json(index.get("nums")?)?,
            };
            let hash = info.get("hash")?.as_str()?.to_string();
            out.set(name, Some(hash), Some(item));
        }
        Some(out)
    }

    fn set(&mut self, name: &str, hash: Option<String>, item: Option<IndexItem>) {
        let at = match self.index.get(name) {
            Some(&at) => at,
            None => {
                self.files
                    .push((name.to_string(), String::new(), IndexItem::default()));
                self.index.insert(name.to_string(), self.files.len() - 1);
                self.files.len() - 1
            }
        };
        if let Some(hash) = hash {
            self.files[at].1 = hash;
        }
        if let Some(item) = item {
            self.files[at].2 = item;
        }
    }

    fn hash(&self, name: &str) -> Option<&str> {
        self.index.get(name).map(|&at| self.files[at].1.as_str())
    }

    fn write(&self, directory: &Path) -> Result<(), String> {
        let mut out = String::new();
        out.push_str("{\"note\":");
        crate::json::string(STATUS_NOTE, &mut out);
        let _ = write!(out, ",\"format\":{STATUS_FORMAT},\"version\":");
        crate::json::string(COVERAGE_VERSION, &mut out);
        out.push_str(",\"globals\":");
        crate::json::string(&self.globals, &mut out);
        out.push_str(",\"files\":{");
        for (i, (name, hash, item)) in self.files.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            crate::json::string(name, &mut out);
            out.push_str(":{\"hash\":");
            crate::json::string(hash, &mut out);
            out.push_str(",\"index\":{\"url\":");
            crate::json::string(&item.url, &mut out);
            out.push_str(",\"file\":");
            crate::json::string(&item.file, &mut out);
            out.push_str(",\"description\":");
            crate::json::string(&item.description, &mut out);
            out.push_str(",\"nums\":");
            item.nums.json(&mut out);
            out.push_str("}}");
        }
        out.push_str("}}");
        let path = directory.join("status.json");
        fs::write(&path, out).map_err(|err| format!("Couldn't write {}: {err}", path.display()))
    }
}

// A file whose page the report writes: `FileToReport`.
struct FileToReport<'a> {
    item: &'a Reported<'a>,
    analysis: Analysis,
    nums: Nums,
    rootname: String,
    html_filename: String,
    prev_html: String,
    next_html: String,
}

// What the parallel pass learns about one file.
struct Rendered {
    hash: String,
    // False when the page on disk was current.
    written: bool,
    regions: Vec<RegionRows>,
}

struct RegionRows {
    kind: RegionKind,
    rows: Vec<(String, String, Nums)>,
    outside: Nums,
}

fn nums_of(analysis: &Analysis, precision: usize) -> Nums {
    Nums {
        precision,
        files: 1,
        n: analysis.totals(),
    }
}

pub fn write(
    config: &Config,
    reported: &[Reported],
    has_arcs: bool,
    data: &CoverageData,
    cwd: &Path,
    quiet: bool,
    version: PythonVersion,
) -> Result<f64, String> {
    let directory = PathBuf::from(&config.html_dir);
    let skip_covered = config.html_skip_covered.unwrap_or(config.skip_covered);
    let skip_empty = config.html_skip_empty.unwrap_or(config.skip_empty);
    let precision = config.precision;

    if config.show_contexts
        && data.contexts.iter().all(String::is_empty)
        && !data.contexts.is_empty()
    {
        crate::warn("No contexts were measured");
    }

    let mut status = Status::read(&directory);
    let mut global_hash = Hasher::new();
    pyhash::hash_config(&mut global_hash, config);
    global_hash.str(PYFILE_HTML);
    let globals_hash = global_hash.hexdigest(32);
    if status.globals != globals_hash {
        status = Status {
            globals: globals_hash,
            ..Status::default()
        };
    }

    let mut file_page = IndexPage::new("file", "files", "index.html", precision);
    let mut to_report: Vec<FileToReport> = Vec::new();
    for item in reported {
        let analysis = Analysis::of_file(item.analysis, item.results);
        let nums = nums_of(&analysis, precision);
        let rootname = flat_rootname(&item.file.relname);
        let html_filename = format!("{rootname}.html");
        if file_page.should_report(&nums, skip_covered, skip_empty) {
            to_report.push(FileToReport {
                item,
                analysis,
                nums,
                rootname,
                html_filename,
                prev_html: String::new(),
                next_html: String::new(),
            });
        } else {
            let _ = fs::remove_file(directory.join(&html_filename));
        }
    }
    if reported.is_empty() {
        return Err("No data to report.".to_string());
    }

    fs::create_dir_all(&directory)
        .map_err(|err| format!("Couldn't create {}: {err}", directory.display()))?;
    let was_empty = fs::read_dir(&directory).is_ok_and(|mut entries| entries.next().is_none());
    let mut statics = HashMap::new();
    for (name, bytes) in STATIC_FILES {
        let dest = copy_with_cache_bust(name, bytes, &directory)?;
        statics.insert(slug(name), dest);
    }
    if let Some(extra_css) = &config.extra_css {
        let source = cwd.join(extra_css);
        let bytes = fs::read(&source).map_err(|err| format!("Couldn't read {extra_css}: {err}"))?;
        let name = Path::new(extra_css)
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        statics.insert(
            "extra_css",
            copy_with_cache_bust(&name, &bytes, &directory)?,
        );
    }
    if was_empty {
        let path = directory.join(".gitignore");
        fs::write(&path, "# Created by coverage.py\n*\n")
            .map_err(|err| format!("Couldn't write {}: {err}", path.display()))?;
    }

    let count = to_report.len();
    for i in 0..count {
        to_report[i].prev_html = if i == 0 {
            "index.html".to_string()
        } else {
            to_report[i - 1].html_filename.clone()
        };
        to_report[i].next_html = if i + 1 == count {
            "index.html".to_string()
        } else {
            to_report[i + 1].html_filename.clone()
        };
    }

    let globals = Globals {
        title: config.html_title.clone(),
        time_stamp: chrono::Local::now().format("%Y-%m-%d %H:%M %z").to_string(),
        has_arcs,
        extra_css: config.extra_css.clone(),
        statics,
        version,
    };
    let allowed = data.query_contexts(config.report_contexts.as_deref())?;
    let rendered: Vec<Result<Rendered, String>> = to_report
        .par_iter()
        .map(|ftr| {
            render_file(
                ftr,
                &status,
                &globals,
                config,
                data,
                allowed.as_deref(),
                cwd,
                &directory,
            )
        })
        .collect();

    let mut all_regions = Vec::with_capacity(count);
    for (ftr, rendered) in to_report.iter().zip(rendered) {
        let rendered = rendered?;
        match rendered.written {
            false => {
                let at = status.index[&ftr.rootname];
                file_page.summaries.push(status.files[at].2.clone());
            }
            true => {
                status.set(&ftr.rootname, Some(rendered.hash), None);
                let item = IndexItem {
                    url: ftr.html_filename.clone(),
                    file: ftr.item.file.relname.clone(),
                    description: String::new(),
                    nums: ftr.nums,
                };
                file_page.summaries.push(item.clone());
                status.set(&ftr.rootname, None, Some(item));
            }
        }
        all_regions.push(rendered.regions);
    }

    let mut pages = vec![file_page];
    if count > 0 {
        pages.push(IndexPage::new(
            "function",
            "functions",
            "function_index.html",
            precision,
        ));
        pages.push(IndexPage::new(
            "class",
            "classes",
            "class_index.html",
            precision,
        ));
    }
    let (first_html, final_html) = match (to_report.first(), to_report.last()) {
        (Some(first), Some(last)) => (first.html_filename.as_str(), last.html_filename.as_str()),
        _ => ("index.html", "index.html"),
    };
    let index_file = write_index_page(
        &pages,
        0,
        &globals,
        skip_covered,
        first_html,
        final_html,
        &directory,
    )?;
    if !quiet {
        let shown = index_file.to_string_lossy();
        if std::io::stdout().is_terminal() {
            let absolute = cwd.join(&index_file);
            eprintln!(
                "Wrote HTML report to \x1b]8;;file://{}\x07{shown}\x1b]8;;\x07",
                absolute.display()
            );
        } else {
            eprintln!("Wrote HTML report to {shown}");
        }
    }
    status.write(&directory)?;

    for (ftr, regions) in to_report.iter().zip(all_regions) {
        for rows in regions {
            let page = match rows.kind {
                RegionKind::Function => &mut pages[1],
                RegionKind::Class => &mut pages[2],
            };
            for (url, description, nums) in rows.rows {
                if page.should_report(&nums, skip_covered, skip_empty) {
                    page.summaries.push(IndexItem {
                        url,
                        file: ftr.item.file.relname.clone(),
                        description,
                        nums,
                    });
                }
            }
            if page.should_report(&rows.outside, skip_covered, skip_empty) {
                page.summaries.push(IndexItem {
                    url: ftr.html_filename.clone(),
                    file: ftr.item.file.relname.clone(),
                    description: format!(
                        "<data value=''><span class='no-noun'>(no {})</span></data>",
                        escape(page.noun)
                    ),
                    nums: rows.outside,
                });
            }
        }
    }
    for at in 1..pages.len() {
        write_index_page(&pages, at, &globals, skip_covered, "", "", &directory)?;
    }

    let totals = &pages[0].totals;
    Ok(if totals.n.statements == 0 {
        0.0
    } else {
        totals.n.pc_covered()
    })
}

fn slug(name: &str) -> &'static str {
    match name {
        "style.css" => "style_css",
        "coverage_html.js" => "coverage_html_js",
        "keybd_closed.png" => "keybd_closed_png",
        _ => "favicon_32_png",
    }
}

// `copy_with_cache_bust`.
fn copy_with_cache_bust(name: &str, bytes: &[u8], directory: &Path) -> Result<String, String> {
    let mut hasher = Hasher::new();
    hasher.update(&Py::Bytes(bytes));
    let cache_bust = hasher.hexdigest(8);
    let dest = name.replace('.', &format!("_cb_{cache_bust}."));
    let path = directory.join(&dest);
    fs::write(&path, bytes).map_err(|err| format!("Couldn't write {}: {err}", path.display()))?;
    Ok(dest)
}

fn write_index_page(
    pages: &[IndexPage],
    at: usize,
    globals: &Globals,
    skip_covered: bool,
    first_html: &str,
    final_html: &str,
    directory: &Path,
) -> Result<PathBuf, String> {
    let page = &pages[at];
    let skipped_covered_msg = match page.skipped_covered {
        0 => String::new(),
        n => format!(
            "{} skipped due to complete coverage.",
            plural(n, page.noun, page.plural)
        ),
    };
    let skipped_empty_msg = match page.skipped_empty {
        0 => String::new(),
        n => format!(
            "{} skipped.",
            plural(
                n,
                &format!("empty {}", page.noun),
                &format!("empty {}", page.plural)
            )
        ),
    };
    let buttons = pages
        .iter()
        .map(|other| IndexButton {
            label: title_case(other.plural),
            url: if other.noun != page.noun {
                other.filename
            } else {
                ""
            },
            current: other.noun == page.noun,
        })
        .collect();
    let mut ctx = IndexContext {
        globals,
        page,
        skip_covered,
        skipped_covered_msg,
        skipped_empty_msg,
        first_html,
        final_html,
        buttons,
        button: 0,
        region: 0,
    };
    let mut html = String::with_capacity(8192 + page.summaries.len() * 1024);
    templite::render(&INDEX, &mut ctx, &mut html);
    let path = directory.join(page.filename);
    fs::write(&path, templite::finish(&html))
        .map_err(|err| format!("Couldn't write {}: {err}", path.display()))?;
    Ok(path)
}

fn title_case(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    if let Some(first) = chars.next() {
        out.extend(first.to_uppercase());
    }
    out.push_str(chars.as_str());
    out
}

#[allow(clippy::too_many_arguments)]
fn render_file(
    ftr: &FileToReport,
    status: &Status,
    globals: &Globals,
    config: &Config,
    data: &CoverageData,
    allowed: Option<&[bool]>,
    cwd: &Path,
    directory: &Path,
) -> Result<Rendered, String> {
    let file = ftr.item.file;
    let source = Source::read(&file.filename).map_err(|err| match err {
        crate::source::SourceError::NoSource(m) | crate::source::SourceError::Other(m) => m,
    })?;

    let mut hasher = Hasher::new();
    hasher.update(&Py::Bytes(source.text.as_bytes()));
    add_data_to_hash(&mut hasher, data, config, &file.filename, allowed, cwd);
    hasher.str(&ftr.prev_html);
    hasher.str(&ftr.next_html);
    let hash = hasher.hexdigest(32);

    let regions = region_rows(ftr);
    if status.hash(&ftr.rootname) == Some(hash.as_str()) {
        return Ok(Rendered {
            hash,
            written: false,
            regions,
        });
    }
    let page = render_page(ftr, &source, globals, config);
    let path = directory.join(&ftr.html_filename);
    fs::write(&path, page).map_err(|err| format!("Couldn't write {}: {err}", path.display()))?;
    Ok(Rendered {
        hash,
        written: true,
        regions,
    })
}

// `add_data_to_hash`.
fn add_data_to_hash(
    hasher: &mut Hasher,
    data: &CoverageData,
    config: &Config,
    filename: &str,
    allowed: Option<&[bool]>,
    cwd: &Path,
) {
    let key = if config.relative_files {
        paths::relative_filename(filename, cwd)
    } else {
        filename
    };
    let file = data.file(key);
    let measured = file.map(|file| data.measured(file, allowed));
    if data.has_arcs {
        let arcs = measured.as_ref().map_or(&[][..], |m| m.arcs.as_slice());
        hasher.update(&Py::List(
            arcs.iter()
                .map(|(from, to)| Py::Tuple(vec![Py::Int(*from as i64), Py::Int(*to as i64)]))
                .collect(),
        ));
    } else {
        let mut lines: Vec<i32> = measured.map(|m| m.lines).unwrap_or_default();
        lines.sort_unstable();
        lines.dedup();
        hasher.update(&Py::List(
            lines.iter().map(|l| Py::Int(*l as i64)).collect(),
        ));
    }
    match file {
        None => hasher.update(&Py::None),
        Some(file) => hasher.update(&Py::Str(file.tracer.as_deref().unwrap_or(""))),
    }
}

fn region_rows(ftr: &FileToReport) -> Vec<RegionRows> {
    let Some(regions) = &ftr.item.analysis.regions else {
        return Vec::new();
    };
    let precision = ftr.nums.precision;
    let mut out = Vec::with_capacity(2);
    for kind in [RegionKind::Function, RegionKind::Class] {
        let of_kind: Vec<_> = regions.regions.iter().filter(|r| r.kind == kind).collect();
        let mut outside: BTreeSet<i32> = (1..=regions.line_count as i32).collect();
        for region in &of_kind {
            for line in &region.lines {
                outside.remove(line);
            }
        }
        let mut line_sets: Vec<&BTreeSet<i32>> = of_kind.iter().map(|r| &r.lines).collect();
        line_sets.push(&outside);
        let mut narrowed = ftr.analysis.narrow(&line_sets);
        let outside_analysis = narrowed.pop().expect("the outside lines are narrowed last");
        let rows = of_kind
            .iter()
            .zip(&narrowed)
            .map(|(region, analysis)| {
                let sorting_name = region
                    .name
                    .rsplit('.')
                    .next()
                    .unwrap_or("")
                    .trim_start_matches('_');
                (
                    format!("{}#t{}", ftr.html_filename, region.start),
                    format!(
                        "<data value='{}'>{}</data>",
                        escape(sorting_name),
                        escape(&region.name)
                    ),
                    nums_of(analysis, precision),
                )
            })
            .collect();
        out.push(RegionRows {
            kind,
            rows,
            outside: nums_of(&outside_analysis, precision),
        });
    }
    out
}

fn render_page(ftr: &FileToReport, source: &Source, globals: &Globals, config: &Config) -> Vec<u8> {
    let expanded = highlight::expand_tabs(&source.text);
    let text = expanded.as_deref().unwrap_or(&source.text);
    let parsed = match parse_module(text) {
        Ok(parsed) => parsed,
        Err(_) => parse_unchecked_source(text, ruff_python_ast::PySourceType::Python),
    };
    let body = &parsed.syntax().body;
    let tab_source;
    let tokens_source = match &expanded {
        Some(text) => {
            tab_source = Source::from_text(text.clone());
            &tab_source
        }
        None => source,
    };
    let soft_key_lines = highlight::soft_key_lines(body, tokens_source);
    let version = globals.version;
    let html_lines = highlight::html_lines(
        text,
        parsed.tokens(),
        &soft_key_lines,
        version < PythonVersion::PY312,
    );

    let file_analysis = ftr.item.analysis;
    let analysis = &ftr.analysis;
    let missing = analysis.missing();
    let mut missing_branches: BTreeMap<i32, Vec<i32>> = BTreeMap::new();
    for (from, to) in analysis.missing_branch_arcs() {
        missing_branches.entry(from).or_default().push(to);
    }
    let descriptions = (!missing_branches.is_empty()).then(|| {
        let facts = statements::collect(body, tokens_source, version);
        let mut is_statement = vec![false; tokens_source.line_count() + 2];
        for line in facts.starts {
            if let Some(slot) = is_statement.get_mut(file_analysis.first_line(line) as usize) {
                *slot = true;
            }
        }
        arcdesc::describe(body, tokens_source, &file_analysis.multiline, &is_statement)
    });
    let exit_counts = analysis.arcs.as_ref().map(|arcs| &arcs.exit_counts);
    let contexts_by_line = ftr.item.file.contexts.as_ref();

    let mut lines: Vec<LineData> = Vec::with_capacity(html_lines.len());
    let mut counts: HashMap<String, (usize, usize)> = HashMap::new();
    for (index, html) in html_lines.into_iter().enumerate() {
        let number = index + 1;
        let lineno = number as i32;
        let mut short = Vec::new();
        let mut long = Vec::new();
        let category = if analysis.excluded.contains(&lineno) {
            "exc"
        } else if missing.contains(&lineno) {
            "mis"
        } else if let Some(destinations) = missing_branches.get(&lineno) {
            let exits = exit_counts
                .and_then(|counts| counts.get(&lineno))
                .copied()
                .unwrap_or(0);
            if destinations.len() == exits as usize {
                short.push("anywhere".to_string());
                long.push(format!(
                    "line {lineno} didn't jump anywhere: it always raised an exception."
                ));
            } else {
                for &to in destinations {
                    short.push(if to < 0 {
                        "exit".to_string()
                    } else {
                        to.to_string()
                    });
                    long.push(
                        descriptions
                            .as_ref()
                            .map_or_else(String::new, |d| d.missing(lineno, to)),
                    );
                }
            }
            "par"
        } else if analysis.statements.contains(&lineno) {
            "run"
        } else {
            ""
        };
        let category2 = if category.is_empty() {
            let first = file_analysis.first_line(lineno);
            if first == lineno {
                ""
            } else if analysis.excluded.contains(&first) {
                "exc2"
            } else if missing.contains(&first) {
                "mis2"
            } else if missing_branches.contains_key(&first) {
                "par2"
            } else if analysis.statements.contains(&first) {
                "run2"
            } else {
                ""
            }
        } else {
            ""
        };

        let mut contexts = Vec::new();
        let mut contexts_label = String::new();
        let mut context_list = false;
        if !category.is_empty() && config.show_contexts {
            let mut found: Vec<String> = contexts_by_line
                .and_then(|map| map.get(&lineno))
                .map(|set| {
                    set.iter()
                        .map(|c| {
                            if c.is_empty() {
                                EMPTY_CONTEXT.to_string()
                            } else {
                                c.clone()
                            }
                        })
                        .collect()
                })
                .unwrap_or_default();
            found.sort_by_cached_key(|c| HumanKey::new(c));
            if found.len() == 1 && found[0] == EMPTY_CONTEXT {
                contexts_label = EMPTY_CONTEXT.to_string();
            } else {
                contexts_label = format!("{} ctx", found.len());
                context_list = !found.is_empty();
            }
            for context in &found {
                let next = counts.len();
                counts.entry(context.clone()).or_insert((0, next)).0 += 1;
            }
            contexts = found;
        }

        let annotate = (!short.is_empty()).then(|| {
            short
                .iter()
                .map(|d| format!("{number}&#x202F;&#x219B;&#x202F;{d}"))
                .collect::<Vec<_>>()
                .join(",&nbsp;&nbsp; ")
        });
        let annotate_long = long.into_iter().next();
        let category = if category.is_empty() {
            category2
        } else {
            category
        };
        lines.push(LineData {
            number,
            html,
            css_class: category_class(category),
            contexts,
            contexts_label,
            context_list,
            context_str: String::new(),
            annotate,
            annotate_long,
        });
    }

    // `Counter.most_common`: by count, ties in first-seen order.
    let mut ordered: Vec<(&String, &(usize, usize))> = counts.iter().collect();
    ordered.sort_by(|a, b| b.1.0.cmp(&a.1.0).then(a.1.1.cmp(&b.1.1)));
    let codes: HashMap<&str, String> = ordered
        .iter()
        .enumerate()
        .map(|(code, (context, _))| (context.as_str(), encode_int(code)))
        .collect();
    let contexts_json = (!ordered.is_empty()).then(|| {
        let mut json = String::from("{");
        for (code, (context, _)) in ordered.iter().enumerate() {
            json.push_str(if code == 0 { "\n  " } else { ",\n  " });
            crate::json::string(&encode_int(code), &mut json);
            json.push_str(": ");
            crate::json::string(context, &mut json);
        }
        json.push_str("\n}");
        json.replace('<', "\\u003c")
            .replace('>', "\\u003e")
            .replace('&', "\\u0026")
    });
    for line in &mut lines {
        if line.context_list {
            let encoded: Vec<&str> = line
                .contexts
                .iter()
                .map(|c| codes[c.as_str()].as_str())
                .collect();
            let width = encoded.iter().map(|e| e.chars().count()).max().unwrap_or(0);
            let mut text = width.to_string();
            for code in encoded {
                let _ = write!(text, "{code:<width$}");
            }
            line.context_str = text;
        }
    }

    let mut ctx = PyfileContext {
        globals,
        relative_filename: &ftr.item.file.relname,
        nums: &ftr.nums,
        lines: &lines,
        contexts_json: contexts_json.as_deref(),
        prev_html: &ftr.prev_html,
        next_html: &ftr.next_html,
        line: 0,
    };
    let mut html = String::with_capacity(source.text.len() * 4 + 8192);
    templite::render(&PYFILE, &mut ctx, &mut html);
    templite::finish(&html)
}
