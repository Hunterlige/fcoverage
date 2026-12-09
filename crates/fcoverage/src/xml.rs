// The Cobertura XML of coverage.py's `xmlreport.py`, written byte for byte
// as `xml.dom.minidom`'s `toprettyxml` writes it.

use std::collections::BTreeMap;
use std::fmt::Write;

use crate::analysis::FileAnalysis;
use crate::data::COVERAGE_VERSION;
use crate::paths::HumanKey;
use crate::report::Results;

const DTD_URL: &str =
    "https://raw.githubusercontent.com/cobertura/web/master/htdocs/xml/coverage-04.dtd";

#[derive(Default, Clone, Copy)]
pub struct Totals {
    pub hits: usize,
    pub lines: usize,
    pub branch_hits: usize,
    pub branches: usize,
}

impl Totals {
    fn add(&mut self, other: Totals) {
        self.hits += other.hits;
        self.lines += other.lines;
        self.branch_hits += other.branch_hits;
        self.branches += other.branches;
    }
}

// One file's `<line>` elements and its totals.
pub struct ClassLines {
    pub xml: String,
    pub totals: Totals,
}

#[derive(Default)]
struct Package {
    // `<class>` elements by relative file name; a later file with the same
    // name replaces the element but both count in the totals.
    classes: BTreeMap<String, String>,
    totals: Totals,
}

#[derive(Default)]
pub struct Report {
    packages: BTreeMap<String, Package>,
}

// coverage.py's `rate`: never "0" or "1" unless exactly so.
fn rate(hit: usize, num: usize) -> String {
    if num == 0 || hit == num {
        return "1".to_string();
    }
    if hit == 0 {
        return "0".to_string();
    }
    let fraction = (hit as f64 / num as f64).clamp(0.0001, 0.9999);
    // `f"{fraction:.4g}"`: four significant digits, trailing zeros dropped.
    // The clamp keeps the exponent in -4..=-1, where %g never goes scientific.
    let scientific = format!("{fraction:.3e}");
    let exponent: i32 = scientific
        .split_once('e')
        .map_or(0, |(_, e)| e.parse().unwrap_or(0));
    let decimals = (3 - exponent).max(0) as usize;
    let fixed = format!("{fraction:.decimals$}");
    fixed
        .trim_end_matches('0')
        .trim_end_matches('.')
        .to_string()
}

fn escape(text: &str, attribute: bool, out: &mut String) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' if attribute => out.push_str("&quot;"),
            '\r' if attribute => out.push_str("&#13;"),
            '\n' if attribute => out.push_str("&#10;"),
            '\t' if attribute => out.push_str("&#9;"),
            c => out.push(c),
        }
    }
}

fn attribute(out: &mut String, name: &str, value: &str) {
    out.push(' ');
    out.push_str(name);
    out.push_str("=\"");
    escape(value, true, out);
    out.push('"');
}

pub fn class_lines(analysis: &FileAnalysis, results: &Results) -> ClassLines {
    let mut xml = String::with_capacity(analysis.statements.len() * 40);
    for line in &analysis.statements {
        let hit = !results.missing.contains(line);
        let _ = write!(
            xml,
            "\t\t\t\t\t\t<line number=\"{line}\" hits=\"{}\"",
            hit as u8
        );
        if let Some(branches) = &results.branches {
            if let Some((total, taken)) = branches.stats.get(line) {
                let percent = 100 * taken / total;
                let _ = write!(
                    xml,
                    " branch=\"true\" condition-coverage=\"{percent}% ({taken}/{total})\""
                );
            }
            if let Some(missing) = branches.missing_arcs.get(line) {
                xml.push_str(" missing-branches=\"");
                for (index, target) in missing.iter().enumerate() {
                    if index > 0 {
                        xml.push(',');
                    }
                    if *target < 0 {
                        xml.push_str("exit");
                    } else {
                        let _ = write!(xml, "{target}");
                    }
                }
                xml.push('"');
            }
        }
        xml.push_str("/>\n");
    }
    let lines = analysis.statements.len();
    let mut totals = Totals {
        hits: lines - results.missing.len(),
        lines,
        branch_hits: 0,
        branches: 0,
    };
    if let Some(branches) = &results.branches {
        // Summed over every branching line, a statement or not, as coverage.py does.
        for (total, taken) in branches.stats.values() {
            totals.branches += *total as usize;
            totals.branch_hits += *taken as usize;
        }
    }
    ClassLines { xml, totals }
}

