//! The JSON of coverage.py's `jsonreport.py`, written byte for byte as
//! `json.dump` writes it.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::Write;

use crate::analysis::FileAnalysis;
use crate::arcs::Arc;
use crate::regions::RegionKind;
use crate::report::Results;
use crate::xml::COVERAGE_VERSION;

const FORMAT_VERSION: i64 = 3;

/// coverage.py's `Numbers`, less `n_files`, which the JSON never shows.
#[derive(Default, Clone, Copy)]
struct Numbers {
    statements: usize,
    excluded: usize,
    missing: usize,
    branches: usize,
    partial_branches: usize,
    missing_branches: usize,
}

impl Numbers {
    fn add(&mut self, other: Numbers) {
        self.statements += other.statements;
        self.excluded += other.excluded;
        self.missing += other.missing;
        self.branches += other.branches;
        self.partial_branches += other.partial_branches;
        self.missing_branches += other.missing_branches;
    }

    fn executed(&self) -> usize {
        self.statements - self.missing
    }

    fn executed_branches(&self) -> usize {
        self.branches - self.missing_branches
    }

    fn pc_covered(&self) -> f64 {
        percent(
            self.executed() + self.executed_branches(),
            self.statements + self.branches,
        )
    }

    fn summary(&self, has_arcs: bool, precision: usize) -> Value {
        let mut summary = Object::default();
        let pc_statements = percent(self.executed(), self.statements);
        summary.insert("covered_lines", Value::count(self.executed()));
        summary.insert("num_statements", Value::count(self.statements));
        summary.insert("percent_covered", Value::Float(self.pc_covered()));
        summary.insert(
            "percent_covered_display",
            Value::Str(display_covered(self.pc_covered(), precision)),
        );
        summary.insert("missing_lines", Value::count(self.missing));
        summary.insert("excluded_lines", Value::count(self.excluded));
        summary.insert("percent_statements_covered", Value::Float(pc_statements));
        summary.insert(
            "percent_statements_covered_display",
            Value::Str(display_covered(pc_statements, precision)),
        );
        if has_arcs {
            let pc_branches = percent(self.executed_branches(), self.branches);
            summary.insert("num_branches", Value::count(self.branches));
            summary.insert("num_partial_branches", Value::count(self.partial_branches));
            summary.insert("covered_branches", Value::count(self.executed_branches()));
            summary.insert("missing_branches", Value::count(self.missing_branches));
            summary.insert("percent_branches_covered", Value::Float(pc_branches));
            summary.insert(
                "percent_branches_covered_display",
                Value::Str(display_covered(pc_branches, precision)),
            );
        }
        Value::Object(summary)
    }
}

fn percent(numerator: usize, denominator: usize) -> f64 {
    if denominator > 0 {
        100.0 * numerator as f64 / denominator as f64
    } else {
        100.0
    }
}

/// coverage.py's `display_covered`: never "0" or "100" unless exactly so.
fn display_covered(pc: f64, precision: usize) -> String {
    let near0 = 1.0 / 10f64.powi(precision as i32);
    let pc = if 0.0 < pc && pc < near0 {
        near0
    } else if 100.0 - near0 < pc && pc < 100.0 {
        100.0 - near0
    } else {
        pc
    };
    format!("{pc:.precision$}")
}

/// coverage.py's `Analysis`, for a whole file or narrowed to a region.
struct Analysis {
    statements: BTreeSet<i32>,
    excluded: BTreeSet<i32>,
    executed: BTreeSet<i32>,
    /// `None` when the data holds lines only.
    arcs: Option<Arcs>,
}

#[derive(Default)]
struct Arcs {
    possible: BTreeSet<Arc>,
    executed: BTreeSet<Arc>,
    exit_counts: BTreeMap<i32, u32>,
    no_branch: BTreeSet<i32>,
}

impl Arcs {
    fn is_branch(&self, line: i32) -> bool {
        self.exit_counts.get(&line).is_some_and(|count| *count > 1)
    }
}

impl Analysis {
    fn of_file(analysis: &FileAnalysis, results: &Results) -> Analysis {
        let arcs = match (&analysis.arcs, &results.branches) {
            (Some(arcs), Some(branches)) => Some(Arcs {
                possible: arcs.possible.clone(),
                executed: branches.executed_arcs.clone(),
                exit_counts: arcs.exit_counts.clone(),
                no_branch: analysis.no_branch.clone(),
            }),
            _ => None,
        };
        Analysis {
            statements: analysis.statements.clone(),
            excluded: analysis.excluded.clone(),
            executed: analysis
                .statements
                .difference(&results.missing)
                .copied()
                .collect(),
            arcs,
        }
    }

