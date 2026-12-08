// The JSON of coverage.py's `jsonreport.py`, written byte for byte as
// `json.dump` writes it.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::Write;

use crate::analysis::FileAnalysis;
use crate::arcs::Arc;
use crate::data::COVERAGE_VERSION;
use crate::regions::RegionKind;
use crate::report::Results;
use crate::results::{Analysis, Numbers, display_covered, percent};

const FORMAT_VERSION: i64 = 3;

fn summary(numbers: &Numbers, has_arcs: bool, precision: usize) -> Value {
    let mut summary = Object::default();
    let pc_statements = percent(numbers.executed(), numbers.statements);
    summary.insert("covered_lines", Value::count(numbers.executed()));
    summary.insert("num_statements", Value::count(numbers.statements));
    summary.insert("percent_covered", Value::Float(numbers.pc_covered()));
    summary.insert(
        "percent_covered_display",
        Value::Str(display_covered(numbers.pc_covered(), precision)),
    );
    summary.insert("missing_lines", Value::count(numbers.missing));
    summary.insert("excluded_lines", Value::count(numbers.excluded));
    summary.insert("percent_statements_covered", Value::Float(pc_statements));
    summary.insert(
        "percent_statements_covered_display",
        Value::Str(display_covered(pc_statements, precision)),
    );
    if has_arcs {
        let pc_branches = percent(numbers.executed_branches(), numbers.branches);
        summary.insert("num_branches", Value::count(numbers.branches));
        summary.insert(
            "num_partial_branches",
            Value::count(numbers.partial_branches),
        );
        summary.insert(
            "covered_branches",
            Value::count(numbers.executed_branches()),
        );
        summary.insert("missing_branches", Value::count(numbers.missing_branches));
        summary.insert("percent_branches_covered", Value::Float(pc_branches));
        summary.insert(
            "percent_branches_covered_display",
            Value::Str(display_covered(pc_branches, precision)),
        );
    }
    Value::Object(summary)
}

type Contexts = BTreeMap<i32, BTreeSet<String>>;

// The fields a file and each of its regions share, and the numbers.
fn report(
    analysis: &Analysis,
    precision: usize,
    start_line: Option<i32>,
    contexts: Option<(&Contexts, Option<&BTreeSet<i32>>)>,
) -> (Object, Numbers) {
    let missing = analysis.missing();
    let missing_arcs = analysis.missing_branch_arcs();
    let numbers = analysis.numbers(&missing, &missing_arcs);
    let has_arcs = analysis.arcs.is_some();
    let mut out = Object::default();
    out.insert("executed_lines", Value::lines(&analysis.executed));
    out.insert("summary", summary(&numbers, has_arcs, precision));
    out.insert("missing_lines", Value::lines(&missing));
    out.insert("excluded_lines", Value::lines(&analysis.excluded));
    if let Some(start_line) = start_line {
        out.insert("start_line", Value::Int(start_line.into()));
    }
    if let Some((contexts, lines)) = contexts {
        let mut by_line = Object::default();
        for (line, names) in contexts {
            if lines.is_none_or(|lines| lines.contains(line)) {
                by_line.insert(
                    line.to_string(),
                    Value::List(names.iter().map(|n| Value::Str(n.clone())).collect()),
                );
            }
        }
        out.insert("contexts", Value::Object(by_line));
    }
    if has_arcs {
        out.insert(
            "executed_branches",
            Value::arcs(&analysis.executed_branch_arcs()),
        );
        out.insert("missing_branches", Value::arcs(&missing_arcs));
    }
    (out, numbers)
}

pub struct Report {
    show_contexts: bool,
    has_arcs: bool,
    precision: usize,
    files: Object,
    total: Numbers,
}

impl Report {
    pub fn new(has_arcs: bool, precision: usize, show_contexts: bool) -> Report {
        Report {
            show_contexts,
            has_arcs,
            precision,
            files: Object::default(),
            total: Numbers::default(),
        }
    }

    // Adds a file under `key`, its path relative to the current directory. A
    // later file with the same key replaces the entry but both count in the totals.
    pub fn add_file(
        &mut self,
        key: &str,
        analysis: &FileAnalysis,
        results: &Results,
        contexts: Option<&Contexts>,
    ) {
        let empty = Contexts::new();
        let contexts = self.show_contexts.then(|| contexts.unwrap_or(&empty));
        let whole = Analysis::of_file(analysis, results);
        let (mut file, numbers) = report(&whole, self.precision, None, contexts.map(|c| (c, None)));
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
                let (value, _) = report(
                    narrowed,
                    self.precision,
                    Some(region.start),
                    contexts.map(|c| (c, Some(&region.lines))),
                );
                data.insert(name, Value::Object(value));
            }
            let start = outside.first().copied().unwrap_or(1);
            let (value, _) = report(
                &outside_analysis,
                self.precision,
                Some(start),
                contexts.map(|c| (c, Some(&outside))),
            );
            data.insert("", Value::Object(value));
            file.insert(plural, Value::Object(data));
        }
        self.files.insert(key, Value::Object(file));
    }

    // Renders the document; returns it with the total percentage covered.
    pub fn render(self, pretty: bool, timestamp: &str) -> (String, f64) {
        let mut meta = Object::default();
        meta.insert("format", Value::Int(FORMAT_VERSION));
        meta.insert("version", Value::Str(COVERAGE_VERSION.to_string()));
        meta.insert("timestamp", Value::Str(timestamp.to_string()));
        meta.insert("branch_coverage", Value::Bool(self.has_arcs));
        meta.insert("show_contexts", Value::Bool(self.show_contexts));

        let mut document = Object::default();
        document.insert("meta", Value::Object(meta));
        document.insert("files", Value::Object(self.files));
        document.insert(
            "totals",
            summary(&self.total, self.has_arcs, self.precision),
        );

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

// A JSON value whose objects keep insertion order, as Python dicts do.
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
    // Assigning to an existing key keeps its place, as in a Python dict.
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

    // `json.dump` with `indent=None` or `indent=4`.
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

// Python's `float.__repr__`, for the finite values a report holds.
pub fn float_repr(f: f64, out: &mut String) {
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

// A JSON string with `ensure_ascii=True`: only printable ASCII stays as is.
pub fn string(s: &str, out: &mut String) {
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
