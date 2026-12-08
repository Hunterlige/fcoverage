// Python `re` patterns, run the way `PythonParser.lines_matching` runs them.
//
// coverage.py joins its pattern lists into one alternation, `(?:a)|(?:b)|...`,
// and scans the file with `re.finditer`. Here each alternative is its own
// compiled regex and the scan merges them, which finds the same matches: an
// alternation matches at the leftmost position where any alternative does,
// and there takes the first alternative that does. Separate regexes let the
// `regex` crate's DFA run every alternative that needs no lookaround, leaving
// the backtracking engine only the ones that do.

use crate::source::Source;

#[derive(Clone)]
enum Alternative {
    Plain(regex::Regex),
    // Needs lookaround or backreferences.
    Fancy(fancy_regex::Regex),
}

// Clone one per thread: a regex shared across threads contends on its scratch space.
#[derive(Clone)]
pub struct LineRegex {
    alternatives: Vec<Alternative>,
}

// `\Z` is Python's end of text, which Rust spells `\z`.
fn to_rust_syntax(pattern: &str) -> String {
    let mut out = String::with_capacity(pattern.len());
    let mut chars = pattern.chars();
    while let Some(c) = chars.next() {
        out.push(c);
        if c == '\\' {
            match chars.next() {
                Some('Z') => out.push('z'),
                Some(escaped) => out.push(escaped),
                None => {}
            }
        }
    }
    out
}

impl Alternative {
    // Compiles `pattern` with `re.MULTILINE` semantics.
    fn new(pattern: &str) -> Result<Alternative, String> {
        let multiline = format!("(?m){}", to_rust_syntax(pattern));
        if let Ok(regex) = regex::Regex::new(&multiline) {
            return Ok(Alternative::Plain(regex));
        }
        // Python's `re` has no backtracking budget. fancy-regex counts steps
        // across the whole scan, so a large file would hit its default one.
        fancy_regex::RegexBuilder::new(&multiline)
            .backtrack_limit(usize::MAX)
            .build()
            .map(Alternative::Fancy)
            .map_err(|err| format!("invalid regex {pattern:?}: {err}"))
    }

    // The leftmost match starting at or after `pos`.
    fn find(&self, text: &str, pos: usize) -> Result<Option<(usize, usize)>, String> {
        if pos > text.len() {
            return Ok(None);
        }
        Ok(match self {
            Alternative::Plain(regex) => regex.find_at(text, pos).map(|m| (m.start(), m.end())),
            Alternative::Fancy(regex) => regex
                .find_from_pos(text, pos)
                .map_err(|err| format!("regex failed: {err}"))?
                .map(|m| (m.start(), m.end())),
        })
    }
}

enum Next {
    // Search again from this offset.
    From(usize),
    Match(usize, usize),
    Exhausted,
}

impl LineRegex {
    // The regex coverage.py's `join_regex(patterns)` would compile.
    pub fn new(patterns: &[String]) -> Result<LineRegex, String> {
        let alternatives = match patterns {
            // An empty join is the empty pattern, which matches everywhere.
            [] => vec![Alternative::new("")?],
            patterns => patterns
                .iter()
                .map(|p| Alternative::new(p))
                .collect::<Result<_, _>>()?,
        };
        Ok(LineRegex { alternatives })
    }

    // Every line touched by a match. A line can repeat.
    pub fn lines_matching(&self, source: &Source) -> Result<Vec<i32>, String> {
        let text = source.text.as_str();
        let mut lines = Vec::new();
        let mut next: Vec<Next> = self.alternatives.iter().map(|_| Next::From(0)).collect();
        let mut pos = 0;
        loop {
            let mut best: Option<(usize, usize, usize)> = None;
            for (index, alternative) in self.alternatives.iter().enumerate() {
                let from = match next[index] {
                    Next::Exhausted => continue,
                    Next::From(from) => Some(from.max(pos)),
                    Next::Match(start, _) if start < pos => Some(pos),
                    Next::Match(..) => None,
                };
                if let Some(from) = from {
                    next[index] = match alternative.find(text, from)? {
                        Some((start, end)) => Next::Match(start, end),
                        None => Next::Exhausted,
                    };
                }
                if let Next::Match(start, end) = next[index]
                    && best.is_none_or(|(_, best_start, _)| start < best_start)
                {
                    best = Some((index, start, end));
                }
            }
            let Some((index, start, end)) = best else {
                return Ok(lines);
            };
            lines.extend(source.line_of(start as u32)..=source.line_of(end as u32));
            pos = end;
            // After an empty match the same alternative must move on, or it
            // would match here forever.
            let resume = if end > start {
                end
            } else {
                end + text[end..].chars().next().map_or(1, char::len_utf8)
            };
            next[index] = Next::From(resume);
        }
    }
}

pub fn check(pattern: &str) -> Result<(), String> {
    Alternative::new(pattern).map(|_| ())
}

// `re.search(pattern, text)`, as SQLite's REGEXP runs it for `--contexts`.
#[derive(Clone)]
pub struct SearchRegex(Alternative);

impl SearchRegex {
    pub fn new(pattern: &str) -> Result<SearchRegex, String> {
        let pattern = to_rust_syntax(pattern);
        if let Ok(regex) = regex::Regex::new(&pattern) {
            return Ok(SearchRegex(Alternative::Plain(regex)));
        }
        fancy_regex::RegexBuilder::new(&pattern)
            .backtrack_limit(usize::MAX)
            .build()
            .map(|regex| SearchRegex(Alternative::Fancy(regex)))
            .map_err(|err| format!("{err}"))
    }

    pub fn is_match(&self, text: &str) -> bool {
        matches!(self.0.find(text, 0), Ok(Some(_)))
    }
}
