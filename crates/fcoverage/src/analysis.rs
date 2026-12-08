// What one source file says about itself, independent of any measurement:
// coverage.py's `PythonParser` plus `PythonFileReporter.no_branch_lines`.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use ruff_python_parser::parse_module;

use crate::arcs::{self, Arc};
use crate::pyregex::LineRegex;
use crate::regions::{self, CodeRegion};
use crate::source::{Source, SourceError};
use crate::statements::{self, ExclusionRule};
use crate::tokens::{self, Multiline};

#[derive(Clone)]
pub struct Regexes {
    // `None` when the exclusion list is empty.
    pub exclude: Option<LineRegex>,
    pub partial: LineRegex,
}

pub struct FileAnalysis {
    pub statements: BTreeSet<i32>,
    pub excluded: BTreeSet<i32>,
    pub multiline: Multiline,
    // Lines whose untaken branches are not reported.
    pub no_branch: BTreeSet<i32>,
    // `None` when the data holds lines only, so arcs are never asked for.
    pub arcs: Option<ArcAnalysis>,
    // `None` unless asked for: only the JSON report reads them.
    pub regions: Option<FileRegions>,
}

pub struct FileRegions {
    pub regions: Vec<CodeRegion>,
    // `len(source.splitlines())`.
    pub line_count: usize,
}

pub struct ArcAnalysis {
    pub possible: BTreeSet<Arc>,
    pub exit_counts: BTreeMap<i32, u32>,
    with_jump_fixers: HashMap<Arc, Option<Arc>>,
    pub actions: HashMap<Arc, String>,
}

#[derive(Debug)]
pub enum AnalysisError {
    NoSource(String),
    NotPython(String),
    Other(String),
}

impl From<SourceError> for AnalysisError {
    fn from(err: SourceError) -> Self {
        match err {
            SourceError::NoSource(msg) => AnalysisError::NoSource(msg),
            SourceError::Other(msg) => AnalysisError::Other(msg),
        }
    }
}

impl FileAnalysis {
    pub fn first_line(&self, line: i32) -> i32 {
        self.multiline.first(line)
    }

    pub fn first_lines(&self, lines: impl IntoIterator<Item = i32>) -> BTreeSet<i32> {
        lines
            .into_iter()
            .map(|line| self.first_line(line))
            .collect()
    }
}

impl ArcAnalysis {
    // coverage.py's `translate_arcs`.
    pub fn translate(
        &self,
        multiline: &Multiline,
        arcs: impl IntoIterator<Item = Arc>,
    ) -> BTreeSet<Arc> {
        arcs.into_iter()
            .filter_map(|arc| fix_with_jump(&self.with_jump_fixers, arc))
            .map(|(from, to)| (multiline.first(from), multiline.first(to)))
            .collect()
    }
}

fn fix_with_jump(fixers: &HashMap<Arc, Option<Arc>>, arc: Arc) -> Option<Arc> {
    match fixers.get(&arc) {
        Some(replacement) => *replacement,
        None => Some(arc),
    }
}

pub fn analyze_file(
    filename: &str,
    regexes: &Regexes,
    want_arcs: bool,
    want_regions: bool,
) -> Result<FileAnalysis, AnalysisError> {
    let source = Source::read(filename)?;
    analyze(&source, filename, regexes, want_arcs, want_regions)
}

pub fn analyze(
    source: &Source,
    filename: &str,
    regexes: &Regexes,
    want_arcs: bool,
    want_regions: bool,
) -> Result<FileAnalysis, AnalysisError> {
    let parsed = parse_module(&source.text).map_err(|err| {
        AnalysisError::NotPython(format!(
            "Couldn't parse '{filename}' as Python source: '{}' at line {}",
            err.error,
            source.line_of(err.location.start().to_u32()),
        ))
    })?;
    let body = &parsed.syntax().body;

    // The exclusion regex runs before the multiline map exists, so its lines
    // are raw; the token pass and `first_lines` below bring them to first lines.
    let raw_excluded = match &regexes.exclude {
        Some(regex) => regex.lines_matching(source).map_err(AnalysisError::Other)?,
        None => Vec::new(),
    };
    let token_facts = tokens::scan(parsed.tokens(), source, raw_excluded.into_iter().collect());
    let multiline = token_facts.multiline;
    let mut excluded: BTreeSet<i32> = token_facts
        .excluded
        .iter()
        .map(|line| multiline.first(*line))
        .collect();

    let facts = statements::collect(body, source);
    let mut starts = facts.starts;
    starts.sort_unstable();
    starts.dedup();

    for rule in &facts.exclusion_rules {
        match rule {
            ExclusionRule::Definition { first, header, end } => {
                if excluded.range(*first..=*header).next().is_some() {
                    excluded.extend(*first..=*end);
                }
            }
            ExclusionRule::IrrefutableCase {
                body,
                continuation_code,
                pattern,
            } => {
                let in_body = |line: &&i32| (body.0..=body.1).contains(*line);
                let mut body_statements = starts
                    .iter()
                    .filter(in_body)
                    .chain(continuation_code.iter().filter(in_body));
                let any = starts.iter().any(|line| in_body(&line));
                if any && body_statements.all(|line| excluded.contains(line)) {
                    excluded.extend(pattern.0..=pattern.1);
                }
            }
        }
    }

    let mut ignored = vec![false; source.line_count() + 2];
    let lines_to_ignore = facts
        .docstrings
        .iter()
        .flat_map(|(first, last)| *first..=*last);
    for line in lines_to_ignore.chain(excluded.iter().copied()) {
        if let Some(entry) = ignored.get_mut(line as usize) {
            *entry = true;
        }
    }
    let statements: BTreeSet<i32> = starts
        .iter()
        .filter(|line| !ignored[**line as usize])
        .map(|line| multiline.first(*line))
        .filter(|line| !ignored[*line as usize])
        .collect();

    let no_branch = regexes
        .partial
        .lines_matching(source)
        .map_err(AnalysisError::Other)?
        .into_iter()
        .map(|line| multiline.first(line))
        .collect();

    let arcs = if want_arcs {
        let mut is_statement = vec![false; source.line_count() + 2];
        for line in &starts {
            is_statement[multiline.first(*line) as usize] = true;
        }
        let facts = arcs::analyze(body, source, &multiline, &is_statement)
            .map_err(|msg| AnalysisError::Other(format!("{msg} in '{filename}'")))?;
        let possible: BTreeSet<Arc> = facts
            .arcs
            .iter()
            .filter_map(|arc| fix_with_jump(&facts.with_jump_fixers, *arc))
            .map(|(from, to)| (multiline.first(from), multiline.first(to)))
            .filter(|(from, to)| from != to)
            .collect();
        let mut exit_counts = BTreeMap::new();
        for (from, to) in &possible {
            if !excluded.contains(from) && !excluded.contains(to) {
                *exit_counts.entry(*from).or_insert(0) += 1;
            }
        }
        Some(ArcAnalysis {
            possible,
            exit_counts,
            with_jump_fixers: facts.with_jump_fixers,
            actions: facts.actions,
        })
    } else {
        None
    };

    let regions = want_regions.then(|| FileRegions {
        regions: regions::code_regions(body, source),
        line_count: source.splitlines_count(),
    });

    Ok(FileAnalysis {
        statements,
        excluded,
        multiline,
        no_branch,
        arcs,
        regions,
    })
}
