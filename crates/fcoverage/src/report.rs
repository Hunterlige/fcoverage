//! A file's analysis joined with what was measured: coverage.py's
//! `analysis_from_file_reporter` and the parts of `Analysis` the XML needs.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::analysis::FileAnalysis;
use crate::arcs::Arc;

/// What the data file recorded for one source file, across all contexts.
#[derive(Default)]
pub struct Measured {
    pub arcs: Vec<Arc>,
    /// Only filled when the data file records lines instead of arcs.
    pub lines: Vec<i32>,
}

pub struct Results {
    pub missing: BTreeSet<i32>,
    /// `None` when the data file records lines only.
    pub branches: Option<BranchResults>,
}

pub struct BranchResults {
    pub executed_arcs: BTreeSet<Arc>,
    /// For each line with more than one exit: `(exits, exits taken)`.
    pub stats: BTreeMap<i32, (u32, u32)>,
    /// For each branching line, the destinations it never reached, ascending.
    pub missing_arcs: BTreeMap<i32, Vec<i32>>,
}

pub fn results(analysis: &FileAnalysis, measured: &Measured) -> Results {
    let Some(arcs) = &analysis.arcs else {
        let executed = analysis.first_lines(measured.lines.iter().copied());
        return Results {
            missing: analysis.statements.difference(&executed).copied().collect(),
            branches: None,
        };
    };

    let lines = measured
        .arcs
        .iter()
        .flat_map(|(from, to)| [*from, *to])
        .filter(|line| *line > 0);
    let executed = analysis.first_lines(lines);
    let missing = analysis.statements.difference(&executed).copied().collect();

    // A line with a single destination can only have gone there, so a recorded
    // self-arc on it is read as that arc.
    let mut destinations: HashMap<i32, (i32, usize)> = HashMap::new();
    for (from, to) in &arcs.possible {
        destinations
            .entry(*from)
            .and_modify(|entry| entry.1 += 1)
            .or_insert((*to, 1));
    }
    let translated = arcs.translate(&analysis.multiline, measured.arcs.iter().copied());
    let reduced = translated.into_iter().filter_map(|(from, to)| {
        if from != to {
            return Some((from, to));
        }
        match destinations.get(&from) {
            Some((only, 1)) => Some((from, *only)),
            _ => None,
        }
    });
    let executed_arcs = arcs.translate(&analysis.multiline, reduced);

    let mut missing_arcs: BTreeMap<i32, Vec<i32>> = BTreeMap::new();
    for arc in &arcs.possible {
        let (from, to) = *arc;
        let is_branch = arcs.exit_counts.get(&from).is_some_and(|count| *count > 1);
        if is_branch
            && !executed_arcs.contains(arc)
            && !analysis.no_branch.contains(&from)
            && !analysis.excluded.contains(&to)
        {
            missing_arcs.entry(from).or_default().push(to);
        }
    }
    let stats = arcs
        .exit_counts
        .iter()
        .filter(|(_, count)| **count > 1)
        .map(|(line, exits)| {
            let untaken = missing_arcs.get(line).map_or(0, Vec::len) as u32;
            (*line, (*exits, *exits - untaken))
        })
        .collect();

    Results {
        missing,
        branches: Some(BranchResults {
            executed_arcs,
            stats,
            missing_arcs,
        }),
    }
}