    fn missing(&self) -> BTreeSet<i32> {
        self.statements
            .difference(&self.executed)
            .copied()
            .collect()
    }

    /// `missing_branch_arcs`, flattened the way `_convert_branch_arcs` does.
    fn missing_branch_arcs(&self) -> Vec<Arc> {
        let Some(arcs) = &self.arcs else {
            return Vec::new();
        };
        arcs.possible
            .iter()
            .filter(|arc @ (from, to)| {
                !arcs.executed.contains(arc)
                    && !arcs.no_branch.contains(from)
                    && !self.excluded.contains(to)
                    && arcs.is_branch(*from)
            })
            .copied()
            .collect()
    }

    /// `executed_branch_arcs`, flattened.
    fn executed_branch_arcs(&self) -> Vec<Arc> {
        let Some(arcs) = &self.arcs else {
            return Vec::new();
        };
        arcs.executed
            .iter()
            .filter(|arc| arcs.possible.contains(arc) && arcs.is_branch(arc.0))
            .copied()
            .collect()
    }

    fn numbers(&self, missing: &BTreeSet<i32>, missing_arcs: &[Arc]) -> Numbers {
        let branches = self.arcs.as_ref().map_or(0, |arcs| {
            arcs.exit_counts
                .values()
                .filter(|count| **count > 1)
                .map(|count| *count as usize)
                .sum()
        });
        Numbers {
            statements: self.statements.len(),
            excluded: self.excluded.len(),
            missing: missing.len(),
            branches,
            partial_branches: missing_arcs
                .iter()
                .filter(|(from, _)| !missing.contains(from))
                .count(),
            missing_branches: missing_arcs.len(),
        }
    }

    /// `AnalysisNarrower`: one analysis per set of lines. The sets don't
    /// overlap, so each arc goes to the regions of its two ends.
    fn narrow(&self, regions: &[&BTreeSet<i32>]) -> Vec<Analysis> {
        let mut buckets: Vec<Arcs> = regions.iter().map(|_| Arcs::default()).collect();
        if let Some(arcs) = &self.arcs {
            let mut region_of: HashMap<i32, usize> = HashMap::new();
            for (index, lines) in regions.iter().enumerate() {
                for line in lines.iter() {
                    region_of.insert(*line, index);
                }
            }
            let ends = |arc: &Arc| [arc.0, arc.1].map(|line| region_of.get(&line).copied());
            for arc in &arcs.possible {
                for index in ends(arc).into_iter().flatten() {
                    buckets[index].possible.insert(*arc);
                }
            }
            for arc in &arcs.executed {
                for index in ends(arc).into_iter().flatten() {
                    buckets[index].executed.insert(*arc);
                }
            }
            for (line, count) in &arcs.exit_counts {
                if let Some(index) = region_of.get(line) {
                    buckets[*index].exit_counts.insert(*line, *count);
                }
            }
        }
        let within = |set: &BTreeSet<i32>, lines: &BTreeSet<i32>| -> BTreeSet<i32> {
            if set.len() < lines.len() {
                set.intersection(lines).copied().collect()
            } else {
                lines.intersection(set).copied().collect()
            }
        };
        regions
            .iter()
            .zip(buckets)
            .map(|(lines, mut bucket)| Analysis {
                statements: within(&self.statements, lines),
                excluded: within(&self.excluded, lines),
                executed: within(&self.executed, lines),
                arcs: self.arcs.as_ref().map(|arcs| {
                    bucket.no_branch = within(&arcs.no_branch, lines);
                    bucket
                }),
            })
            .collect()
    }

    /// The fields a file and each of its regions share, and the numbers.
    fn report(&self, precision: usize, start_line: Option<i32>) -> (Object, Numbers) {
        let missing = self.missing();
        let missing_arcs = self.missing_branch_arcs();
        let numbers = self.numbers(&missing, &missing_arcs);
        let has_arcs = self.arcs.is_some();
        let mut out = Object::default();
        out.insert("executed_lines", Value::lines(&self.executed));
        out.insert("summary", numbers.summary(has_arcs, precision));
        out.insert("missing_lines", Value::lines(&missing));
        out.insert("excluded_lines", Value::lines(&self.excluded));
        if let Some(start_line) = start_line {
            out.insert("start_line", Value::Int(start_line.into()));
        }
        if has_arcs {
            out.insert(
                "executed_branches",
                Value::arcs(&self.executed_branch_arcs()),
            );
            out.insert("missing_branches", Value::arcs(&missing_arcs));
        }
        (out, numbers)
    }
}

pub struct Report {
    has_arcs: bool,
    precision: usize,
    files: Object,
    total: Numbers,
}

