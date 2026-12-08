// coverage.py's `results.py`: `Numbers` and `Analysis`, shared by every report.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::analysis::FileAnalysis;
use crate::arcs::Arc;
use crate::report::Results;

// coverage.py's `Numbers`, less `n_files`, which the JSON never shows.
#[derive(Default, Clone, Copy, Debug)]
pub struct Numbers {
    pub statements: usize,
    pub excluded: usize,
    pub missing: usize,
    pub branches: usize,
    pub partial_branches: usize,
    pub missing_branches: usize,
}

impl Numbers {
    pub fn add(&mut self, other: Numbers) {
        self.statements += other.statements;
        self.excluded += other.excluded;
        self.missing += other.missing;
        self.branches += other.branches;
        self.partial_branches += other.partial_branches;
        self.missing_branches += other.missing_branches;
    }

    pub fn executed(&self) -> usize {
        self.statements - self.missing
    }

    pub fn executed_branches(&self) -> usize {
        self.branches - self.missing_branches
    }

    pub fn pc_covered(&self) -> f64 {
        percent(
            self.executed() + self.executed_branches(),
            self.statements + self.branches,
        )
    }
}

pub fn percent(numerator: usize, denominator: usize) -> f64 {
    if denominator > 0 {
        100.0 * numerator as f64 / denominator as f64
    } else {
        100.0
    }
}

// coverage.py's `display_covered`: never "0" or "100" unless exactly so.
pub fn display_covered(pc: f64, precision: usize) -> String {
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

// coverage.py's `Analysis`, for a whole file or narrowed to a region.
pub struct Analysis {
    pub statements: BTreeSet<i32>,
    pub excluded: BTreeSet<i32>,
    pub executed: BTreeSet<i32>,
    // `None` when the data holds lines only.
    pub arcs: Option<Arcs>,
}

#[derive(Default)]
pub struct Arcs {
    pub possible: BTreeSet<Arc>,
    pub executed: BTreeSet<Arc>,
    pub exit_counts: BTreeMap<i32, u32>,
    pub no_branch: BTreeSet<i32>,
}

impl Arcs {
    pub fn is_branch(&self, line: i32) -> bool {
        self.exit_counts.get(&line).is_some_and(|count| *count > 1)
    }
}

impl Analysis {
    pub fn of_file(analysis: &FileAnalysis, results: &Results) -> Analysis {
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

    pub fn missing(&self) -> BTreeSet<i32> {
        self.statements
            .difference(&self.executed)
            .copied()
            .collect()
    }

    // `missing_branch_arcs`, flattened the way `_convert_branch_arcs` does.
    pub fn missing_branch_arcs(&self) -> Vec<Arc> {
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

    // `executed_branch_arcs`, flattened.
    pub fn executed_branch_arcs(&self) -> Vec<Arc> {
        let Some(arcs) = &self.arcs else {
            return Vec::new();
        };
        arcs.executed
            .iter()
            .filter(|arc| arcs.possible.contains(arc) && arcs.is_branch(arc.0))
            .copied()
            .collect()
    }

    pub fn numbers(&self, missing: &BTreeSet<i32>, missing_arcs: &[Arc]) -> Numbers {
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

    // `AnalysisNarrower`: one analysis per set of lines. The sets don't
    // overlap, so each arc goes to the regions of its two ends.
    pub fn narrow(&self, regions: &[&BTreeSet<i32>]) -> Vec<Analysis> {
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
}

impl Analysis {
    pub fn totals(&self) -> Numbers {
        let missing = self.missing();
        let missing_arcs = self.missing_branch_arcs();
        self.numbers(&missing, &missing_arcs)
    }
}
