// coverage.py's `report.py`: the `coverage report` table.

use std::cmp::Ordering;
use std::collections::BTreeMap;

use crate::Reported;
use crate::config::{Config, py_repr};
use crate::paths::HumanKey;
use crate::results::{Analysis, Numbers, display_covered};
use crate::xml::neutralize_control;

struct Row {
    name: String,
    numbers: Numbers,
    cover: String,
    missing: String,
}

enum Format {
    Text,
    Markdown,
    Total,
}

fn width(text: &str) -> usize {
    text.chars().count()
}

fn pad_left(text: &str, n: usize) -> String {
    format!("{}{text}", " ".repeat(n.saturating_sub(width(text))))
}

fn pad_right(text: &str, n: usize) -> String {
    format!("{text}{}", " ".repeat(n.saturating_sub(width(text))))
}

fn escape_markdown(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if c.is_ascii_punctuation() && !".,/-".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

fn plural(n: usize, thing: &str) -> String {
    format!("{n} {thing}{}", if n == 1 { "" } else { "s" })
}

fn format_lines(analysis: &Analysis, branches: bool) -> String {
    let missing = analysis.missing();
    let mut items: Vec<(i32, String)> = Vec::new();
    let mut start: Option<i32> = None;
    let mut end = 0;
    let mut missing_iter = missing.iter().peekable();
    for stmt in &analysis.statements {
        let Some(next) = missing_iter.peek() else {
            break;
        };
        if stmt == *next {
            missing_iter.next();
            if start.is_none() {
                start = Some(*stmt);
            }
            end = *stmt;
        } else if let Some(first) = start.take() {
            items.push((first, nice_pair(first, end)));
        }
    }
    if let Some(first) = start {
        items.push((first, nice_pair(first, end)));
    }
    if branches && analysis.arcs.is_some() {
        let mut exits: BTreeMap<i32, Vec<i32>> = BTreeMap::new();
        for (from, to) in analysis.missing_branch_arcs() {
            exits.entry(from).or_default().push(to);
        }
        for (line, tos) in exits {
            for to in tos {
                if !missing.contains(&line) && !missing.contains(&to) {
                    let dest = if to > 0 {
                        to.to_string()
                    } else {
                        "exit".to_string()
                    };
                    items.push((line, format!("{line}->{dest}")));
                }
            }
        }
    }
    items.sort();
    items
        .into_iter()
        .map(|item| item.1)
        .collect::<Vec<_>>()
        .join(", ")
}

fn nice_pair(start: i32, end: i32) -> String {
    if start == end {
        start.to_string()
    } else {
        format!("{start}-{end}")
    }
}

pub fn render(
    config: &Config,
    reported: &[Reported],
    has_arcs: bool,
) -> Result<(String, f64), String> {
    let format = match config.format.as_deref().unwrap_or("text") {
        "text" => Format::Text,
        "markdown" => Format::Markdown,
        "total" => Format::Total,
        other => return Err(format!("Unknown report format choice: {}", py_repr(other))),
    };
    let precision = config.precision;
    let mut total = Numbers::default();
    let mut skipped = 0;
    let mut empty = 0;
    let mut rows = Vec::new();
    for item in reported {
        let analysis = Analysis::of_file(item.analysis, item.results);
        let numbers = analysis.totals();
        total.add(numbers);
        if config.skip_covered && numbers.missing == 0 && numbers.partial_branches == 0 {
            skipped += 1;
        } else if config.skip_empty && numbers.statements == 0 {
            empty += 1;
        } else {
            rows.push(Row {
                name: neutralize_control(&item.file.relname),
                numbers,
                cover: display_covered(numbers.pc_covered(), precision),
                missing: if config.show_missing {
                    format_lines(&analysis, true)
                } else {
                    String::new()
                },
            });
        }
    }
    let total_pc = total.pc_covered();
    let total_str = display_covered(total_pc, precision);
    if matches!(format, Format::Total) {
        return Ok((format!("{total_str}\n"), total_pc));
    }

    let mut header = vec!["Name", "Stmts", "Miss"];
    if has_arcs {
        header.extend(["Branch", "BrPart"]);
    }
    header.push("Cover");
    if config.show_missing {
        header.push("Missing");
    }

    let sort = config
        .sort
        .clone()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "name".to_string());
    let lowered = sort.to_lowercase();
    let (reverse, column) = match lowered.chars().next() {
        Some('-') => (true, &lowered[1..]),
        Some('+') => (false, &lowered[1..]),
        _ => (false, lowered.as_str()),
    };
    let count = |row: &Row| match column {
        "stmts" => row.numbers.statements,
        "miss" => row.numbers.missing,
        "branch" => row.numbers.branches,
        _ => row.numbers.partial_branches,
    };
    let by_count = |rows: &mut Vec<Row>| {
        let cmp = |a: &Row, b: &Row| count(a).cmp(&count(b)).then_with(|| a.name.cmp(&b.name));
        rows.sort_by(|a, b| if reverse { cmp(b, a) } else { cmp(a, b) });
    };
    match column {
        "name" => {
            rows.sort_by_cached_key(|row| HumanKey::new(&row.name));
            if reverse {
                rows.reverse();
            }
        }
        "cover" => {
            let cmp = |a: &Row, b: &Row| -> Ordering {
                a.numbers
                    .pc_covered()
                    .partial_cmp(&b.numbers.pc_covered())
                    .unwrap_or(Ordering::Equal)
                    .then_with(|| a.name.cmp(&b.name))
            };
            rows.sort_by(|a, b| if reverse { cmp(b, a) } else { cmp(a, b) });
        }
        "stmts" | "miss" => by_count(&mut rows),
        "branch" | "brpart" if has_arcs => by_count(&mut rows),
        _ => return Err(format!("Invalid sorting option: {}", py_repr(&sort))),
    }

    let mut cells: Vec<Vec<String>> = Vec::new();
    for row in &rows {
        cells.push(row_cells(
            row,
            &row.name,
            &row.cover,
            has_arcs,
            config.show_missing,
        ));
    }
    let total_row = Row {
        name: "TOTAL".to_string(),
        numbers: total,
        cover: total_str.clone(),
        missing: String::new(),
    };
    let total_cells = row_cells(
        &total_row,
        "TOTAL",
        &total_str,
        has_arcs,
        config.show_missing,
    );

    let mut end_lines = Vec::new();
    if config.skip_covered && skipped > 0 {
        end_lines.push(format!(
            "\n{} skipped due to complete coverage.",
            plural(skipped, "file")
        ));
    }
    if config.skip_empty && empty > 0 {
        end_lines.push(format!("\n{} skipped.", plural(empty, "empty file")));
    }

    let mut out = String::new();
    let mut write = |line: String| {
        out.push_str(line.trim_end());
        out.push('\n');
    };
    match format {
        Format::Markdown => markdown(&header, &cells, &total_cells, &mut write),
        _ => text(&header, &cells, &total_cells, &mut write),
    }
    for line in end_lines {
        write(line);
    }
    Ok((out, total_pc))
}

