// coverage.py's `templite.Templite`, compiled once into a tree whose
// expressions are already resolved to the caller's variables, so rendering
// never looks a name up.

use std::io::Write as _;

pub enum Node<V> {
    Text(String),
    Value(V),
    If(V, Vec<Node<V>>, Vec<Node<V>>),
    For(V, Vec<Node<V>>),
}

pub trait Context {
    type Var: Copy;
    fn write(&self, var: Self::Var, out: &mut String);
    fn truthy(&self, var: Self::Var) -> bool;
    fn count(&self, list: Self::Var) -> usize;
    fn enter(&mut self, list: Self::Var, index: usize);
}

enum Open<V> {
    If(V),
    Else(V, Vec<Node<V>>),
    For(V),
    Joined,
}

// `resolve` maps an expression such as `region.file|escape|pretty_file` (or
// a loop's `line in lines`) to a variable, or None if the template is wrong.
pub fn compile<V: Copy>(text: &str, resolve: impl Fn(&str) -> Option<V>) -> Vec<Node<V>> {
    type Frame<V> = (Option<Open<V>>, Vec<Node<V>>);
    let mut stack: Vec<Frame<V>> = vec![(None, Vec::new())];
    let mut squash = false;
    let mut in_joined = false;
    let resolved = |expr: &str| {
        resolve(expr).unwrap_or_else(|| panic!("unknown template expression {expr:?}"))
    };
    for token in split(text) {
        if token.starts_with('{') {
            let inner_end = if token.as_bytes()[token.len() - 3] == b'-' {
                squash = true;
                token.len() - 3
            } else {
                squash = false;
                token.len() - 2
            };
            let inner = token[2..inner_end].trim();
            if token.starts_with("{#") {
                continue;
            }
            if token.starts_with("{{") {
                stack
                    .last_mut()
                    .unwrap()
                    .1
                    .push(Node::Value(resolved(inner)));
                continue;
            }
            let words: Vec<&str> = inner.split_whitespace().collect();
            match words[0] {
                "if" => stack.push((Some(Open::If(resolved(words[1]))), Vec::new())),
                "for" => {
                    let what = format!("{} in {}", words[1], words[3]);
                    stack.push((Some(Open::For(resolved(&what))), Vec::new()));
                }
                "else" => {
                    let (open, body) = stack.pop().unwrap();
                    let Some(Open::If(var)) = open else {
                        panic!("else without if");
                    };
                    stack.push((Some(Open::Else(var, body)), Vec::new()));
                }
                "joined" => {
                    in_joined = true;
                    stack.push((Some(Open::Joined), Vec::new()));
                }
                end => {
                    assert!(end.starts_with("end"), "unknown template tag {end:?}");
                    let (open, body) = stack.pop().unwrap();
                    let parent = &mut stack.last_mut().unwrap().1;
                    match open {
                        Some(Open::If(var)) => parent.push(Node::If(var, body, Vec::new())),
                        Some(Open::Else(var, then)) => parent.push(Node::If(var, then, body)),
                        Some(Open::For(var)) => parent.push(Node::For(var, body)),
                        Some(Open::Joined) => {
                            in_joined = false;
                            parent.extend(body);
                        }
                        None => panic!("unbalanced template"),
                    }
                }
            }
        } else {
            let literal = if in_joined {
                join_lines(token.trim_matches(is_space))
            } else if squash {
                token.trim_start_matches(is_space).to_string()
            } else {
                token.to_string()
            };
            if !literal.is_empty() {
                let nodes = &mut stack.last_mut().unwrap().1;
                match nodes.last_mut() {
                    Some(Node::Text(text)) => text.push_str(&literal),
                    _ => nodes.push(Node::Text(literal)),
                }
            }
        }
    }
    assert_eq!(stack.len(), 1, "unbalanced template");
    stack.pop().unwrap().1
}

// `re.split(r"(?s)({{.*?}}|{%.*?%}|{#.*?#})", text)`.
fn split(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = text;
    loop {
        let found = (0..rest.len()).find_map(|i| {
            let close = match rest.get(i..i + 2)? {
                "{{" => "}}",
                "{%" => "%}",
                "{#" => "#}",
                _ => return None,
            };
            let end = rest[i + 2..].find(close)?;
            Some((i, i + 2 + end + 2))
        });
        match found {
            Some((start, end)) => {
                out.push(&rest[..start]);
                out.push(&rest[start..end]);
                rest = &rest[end..];
            }
            None => {
                out.push(rest);
                return out;
            }
        }
    }
}

// `re.sub(r"\s*\n\s*", "", text)`.
fn join_lines(text: &str) -> String {
    let lines: Vec<&str> = text.split('\n').collect();
    let mut out = String::with_capacity(text.len());
    for (i, line) in lines.iter().enumerate() {
        let mut line = *line;
        if i > 0 {
            line = line.trim_start_matches(is_space);
        }
        if i + 1 < lines.len() {
            line = line.trim_end_matches(is_space);
        }
        out.push_str(line);
    }
    out
}

// Python's `str.isspace`, which `\s` follows.
fn is_space(c: char) -> bool {
    c.is_whitespace() || ('\x1c'..='\x1f').contains(&c)
}

pub fn render<C: Context>(nodes: &[Node<C::Var>], ctx: &mut C, out: &mut String) {
    for node in nodes {
        match node {
            Node::Text(text) => out.push_str(text),
            Node::Value(var) => ctx.write(*var, out),
            Node::If(var, then, otherwise) => {
                if ctx.truthy(*var) {
                    render(then, ctx, out);
                } else {
                    render(otherwise, ctx, out);
                }
            }
            Node::For(var, body) => {
                for index in 0..ctx.count(*var) {
                    ctx.enter(*var, index);
                    render(body, ctx, out);
                }
            }
        }
    }
}

// `write_html`'s clean-up: `re.sub(r"(\A\s+)|(\s+$)", "", html, flags=re.M)`
// plus a final newline, then `.encode("ascii", "xmlcharrefreplace")`.
pub fn finish(html: &str) -> Vec<u8> {
    let bytes = html.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() + 64);
    let space_at = |i: usize| -> Option<usize> {
        let b = bytes[i];
        if b < 0x80 {
            return matches!(b, b' ' | b'\t'..=b'\r' | 0x1c..=0x1f).then_some(1);
        }
        let c = html[i..].chars().next()?;
        is_space(c).then(|| c.len_utf8())
    };
    let mut i = 0;
    while i < bytes.len() {
        if let Some(width) = space_at(i) {
            let start = i;
            i += width;
            while i < bytes.len()
                && let Some(width) = space_at(i)
            {
                i += width;
            }
            if start == 0 || i == bytes.len() {
                continue;
            }
            let run = &html[start..i];
            let kept = run.rfind('\n').map_or(run, |newline| &run[newline..]);
            push_ascii(kept, &mut out);
        } else if bytes[i] < 0x80 {
            let start = i;
            while i < bytes.len() && bytes[i] < 0x80 && space_at(i).is_none() {
                i += 1;
            }
            out.extend_from_slice(&bytes[start..i]);
        } else {
            let c = html[i..].chars().next().expect("a char starts here");
            let _ = write!(out, "&#{};", c as u32);
            i += c.len_utf8();
        }
    }
    out.push(b'\n');
    out
}

fn push_ascii(text: &str, out: &mut Vec<u8>) {
    if text.is_ascii() {
        out.extend_from_slice(text.as_bytes());
        return;
    }
    for c in text.chars() {
        if c.is_ascii() {
            out.push(c as u8);
        } else {
            let _ = write!(out, "&#{};", c as u32);
        }
    }
}
