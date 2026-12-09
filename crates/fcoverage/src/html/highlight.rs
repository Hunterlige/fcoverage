// coverage.py's `phystokens.source_token_lines`, rendered straight to HTML.
//
// coverage.py reads Python's `tokenize` stream. ruff's tokens are mapped onto
// that stream: newlines outside tokens become NL tokens, and f-string middles
// split after each doubled brace the way CPython's tokenizer splits them.

use std::collections::HashSet;

use ruff_python_ast::token::{TokenKind, Tokens};
use ruff_python_ast::{ExceptHandler, Stmt};
use ruff_text_size::Ranged;

const KEYWORDS: &[&str] = &[
    "False", "None", "True", "and", "as", "assert", "async", "await", "break", "class", "continue",
    "def", "del", "elif", "else", "except", "finally", "for", "from", "global", "if", "import",
    "in", "is", "lambda", "nonlocal", "not", "or", "pass", "raise", "return", "try", "while",
    "with", "yield",
];
const SOFT_KEYWORDS: &[&str] = &["_", "case", "match", "type"];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    // INDENT, DEDENT, NEWLINE, NL.
    Ws,
    Name,
    String,
    FMiddle,
    TMiddle,
    Other,
}

struct Tok<'a> {
    kind: Kind,
    class: &'static str,
    text: std::borrow::Cow<'a, str>,
    start: (i32, usize),
    end: (i32, usize),
}

// `str.expandtabs(8)`.
pub fn expand_tabs(text: &str) -> Option<String> {
    if !text.contains('\t') {
        return None;
    }
    let mut out = String::with_capacity(text.len() + 64);
    let mut col = 0usize;
    for c in text.chars() {
        match c {
            '\t' => {
                let spaces = 8 - col % 8;
                out.extend(std::iter::repeat_n(' ', spaces));
                col += spaces;
            }
            '\n' | '\r' => {
                out.push(c);
                col = 0;
            }
            c => {
                out.push(c);
                col += 1;
            }
        }
    }
    Some(out)
}

struct Positions<'a> {
    text: &'a str,
    line_starts: Vec<usize>,
}

impl<'a> Positions<'a> {
    fn line_index(&self, offset: usize) -> usize {
        self.line_starts.partition_point(|&start| start <= offset) - 1
    }

    // `(line, column)`, the column counted in characters as tokenize does.
    fn at(&self, offset: usize) -> (i32, usize) {
        let index = self.line_index(offset);
        let start = self.line_starts[index];
        let prefix = &self.text[start..offset];
        let col = if prefix.is_ascii() {
            prefix.len()
        } else {
            prefix.chars().count()
        };
        (index as i32 + 1, col)
    }

    // tokenize's `line`: the physical lines a token spans.
    fn lines(&self, first: i32, last: i32) -> &'a str {
        let start = self.line_starts[first as usize - 1];
        let end = self
            .line_starts
            .get(last as usize)
            .copied()
            .unwrap_or(self.text.len());
        &self.text[start..end]
    }
}

fn class_of(kind: TokenKind) -> (Kind, &'static str) {
    match kind {
        TokenKind::Identifier => (Kind::Name, "nam"),
        k if k.is_keyword() => (Kind::Name, "nam"),
        TokenKind::Int | TokenKind::Float | TokenKind::Complex => (Kind::Other, "num"),
        TokenKind::String => (Kind::String, "str"),
        TokenKind::FStringStart | TokenKind::FStringEnd => (Kind::Other, "fst"),
        TokenKind::FStringMiddle => (Kind::FMiddle, "fst"),
        TokenKind::TStringStart | TokenKind::TStringEnd => (Kind::Other, "tst"),
        TokenKind::TStringMiddle => (Kind::TMiddle, "tst"),
        TokenKind::Comment => (Kind::Other, "com"),
        TokenKind::Unknown | TokenKind::IpyEscapeCommand => (Kind::Other, "err"),
        _ => (Kind::Other, "op"),
    }
}

