//! `--dump-analysis`: each file's analysis as JSON Lines, with the keys of
//! `tools/reference.py`, so the two can be diffed field by field.

use std::fmt::Write as _;
use std::fs;
use std::io;

use crate::FileOutcome;

fn list(out: &mut String, key: &str, items: impl IntoIterator<Item = String>) {
    let items: Vec<String> = items.into_iter().collect();
    let _ = write!(out, "\"{key}\": [{}], ", items.join(", "));
}

fn map(out: &mut String, key: &str, items: impl IntoIterator<Item = (String, String)>) {
    let items: Vec<String> = items
        .into_iter()
        .map(|(name, value)| format!("\"{name}\": {value}"))
        .collect();
    let _ = write!(out, "\"{key}\": {{{}}}, ", items.join(", "));
}

pub fn write(path: &str, outcomes: &[FileOutcome]) -> io::Result<()> {
    let mut out = String::new();
    for file in outcomes {
        let name = file
            .measured_name
            .replace('\\', "\\\\")
            .replace('"', "\\\"");
        let (analysis, results) = match &file.outcome {
            Ok(outcome) => outcome,
            Err(err) => {
                let _ = writeln!(
                    out,
                    "{{\"file\": \"{name}\", \"error\": {:?}}}",
                    format!("{err:?}")
                );
                continue;
            }
        };
        let pair = |(a, b): &(i32, i32)| format!("[{a}, {b}]");
        let numbers = |lines: &[i32]| {
            format!(
                "[{}]",
                lines
                    .iter()
                    .map(i32::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        };
        out.push('{');
        list(
            &mut out,
            "statements",
            analysis.statements.iter().map(i32::to_string),
        );
        list(
            &mut out,
            "excluded",
            analysis.excluded.iter().map(i32::to_string),
        );
        map(
            &mut out,
            "multiline",
            analysis
                .multiline
                .entries()
                .map(|(line, first)| (line.to_string(), first.to_string())),
        );
        list(
            &mut out,
            "no_branch",
            analysis.no_branch.iter().map(i32::to_string),
        );
        list(
            &mut out,
            "missing",
            results.missing.iter().map(i32::to_string),
        );
        if let (Some(arcs), Some(branches)) = (&analysis.arcs, &results.branches) {
            list(&mut out, "arcs", arcs.possible.iter().map(pair));
            map(
                &mut out,
                "exit_counts",
                arcs.exit_counts
                    .iter()
                    .map(|(line, count)| (line.to_string(), count.to_string())),
            );
            list(
                &mut out,
                "executed_arcs",
                branches.executed_arcs.iter().map(pair),
            );
            map(
                &mut out,
                "branch_stats",
                branches.stats.iter().map(|(line, (total, taken))| {
                    (line.to_string(), format!("[{total}, {taken}]"))
                }),
            );
            map(
                &mut out,
                "missing_branch_arcs",
                branches
                    .missing_arcs
                    .iter()
                    .map(|(line, targets)| (line.to_string(), numbers(targets))),
            );
        }
        let _ = writeln!(out, "\"file\": \"{name}\"}}");
    }
    fs::write(path, out)
}