impl Report {
    pub fn new(has_arcs: bool, precision: usize) -> Report {
        Report {
            has_arcs,
            precision,
            files: Object::default(),
            total: Numbers::default(),
        }
    }

    /// Adds a file under `key`, its path relative to the current directory. A
    /// later file with the same key replaces the entry but both count in the totals.
    pub fn add_file(&mut self, key: &str, analysis: &FileAnalysis, results: &Results) {
        let whole = Analysis::of_file(analysis, results);
        let (mut file, numbers) = whole.report(self.precision, None);
        self.total.add(numbers);

        let regions = analysis
            .regions
            .as_ref()
            .expect("the JSON report analyzes regions");
        for (kind, plural) in [
            (RegionKind::Function, "functions"),
            (RegionKind::Class, "classes"),
        ] {
            let mut of_kind: Vec<_> = regions.regions.iter().filter(|r| r.kind == kind).collect();
            let mut outside: BTreeSet<i32> = (1..=regions.line_count as i32).collect();
            for region in &of_kind {
                for line in &region.lines {
                    outside.remove(line);
                }
            }
            let mut line_sets: Vec<&BTreeSet<i32>> = of_kind.iter().map(|r| &r.lines).collect();
            line_sets.push(&outside);
            let mut narrowed = whole.narrow(&line_sets);
            let outside_analysis = narrowed.pop().expect("the outside lines are narrowed last");

            let mut ordered: Vec<_> = of_kind.drain(..).zip(narrowed).collect();
            ordered.sort_by_key(|(region, _)| region.start);
            // The first same-named region with statements keeps the name.
            let named: HashSet<&str> = ordered
                .iter()
                .filter(|(_, narrowed)| !narrowed.statements.is_empty())
                .map(|(region, _)| region.name.as_str())
                .collect();
            let mut data = Object::default();
            for (region, narrowed) in &ordered {
                let mut name = region.name.clone();
                if data.contains(&name)
                    || (named.contains(name.as_str()) && narrowed.statements.is_empty())
                {
                    let _ = write!(name, "@{}", region.start);
                }
                let (value, _) = narrowed.report(self.precision, Some(region.start));
                data.insert(name, Value::Object(value));
            }
            let start = outside.first().copied().unwrap_or(1);
            let (value, _) = outside_analysis.report(self.precision, Some(start));
            data.insert("", Value::Object(value));
            file.insert(plural, Value::Object(data));
        }
        self.files.insert(key, Value::Object(file));
    }

    /// Renders the document; returns it with the total percentage covered.
    pub fn render(self, pretty: bool, timestamp: &str) -> (String, f64) {
        let mut meta = Object::default();
        meta.insert("format", Value::Int(FORMAT_VERSION));
        meta.insert("version", Value::Str(COVERAGE_VERSION.to_string()));
        meta.insert("timestamp", Value::Str(timestamp.to_string()));
        meta.insert("branch_coverage", Value::Bool(self.has_arcs));
        meta.insert("show_contexts", Value::Bool(false));

        let mut document = Object::default();
        document.insert("meta", Value::Object(meta));
        document.insert("files", Value::Object(self.files));
        document.insert("totals", self.total.summary(self.has_arcs, self.precision));

        let mut out = String::new();
        Value::Object(document).write(pretty.then_some(4), 0, &mut out);
        let total = if self.total.statements == 0 {
            0.0
        } else {
            self.total.pc_covered()
        };
        (out, total)
    }
}

/// A JSON value whose objects keep insertion order, as Python dicts do.
enum Value {
    Int(i64),
    Float(f64),
    Bool(bool),
    Str(String),
    List(Vec<Value>),
    Object(Object),
}

#[derive(Default)]
struct Object {
    entries: Vec<(String, Value)>,
    index: HashMap<String, usize>,
}

impl Object {
    /// Assigning to an existing key keeps its place, as in a Python dict.
    fn insert(&mut self, key: impl Into<String>, value: Value) {
        let key = key.into();
        match self.index.get(&key) {
            Some(&slot) => self.entries[slot].1 = value,
            None => {
                self.index.insert(key.clone(), self.entries.len());
                self.entries.push((key, value));
            }
        }
    }

    fn contains(&self, key: &str) -> bool {
        self.index.contains_key(key)
    }
}

impl Value {
    fn count(n: usize) -> Value {
        Value::Int(n as i64)
    }

    fn lines(lines: &BTreeSet<i32>) -> Value {
        Value::List(
            lines
                .iter()
                .map(|line| Value::Int((*line).into()))
                .collect(),
        )
    }