// The token stream `tokenize.generate_tokens` would produce, less the INDENT,
// DEDENT and ENDMARKER tokens, which never change the output. Before 3.12 it
// makes each f-string, replacement fields and all, one string token.
fn python_tokens<'a>(
    text: &'a str,
    tokens: &Tokens,
    pos: &Positions<'a>,
    fstrings_are_strings: bool,
) -> Vec<Tok<'a>> {
    let mut out: Vec<Tok> = Vec::with_capacity(tokens.len() + 16);
    let newlines = |from: usize, to: usize, out: &mut Vec<Tok<'a>>| {
        let gap = &text.as_bytes()[from..to];
        for (i, byte) in gap.iter().enumerate() {
            // A backslash before the newline continues the line: no token.
            if *byte == b'\n' && !(i > 0 && gap[i - 1] == b'\\') {
                let (line, col) = pos.at(from + i);
                out.push(Tok {
                    kind: Kind::Ws,
                    class: "",
                    text: "\n".into(),
                    start: (line, col),
                    end: (line, col + 1),
                });
            }
        }
    };
    let mut prev = 0usize;
    // Whether each enclosing f- or t-string is raw.
    let mut raw: Vec<bool> = Vec::new();
    // Where the outermost f-string started, while one is being joined.
    let mut joined: Option<usize> = None;
    for token in tokens {
        let kind = token.kind();
        if fstrings_are_strings {
            match kind {
                TokenKind::FStringStart => {
                    raw.push(false);
                    joined.get_or_insert(token.start().to_usize());
                    continue;
                }
                TokenKind::FStringEnd => {
                    raw.pop();
                    if raw.is_empty()
                        && let Some(start) = joined.take()
                    {
                        let end = token.end().to_usize();
                        newlines(prev, start, &mut out);
                        prev = end;
                        out.push(Tok {
                            kind: Kind::String,
                            class: "str",
                            text: text[start..end].into(),
                            start: pos.at(start),
                            end: pos.at(end),
                        });
                    }
                    continue;
                }
                _ if joined.is_some() => continue,
                _ => {}
            }
        }
        if matches!(
            kind,
            TokenKind::Newline
                | TokenKind::NonLogicalNewline
                | TokenKind::Indent
                | TokenKind::Dedent
                | TokenKind::EndOfFile
        ) {
            continue;
        }
        let start = token.start().to_usize();
        let end = token.end().to_usize();
        if start == end {
            continue;
        }
        newlines(prev, start, &mut out);
        prev = end;
        let token_kind = token.kind();
        let (kind, class) = class_of(token_kind);
        if matches!(
            token_kind,
            TokenKind::FStringStart | TokenKind::TStringStart
        ) {
            raw.push(text[start..end].contains(['r', 'R']));
        } else if matches!(token_kind, TokenKind::FStringEnd | TokenKind::TStringEnd) {
            raw.pop();
        }
        if matches!(kind, Kind::FMiddle | Kind::TMiddle) {
            // CPython ends a middle after the first brace of a doubled pair,
            // dropping the second, and after each `\N{...}` escape.
            let is_raw = raw.last().copied().unwrap_or(false);
            let bytes = text.as_bytes();
            let mut piece = start;
            let mut i = start;
            let push = |from: usize, to: usize, out: &mut Vec<Tok<'a>>| {
                out.push(Tok {
                    kind,
                    class,
                    text: text[from..to].into(),
                    start: pos.at(from),
                    end: pos.at(to),
                });
            };
            while i < end {
                if bytes[i] == b'\\' && !is_raw {
                    if bytes.get(i + 1) == Some(&b'N')
                        && bytes.get(i + 2) == Some(&b'{')
                        && let Some(close) = text[i + 3..end].find('}')
                    {
                        let after = i + 3 + close + 1;
                        push(piece, after, &mut out);
                        piece = after;
                        i = after;
                    } else {
                        i += 2;
                    }
                } else if i + 1 < end && matches!(bytes[i], b'{' | b'}') && bytes[i + 1] == bytes[i]
                {
                    push(piece, i + 1, &mut out);
                    i += 2;
                    piece = i;
                } else {
                    i += 1;
                }
            }
            if piece < end {
                push(piece, end, &mut out);
            }
            continue;
        }
        out.push(Tok {
            kind,
            class,
            text: text[start..end].into(),
            start: pos.at(start),
            end: pos.at(end),
        });
    }
    newlines(prev, text.len(), &mut out);
    out
}

// `_phys_tokens`: adds the backslash tokens tokenize leaves out.
fn phys_tokens<'a>(toks: Vec<Tok<'a>>, pos: &Positions<'a>) -> Vec<Tok<'a>> {
    let mut out = Vec::with_capacity(toks.len());
    let mut last_line: Option<&str> = None;
    let mut last_lineno = -1;
    let mut last_ttext = String::new();
    for tok in toks {
        let (sline, _) = tok.start;
        let (eline, _) = tok.end;
        if last_lineno != eline {
            if let Some(line) = last_line
                && line.ends_with("\\\n")
            {
                let inject = if last_ttext.ends_with('\\') {
                    false
                } else if tok.kind == Kind::String {
                    line.trim_end_matches([' ', '\\', '\n'])
                        .ends_with(last_ttext.as_str())
                } else {
                    tok.kind != Kind::FMiddle
                };
                if inject {
                    let physical: Vec<&str> = line.split('\n').collect();
                    let ccol = physical[physical.len() - 2].chars().count() - 1;
                    out.push(Tok {
                        kind: Kind::Other,
                        class: "xx",
                        text: "\\\n".into(),
                        start: (sline, ccol),
                        end: (sline, ccol + 2),
                    });
                }
            }
            last_line = Some(pos.lines(sline, eline));
        }
        if tok.kind != Kind::Ws {
            last_ttext.clear();
            last_ttext.push_str(&tok.text);
        }
        last_lineno = eline;
        out.push(tok);
    }
    out
}