fn row_cells(
    row: &Row,
    name: &str,
    cover: &str,
    has_arcs: bool,
    show_missing: bool,
) -> Vec<String> {
    let n = &row.numbers;
    let mut cells = vec![
        name.to_string(),
        n.statements.to_string(),
        n.missing.to_string(),
    ];
    if has_arcs {
        cells.push(n.branches.to_string());
        cells.push(n.partial_branches.to_string());
    }
    cells.push(cover.to_string());
    if show_missing {
        cells.push(row.missing.clone());
    }
    cells
}

fn text(header: &[&str], rows: &[Vec<String>], total: &[String], write: &mut impl FnMut(String)) {
    let cover = header.iter().position(|h| *h == "Cover").unwrap();
    let max_name = rows.iter().map(|r| width(&r[0])).chain([5]).max().unwrap() + 1;
    let max_n = (width(&total[cover]) + 2).max(width(" Cover")) + 1;
    let max_n = rows
        .iter()
        .map(|r| width(&r[cover]) + 2)
        .fold(max_n, usize::max);
    let head: String = header
        .iter()
        .map(|item| match *item {
            "Name" => pad_right(item, max_name),
            "Cover" => pad_left(item, max_n),
            "Missing" => pad_left(item, 10),
            _ => pad_left(item, 7),
        })
        .collect();
    let rule = "-".repeat(width(&head));
    write(head);
    write(rule.clone());
    let line = |values: &[String]| -> String {
        header
            .iter()
            .zip(values)
            .map(|(item, value)| match *item {
                "Name" => pad_right(value, max_name),
                "Cover" => format!("{}%", pad_left(value, max_n - 1)),
                "Missing" => format!("   {}", pad_right(value, 9)),
                _ => pad_left(value, 7),
            })
            .collect()
    };
    for row in rows {
        write(line(row));
    }
    if !rows.is_empty() {
        write(rule);
    }
    write(line(total));
}

fn markdown(
    header: &[&str],
    rows: &[Vec<String>],
    total: &[String],
    write: &mut impl FnMut(String),
) {
    let cover = header.iter().position(|h| *h == "Cover").unwrap();
    let max_name = rows
        .iter()
        .map(|r| width(&escape_markdown(&r[0])))
        .max()
        .unwrap_or(0)
        .max(width("**TOTAL**"))
        + 1;
    let max_n = (width(&total[cover]) + 6).max(width(" Cover "));
    let cell = |item: &str, value: &str, n: usize, total_row: bool| -> String {
        match item {
            "Name" if total_row => format!("|{} |", pad_right(value, max_name)),
            "Name" => format!("| {}|", pad_right(value, max_name)),
            "Cover" if total_row => format!("{} |", pad_left(value, n)),
            "Cover" => format!("{} |", pad_left(value, n)),
            "Missing" => format!("{} |", pad_left(value, 10)),
            _ => format!("{} |", pad_left(value, 9)),
        }
    };
    let head: Vec<String> = header
        .iter()
        .map(|item| cell(item, item, max_n, false))
        .collect();
    let mut rule = vec![pad_dashes("- |", width(&head[0]) - 1)];
    rule.extend(
        head[1..]
            .iter()
            .map(|item| pad_dashes("-: |", width(item) - 1)),
    );
    write(head.concat());
    write(format!("|{}", rule.join(" ")));
    for row in rows {
        let line: String = header
            .iter()
            .zip(row)
            .map(|(item, value)| {
                let value = escape_markdown(value);
                if *item == "Cover" {
                    format!("{}% |", pad_left(&value, max_n - 1))
                } else {
                    cell(item, &value, max_n - 1, false)
                }
            })
            .collect();
        write(line);
    }
    let line: String = header
        .iter()
        .zip(total)
        .map(|(item, value)| {
            let insert = if value.is_empty() {
                String::new()
            } else if *item == "Cover" {
                format!(" **{value}%**")
            } else {
                format!(" **{value}**")
            };
            cell(item, &insert, max_n, true)
        })
        .collect();
    write(line);
}

fn pad_dashes(text: &str, n: usize) -> String {
    format!("{}{text}", "-".repeat(n.saturating_sub(width(text))))
}
