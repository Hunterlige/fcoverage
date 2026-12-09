// coverage.py's `lcovreport.py`.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::Write;

use rayon::prelude::*;

use crate::Reported;
use crate::arcs::Arc;
use crate::config::Config;
use crate::regions::{CodeRegion, RegionKind};
use crate::results::{Analysis, Numbers};
use crate::source::Source;

pub fn render(config: &Config, reported: &[Reported], has_arcs: bool) -> (String, f64) {
    let _ = has_arcs;
    let mut order: Vec<&Reported> = reported.iter().collect();
    order.sort_by(|a, b| a.file.relname.cmp(&b.file.relname));

    let files: Vec<(Numbers, String)> = order
        .par_iter()
        .map(|item| {
            let analysis = Analysis::of_file(item.analysis, item.results);
            let numbers = analysis.totals();
            let mut out = String::new();
            if !(numbers.statements == 0 && config.skip_empty) {
                file_record(config, item, &analysis, numbers, &mut out);
            }
            (numbers, out)
        })
        .collect();

    let mut total = Numbers::default();
    let mut document = String::new();
    for (numbers, text) in &files {
        total.add(*numbers);
        document.push_str(text);
    }
    let percent = if total.statements > 0 {
        total.pc_covered()
    } else {
        0.0
    };
    (document, percent)
}

fn file_record(
    config: &Config,
    item: &Reported,
    analysis: &Analysis,
    numbers: Numbers,
    out: &mut String,
) {
    let _ = writeln!(out, "SF:{}", lcov_field(&item.file.relname));

    let source_lines: Vec<String> = if config.lcov_line_checksums {
        match Source::read(&item.file.filename) {
            Ok(source) => split_lines(&source.text),
            Err(_) => Vec::new(),
        }
    } else {
        Vec::new()
    };
    let missing = analysis.missing();
    for line in &analysis.statements {
        let hash = if source_lines.is_empty() {
            String::new()
        } else {
            let text = source_lines
                .get((*line - 1) as usize)
                .map_or("", String::as_str);
            format!(",{}", line_hash(text))
        };
        let hit = i32::from(!missing.contains(line));
        let _ = writeln!(out, "DA:{line},{hit}{hash}");
    }
    if numbers.statements > 0 {
        let _ = writeln!(out, "LF:{}", numbers.statements);
        let _ = writeln!(out, "LH:{}", numbers.executed());
    }

    if let Some(regions) = &item.analysis.regions {
        functions(&regions.regions, analysis, out);
    }
    if let Some(branches) = &item.results.branches
        && let Some(arcs) = &item.analysis.arcs
    {
        branch_records(analysis, branches, &arcs.actions, out);
    }
    out.push_str("end_of_record\n");
}

fn functions(regions: &[CodeRegion], analysis: &Analysis, out: &mut String) {
    let mut found: Vec<(i32, i32, &CodeRegion)> = regions
        .iter()
        .filter(|r| r.kind == RegionKind::Function && !r.lines.is_empty())
        .map(|r| {
            let first = r.start.min(*r.lines.first().unwrap());
            let last = r.start.max(*r.lines.last().unwrap());
            (first, last, r)
        })
        .collect();
    if found.is_empty() {
        return;
    }
    let line_sets: Vec<&BTreeSet<i32>> = found.iter().map(|(_, _, r)| &r.lines).collect();
    let narrowed = analysis.narrow(&line_sets);
    let mut by_region: Vec<(&CodeRegion, &Analysis)> = Vec::new();
    for ((_, _, region), narrow) in found.iter().zip(&narrowed) {
        by_region.push((region, narrow));
    }
    let mut order: Vec<usize> = (0..found.len()).collect();
    order.sort_by_key(|&i| (found[i].0, found[i].1));
    found = order.iter().map(|&i| found[i]).collect();
    let narrowed: Vec<&Analysis> = order.iter().map(|&i| by_region[i].1).collect();

    let mut functions_found = 0;
    let mut functions_hit = 0;
    let mut names: HashSet<String> = HashSet::new();
    for ((first, last, region), narrow) in found.iter().zip(narrowed) {
        let statements = narrow.statements.len();
        if statements == 0 {
            continue;
        }
        let executed = statements - narrow.missing().len();
        functions_found += 1;
        let hit = i32::from(executed > 0);
        functions_hit += hit;
        let mut name = lcov_field(&region.name);
        if names.contains(&name) {
            name.push_str(&format!("@{first}"));
        } else {
            names.insert(name.clone());
        }
        let _ = writeln!(out, "FN:{first},{last},{name}");
        let _ = writeln!(out, "FNDA:{hit},{name}");
    }
    let _ = writeln!(out, "FNF:{functions_found}");
    let _ = writeln!(out, "FNH:{functions_hit}");
}