pub fn escape_into(text: &str, out: &mut String) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#x27;"),
            c => out.push(c),
        }
    }
}

// Each source line as HTML: the token spans `HtmlReporter.write_html_page`
// builds from `source_token_lines`.
pub fn html_lines(
    text: &str,
    tokens: &Tokens,
    soft_key_lines: &HashSet<i32>,
    fstrings_are_strings: bool,
) -> Vec<String> {
    let mut line_starts = vec![0];
    line_starts.extend(
        text.bytes()
            .enumerate()
            .filter(|(_, b)| *b == b'\n')
            .map(|(i, _)| i + 1),
    );
    let pos = Positions { text, line_starts };
    let toks = phys_tokens(
        python_tokens(text, tokens, &pos, fstrings_are_strings),
        &pos,
    );

    let mut lines = Vec::with_capacity(pos.line_starts.len());
    let mut line = String::new();
    // How many tokens `line` holds, and whether the only one is white space.
    let mut count = 0usize;
    let mut only_ws = false;
    let mut col = 0usize;
    for tok in &toks {
        let mut mark_start = true;
        let mut mark_end = false;
        let (sline, mut scol) = tok.start;
        let mut ecol = tok.end.1;
        let mut parts = tok.text.split('\n').peekable();
        while let Some(part) = parts.next() {
            if !part.is_empty() {
                if tok.kind == Kind::Ws {
                    mark_end = false;
                } else {
                    let doubled;
                    let part = if tok.kind == Kind::FMiddle {
                        doubled = part.replace('{', "{{").replace('}', "}}");
                        ecol = scol + doubled.chars().count();
                        doubled.as_str()
                    } else {
                        part
                    };
                    if mark_start && scol > col {
                        line.extend(std::iter::repeat_n(' ', scol - col));
                        count += 1;
                        only_ws = count == 1;
                        mark_start = false;
                    }
                    let mut class = tok.class;
                    if tok.kind == Kind::Name
                        && (KEYWORDS.contains(&part)
                            || (SOFT_KEYWORDS.contains(&part)
                                && (count == 0 || (count == 1 && only_ws))
                                && soft_key_lines.contains(&sline)))
                    {
                        class = "key";
                    }
                    line.push_str("<span class=\"");
                    line.push_str(class);
                    line.push_str("\">");
                    escape_into(part, &mut line);
                    line.push_str("</span>");
                    count += 1;
                    only_ws = false;
                    mark_end = true;
                }
            } else {
                mark_end = false;
            }
            scol = 0;
            if parts.peek().is_some() {
                lines.push(std::mem::take(&mut line));
                count = 0;
                only_ws = false;
                col = 0;
                mark_end = false;
            }
        }
        if mark_end {
            col = ecol;
        }
    }
    if count > 0 {
        lines.push(line);
    }
    lines
}

// `find_soft_key_lines`.
pub fn soft_key_lines(body: &[Stmt], source: &crate::source::Source) -> HashSet<i32> {
    let mut lines = HashSet::new();
    let text = &source.text;
    if (text.contains("match") && text.contains("case")) || text.contains("type") {
        walk(body, source, &mut lines);
    }
    lines
}

fn walk(body: &[Stmt], source: &crate::source::Source, lines: &mut HashSet<i32>) {
    for stmt in body {
        let line = |offset: ruff_text_size::TextSize| source.line_of(offset.to_u32());
        match stmt {
            Stmt::FunctionDef(node) => walk(&node.body, source, lines),
            Stmt::ClassDef(node) => walk(&node.body, source, lines),
            Stmt::If(node) => {
                walk(&node.body, source, lines);
                for clause in &node.elif_else_clauses {
                    walk(&clause.body, source, lines);
                }
            }
            Stmt::For(node) => {
                walk(&node.body, source, lines);
                walk(&node.orelse, source, lines);
            }
            Stmt::While(node) => {
                walk(&node.body, source, lines);
                walk(&node.orelse, source, lines);
            }
            Stmt::With(node) => walk(&node.body, source, lines),
            Stmt::Try(node) => {
                walk(&node.body, source, lines);
                for ExceptHandler::ExceptHandler(handler) in &node.handlers {
                    walk(&handler.body, source, lines);
                }
                walk(&node.orelse, source, lines);
                walk(&node.finalbody, source, lines);
            }
            Stmt::Match(node) => {
                lines.insert(line(stmt.start()));
                for case in &node.cases {
                    lines.insert(line(case.pattern.start()));
                    walk(&case.body, source, lines);
                }
            }
            Stmt::TypeAlias(_) => {
                lines.insert(line(stmt.start()));
            }
            _ => {}
        }
    }
}