impl Report {
    // Adds a file. `rel_name` is its path relative to its source root.
    pub fn add_class(
        &mut self,
        rel_name: &str,
        package_depth: usize,
        cwd: &str,
        has_arcs: bool,
        class: &ClassLines,
    ) {
        let dirname = rel_name.rsplit_once('/').map_or(".", |(dir, _)| dir);
        let dirname = if dirname.is_empty() { "." } else { dirname };
        let package_dir = dirname
            .split('/')
            .take(package_depth)
            .collect::<Vec<_>>()
            .join("/");
        let package_name = package_dir.replace('/', ".");
        let class_name = py_relpath(rel_name, &package_dir, cwd);
        let basename = class_name.as_str();

        let totals = class.totals;
        let mut xml = String::with_capacity(class.xml.len() + 256);
        xml.push_str("\t\t\t\t<class");
        attribute(&mut xml, "name", basename);
        attribute(&mut xml, "filename", rel_name);
        attribute(&mut xml, "complexity", "0");
        attribute(&mut xml, "line-rate", &rate(totals.hits, totals.lines));
        let branch_rate = if has_arcs {
            rate(totals.branch_hits, totals.branches)
        } else {
            "0".to_string()
        };
        attribute(&mut xml, "branch-rate", &branch_rate);
        xml.push_str(">\n\t\t\t\t\t<methods/>\n");
        if class.xml.is_empty() {
            xml.push_str("\t\t\t\t\t<lines/>\n");
        } else {
            xml.push_str("\t\t\t\t\t<lines>\n");
            xml.push_str(&class.xml);
            xml.push_str("\t\t\t\t\t</lines>\n");
        }
        xml.push_str("\t\t\t\t</class>\n");

        let package = self.packages.entry(package_name).or_default();
        package.classes.insert(rel_name.to_string(), xml);
        package.totals.add(totals);
    }

    // Renders the document; returns it with the total percentage covered.
    pub fn render(
        &self,
        source_paths: &[String],
        has_arcs: bool,
        timestamp_ms: u128,
    ) -> (String, f64) {
        let mut total = Totals::default();
        for package in self.packages.values() {
            total.add(package.totals);
        }
        let size: usize = self
            .packages
            .values()
            .flat_map(|p| p.classes.values())
            .map(String::len)
            .sum();
        let mut out = String::with_capacity(size + 4096 + self.packages.len() * 256);

        out.push_str("<?xml version=\"1.0\" ?>\n<coverage");
        attribute(&mut out, "version", COVERAGE_VERSION);
        attribute(&mut out, "timestamp", &timestamp_ms.to_string());
        attribute(&mut out, "lines-valid", &total.lines.to_string());
        attribute(&mut out, "lines-covered", &total.hits.to_string());
        attribute(&mut out, "line-rate", &rate(total.hits, total.lines));
        if has_arcs {
            attribute(&mut out, "branches-valid", &total.branches.to_string());
            attribute(&mut out, "branches-covered", &total.branch_hits.to_string());
            attribute(
                &mut out,
                "branch-rate",
                &rate(total.branch_hits, total.branches),
            );
        } else {
            attribute(&mut out, "branches-covered", "0");
            attribute(&mut out, "branches-valid", "0");
            attribute(&mut out, "branch-rate", "0");
        }
        attribute(&mut out, "complexity", "0");
        out.push_str(">\n");
        let _ = writeln!(
            out,
            "\t<!-- Generated by coverage.py: https://coverage.readthedocs.io/en/{COVERAGE_VERSION} -->"
        );
        let _ = writeln!(out, "\t<!-- Based on {DTD_URL} -->");

        let mut sources: Vec<&String> = source_paths.iter().collect();
        sources.sort_by_cached_key(|path| HumanKey::new(path));
        sources.dedup();
        if sources.is_empty() {
            out.push_str("\t<sources/>\n");
        } else {
            out.push_str("\t<sources>\n");
            for path in sources {
                out.push_str("\t\t<source>");
                escape(&neutralize_control(path), false, &mut out);
                out.push_str("</source>\n");
            }
            out.push_str("\t</sources>\n");
        }

        let mut packages: Vec<(&String, &Package)> = self.packages.iter().collect();
        packages.sort_by_cached_key(|(name, _)| HumanKey::new(name));
        if packages.is_empty() {
            out.push_str("\t<packages/>\n");
        } else {
            out.push_str("\t<packages>\n");
        }
        for (name, package) in &packages {
            out.push_str("\t\t<package");
            attribute(&mut out, "name", name);
            attribute(
                &mut out,
                "line-rate",
                &rate(package.totals.hits, package.totals.lines),
            );
            let branch_rate = if has_arcs {
                rate(package.totals.branch_hits, package.totals.branches)
            } else {
                "0".to_string()
            };
            attribute(&mut out, "branch-rate", &branch_rate);
            attribute(&mut out, "complexity", "0");
            out.push_str(">\n\t\t\t<classes>\n");
            let mut classes: Vec<(&String, &String)> = package.classes.iter().collect();
            classes.sort_by_cached_key(|(rel_name, _)| HumanKey::new(rel_name));
            for (_, class) in classes {
                out.push_str(class);
            }
            out.push_str("\t\t\t</classes>\n\t\t</package>\n");
        }
        if !packages.is_empty() {
            out.push_str("\t</packages>\n");
        }
        out.push_str("</coverage>\n");

        let denominator = total.lines + total.branches;
        let percent = if denominator == 0 {
            0.0
        } else {
            100.0 * (total.hits + total.branch_hits) as f64 / denominator as f64
        };
        (out, percent)
    }
}

