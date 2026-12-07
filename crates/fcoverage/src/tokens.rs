//! The token pass of `PythonParser._raw_parse`: the multiline map and the
//! suites excluded by a pragma on their opening line.

use std::collections::BTreeSet;

use ruff_python_ast::token::{TokenKind, Tokens};
use ruff_text_size::Ranged;

use crate::source::Source;

/// Maps each line of a multi-line statement to the statement's first line.
pub struct Multiline(Vec<u32>);

impl Multiline {
    /// coverage.py's `first_line`: negative lines map through their absolute value.
    pub fn first(&self, line: i32) -> i32 {
        let mapped = |line: i32| match self.0.get(line as usize) {
            Some(&first) if first != 0 => first as i32,
            _ => line,
        };
        if line < 0 {
            -mapped(-line)
        } else {
            mapped(line)
        }
    }

    pub fn entries(&self) -> impl Iterator<Item = (usize, u32)> + '_ {
        self.0
            .iter()
            .copied()
            .enumerate()
            .filter(|(_, first)| *first != 0)
    }
}

pub struct TokenFacts {
    pub multiline: Multiline,
    /// The regex-excluded lines plus every statement of an excluded suite, not
    /// yet mapped to first lines.
    pub excluded: BTreeSet<i32>,
}

pub fn scan(tokens: &Tokens, source: &Source, mut excluded: BTreeSet<i32>) -> TokenFacts {
    let mut multiline = vec![0u32; source.line_count() + 1];
    let mut indent = 0i32;
    let mut exclude_indent = 0i32;
    let mut excluding = false;
    let mut first_line = 0i32;
    let mut nesting = 0i32;

    for token in tokens {
        let kind = token.kind();
        match kind {
            TokenKind::Indent => indent += 1,
            TokenKind::Dedent => indent -= 1,
            TokenKind::Colon if nesting == 0 => {
                let line = source.line_of(token.start().to_u32());
                if !excluding && excluded.range(first_line..=line).next().is_some() {
                    // The colon triggers the suite so that a pragma on the
                    // colon's own line counts.
                    excluded.insert(line);
                    exclude_indent = indent;
                    excluding = true;
                }
            }
            TokenKind::Lpar | TokenKind::Lsqb | TokenKind::Lbrace => nesting += 1,
            TokenKind::Rpar | TokenKind::Rsqb | TokenKind::Rbrace => nesting -= 1,
            TokenKind::Newline => {
                let line = source.line_of(token.start().to_u32());
                if first_line != 0 && line != first_line {
                    for entry in &mut multiline[first_line as usize..=line as usize] {
                        *entry = first_line as u32;
                    }
                }
                first_line = 0;
            }
            _ => {}
        }
        let blank = matches!(
            kind,
            TokenKind::Newline
                | TokenKind::NonLogicalNewline
                | TokenKind::Indent
                | TokenKind::Dedent
                | TokenKind::EndOfFile
                | TokenKind::Comment
        );
        if !blank && first_line == 0 {
            first_line = source.line_of(token.start().to_u32());
            if excluding && indent <= exclude_indent {
                excluding = false;
            }
            if excluding {
                excluded.insert(source.line_of(token.end().to_u32()));
            }
        }
    }
    TokenFacts {
        multiline: Multiline(multiline),
        excluded,
    }
}