fn branch_records(
    analysis: &Analysis,
    branches: &crate::report::BranchResults,
    actions: &HashMap<Arc, String>,
    out: &mut String,
) {
    let mut executed: BTreeMap<i32, Vec<i32>> = BTreeMap::new();
    for (from, to) in analysis.executed_branch_arcs() {
        executed.entry(from).or_default().push(to);
    }
    let empty = Vec::new();
    for line in &analysis.statements {
        let Some((_, taken)) = branches.stats.get(line) else {
            continue;
        };
        let missing = branches.missing_arcs.get(line).unwrap_or(&empty);
        let mut destinations: Vec<(i32, &str)> = if *taken == 0 {
            missing.iter().map(|dst| (*dst, "-")).collect()
        } else {
            let mut all: Vec<(i32, &str)> = executed
                .get(line)
                .unwrap_or(&empty)
                .iter()
                .map(|dst| (*dst, "1"))
                .collect();
            all.extend(missing.iter().map(|dst| (*dst, "0")));
            all
        };
        destinations.sort_by(|a, b| ((a.0 < 0), a).cmp(&((b.0 < 0), b)));
        for (dst, hit) in destinations {
            let branch = lcov_field(&match actions.get(&(*line, dst)) {
                Some(action) => action.clone(),
                None if dst < 0 => "jump to the function exit".to_string(),
                None => format!("jump to line {dst}"),
            });
            let _ = writeln!(out, "BRDA:{line},0,{branch},{hit}");
        }
    }
    let total: u32 = branches.stats.values().map(|(t, _)| *t).sum();
    let hit: u32 = branches.stats.values().map(|(_, k)| *k).sum();
    if total > 0 {
        let _ = writeln!(out, "BRF:{total}");
        let _ = writeln!(out, "BRH:{hit}");
    }
}

fn lcov_field(text: &str) -> String {
    text.chars()
        .map(|ch| if is_printable(ch) { ch } else { '?' })
        .collect()
}

// `str.isprintable`, less the unassigned code points.
fn is_printable(ch: char) -> bool {
    if ch == ' ' {
        return true;
    }
    if ch.is_control() || ch.is_whitespace() {
        return false;
    }
    !matches!(ch,
        '\u{ad}' | '\u{600}'..='\u{605}' | '\u{61c}' | '\u{6dd}' | '\u{70f}'
        | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
        | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{206f}' | '\u{feff}'
        | '\u{fff9}'..='\u{fffb}' | '\u{e000}'..='\u{f8ff}'
        | '\u{f0000}'..='\u{10ffff}')
}

// `str.splitlines()` on text that always ends with a line break.
fn split_lines(text: &str) -> Vec<String> {
    let mut lines = Vec::new();
    let mut current = String::new();
    for ch in text.chars() {
        if matches!(
            ch,
            '\n' | '\x0b' | '\x0c' | '\x1c' | '\x1d' | '\x1e' | '\u{85}' | '\u{2028}' | '\u{2029}'
        ) {
            lines.push(std::mem::take(&mut current));
        } else {
            current.push(ch);
        }
    }
    if !current.is_empty() {
        lines.push(current);
    }
    lines
}

fn line_hash(line: &str) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let digest = md5(line.as_bytes());
    let mut out = String::new();
    for chunk in digest.chunks(3) {
        let n = chunk.iter().fold(0u32, |acc, b| (acc << 8) | *b as u32) << (8 * (3 - chunk.len()));
        let chars = chunk.len() + 1;
        for i in 0..chars {
            out.push(ALPHABET[((n >> (18 - 6 * i)) & 63) as usize] as char);
        }
    }
    out
}

fn md5(data: &[u8]) -> [u8; 16] {
    const SHIFTS: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5,
        9, 14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10,
        15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    ];
    let constants: Vec<u32> = (0..64)
        .map(|i| ((i as f64 + 1.0).sin().abs() * 4294967296.0) as u32)
        .collect();
    let mut state: [u32; 4] = [0x67452301, 0xefcdab89, 0x98badcfe, 0x10325476];
    let mut message = data.to_vec();
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&((data.len() as u64).wrapping_mul(8)).to_le_bytes());
    for block in message.chunks(64) {
        let words: Vec<u32> = block
            .chunks(4)
            .map(|w| u32::from_le_bytes([w[0], w[1], w[2], w[3]]))
            .collect();
        let [mut a, mut b, mut c, mut d] = state;
        for i in 0..64 {
            let (f, g) = match i / 16 {
                0 => ((b & c) | (!b & d), i),
                1 => ((d & b) | (!d & c), (5 * i + 1) % 16),
                2 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | !d), (7 * i) % 16),
            };
            let rotated = a
                .wrapping_add(f)
                .wrapping_add(constants[i])
                .wrapping_add(words[g])
                .rotate_left(SHIFTS[i]);
            a = d;
            d = c;
            c = b;
            b = b.wrapping_add(rotated);
        }
        state[0] = state[0].wrapping_add(a);
        state[1] = state[1].wrapping_add(b);
        state[2] = state[2].wrapping_add(c);
        state[3] = state[3].wrapping_add(d);
    }
    let mut digest = [0u8; 16];
    for (i, word) in state.iter().enumerate() {
        digest[i * 4..i * 4 + 4].copy_from_slice(&word.to_le_bytes());
    }
    digest
}