// coverage.py's `neutralize_control`: unprintable characters become `?`.
pub fn neutralize_control(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { '?' } else { c })
        .collect()
}

// `os.path.relpath(path, start)`, both taken relative to `cwd`.
fn py_relpath(path: &str, start: &str, cwd: &str) -> String {
    let absolute = |p: &str| -> Vec<String> {
        let joined = if p.starts_with('/') {
            p.to_string()
        } else {
            format!("{cwd}/{p}")
        };
        let mut parts: Vec<String> = Vec::new();
        for part in joined.split('/') {
            match part {
                "" | "." => {}
                ".." => {
                    parts.pop();
                }
                other => parts.push(other.to_string()),
            }
        }
        parts
    };
    let (path, start) = (
        absolute(path),
        absolute(if start.is_empty() { "." } else { start }),
    );
    let common = path.iter().zip(&start).take_while(|(a, b)| a == b).count();
    let mut parts: Vec<String> = vec!["..".to_string(); start.len() - common];
    parts.extend(path[common..].iter().cloned());
    if parts.is_empty() {
        ".".to_string()
    } else {
        parts.join("/")
    }
}

#[cfg(test)]
mod tests {
    use super::rate;

    #[test]
    fn rate_matches_coverage_py() {
        // Each expected string is coverage.py's own `rate(hit, num)`.
        let cases = [
            (0, 5, "0"),
            (5, 5, "1"),
            (0, 0, "1"),
            (1, 3, "0.3333"),
            (2, 3, "0.6667"),
            (1, 100000, "0.0001"),
            (99999, 100000, "0.9999"),
            (1, 7, "0.1429"),
            (7244, 10000, "0.7244"),
            (1, 2, "0.5"),
            (1, 8, "0.125"),
            (3, 8, "0.375"),
            (999, 1000, "0.999"),
            (1, 1000, "0.001"),
            (12345, 99999, "0.1235"),
            (5, 16, "0.3125"),
            (1, 9999, "0.0001"),
            (9998, 9999, "0.9999"),
            (1, 10001, "0.0001"),
            (19, 20, "0.95"),
            (49999, 100000, "0.5"),
            (66665, 100000, "0.6666"),
            (1, 16, "0.0625"),
            (89, 2091, "0.04256"),
            (142, 3124, "0.04545"),
            (130, 210, "0.619"),
            (76, 77, "0.987"),
            (3312, 4324, "0.766"),
            (849, 1818, "0.467"),
            (1700, 1876, "0.9062"),
        ];
        for (hit, num, expected) in cases {
            assert_eq!(rate(hit, num), expected, "rate({hit}, {num})");
        }
    }
}