    fn arcs(arcs: &[Arc]) -> Value {
        Value::List(
            arcs.iter()
                .map(|(from, to)| {
                    Value::List(vec![Value::Int((*from).into()), Value::Int((*to).into())])
                })
                .collect(),
        )
    }

    /// `json.dump` with `indent=None` or `indent=4`.
    fn write(&self, indent: Option<usize>, depth: usize, out: &mut String) {
        let newline = |out: &mut String, depth: usize| {
            if let Some(width) = indent {
                out.push('\n');
                out.extend(std::iter::repeat_n(' ', width * depth));
            }
        };
        let separator = if indent.is_some() { "," } else { ", " };
        match self {
            Value::Int(n) => {
                let _ = write!(out, "{n}");
            }
            Value::Float(f) => float_repr(*f, out),
            Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Value::Str(s) => string(s, out),
            Value::List(items) if items.is_empty() => out.push_str("[]"),
            Value::List(items) => {
                out.push('[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push_str(separator);
                    }
                    newline(out, depth + 1);
                    item.write(indent, depth + 1, out);
                }
                newline(out, depth);
                out.push(']');
            }
            Value::Object(object) if object.entries.is_empty() => out.push_str("{}"),
            Value::Object(object) => {
                out.push('{');
                for (i, (key, value)) in object.entries.iter().enumerate() {
                    if i > 0 {
                        out.push_str(separator);
                    }
                    newline(out, depth + 1);
                    string(key, out);
                    out.push_str(": ");
                    value.write(indent, depth + 1, out);
                }
                newline(out, depth);
                out.push('}');
            }
        }
    }
}

/// Python's `float.__repr__`, for the finite values a report holds.
fn float_repr(f: f64, out: &mut String) {
    if f != 0.0 && (f.abs() < 1e-4 || f.abs() >= 1e16) {
        let scientific = format!("{f:e}");
        let (mantissa, exponent) = scientific
            .split_once('e')
            .expect("`{:e}` always writes an exponent");
        let exponent: i32 = exponent.parse().expect("`{:e}` writes an integer exponent");
        let sign = if exponent < 0 { '-' } else { '+' };
        let _ = write!(out, "{mantissa}e{sign}{:02}", exponent.abs());
    } else {
        let start = out.len();
        let _ = write!(out, "{f}");
        if !out[start..].contains('.') {
            out.push_str(".0");
        }
    }
}

/// A JSON string with `ensure_ascii=True`: only printable ASCII stays as is.
fn string(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            ' '..='~' => out.push(c),
            _ => {
                let mut units = [0u16; 2];
                for unit in c.encode_utf16(&mut units) {
                    let _ = write!(out, "\\u{unit:04x}");
                }
            }
        }
    }
    out.push('"');
}

#[cfg(test)]
mod tests {
    use super::{display_covered, float_repr, string};

    #[test]
    fn float_repr_matches_python() {
        // Each expected string is Python's `repr(value)`.
        let cases = [
            (100.0, "100.0"),
            (0.0, "0.0"),
            (200.0 / 3.0, "66.66666666666667"),
            (100.0 / 7.0, "14.285714285714286"),
            (0.0001, "0.0001"),
            (0.00005, "5e-05"),
            (1.25e-7, "1.25e-07"),
            (12.5, "12.5"),
        ];
        for (value, expected) in cases {
            let mut out = String::new();
            float_repr(value, &mut out);
            assert_eq!(out, expected, "repr({value})");
        }
    }

    #[test]
    fn display_covered_matches_coverage_py() {
        // Each expected string is coverage.py's `display_covered(pc, precision)`.
        let cases = [
            (0.0, 0, "0"),
            (100.0, 0, "100"),
            (0.2, 0, "1"),
            (99.7, 0, "99"),
            (2.5, 0, "2"),
            (3.5, 0, "4"),
            (66.66666666666667, 2, "66.67"),
            (12.125, 2, "12.12"),
            (99.995, 2, "99.99"),
            (50.0, 1, "50.0"),
        ];
        for (pc, precision, expected) in cases {
            assert_eq!(
                display_covered(pc, precision),
                expected,
                "{pc} at {precision}"
            );
        }
    }

    #[test]
    fn strings_are_escaped_like_ensure_ascii() {
        // Each expected string is Python's `json.dumps(text)`.
        let cases = [
            ("a/b.py", r#""a/b.py""#),
            ("q\"\\", r#""q\"\\""#),
            ("caf\u{e9}", r#""caf\u00e9""#),
            ("\u{1f600}", r#""\ud83d\ude00""#),
            ("\u{7f}\u{1}", r#""\u007f\u0001""#),
        ];
        for (text, expected) in cases {
            let mut out = String::new();
            string(text, &mut out);
            assert_eq!(out, expected);
        }
    }
}
