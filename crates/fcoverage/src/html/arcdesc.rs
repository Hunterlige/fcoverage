// The sentences coverage.py's `PythonParser.missing_arc_description` writes
// for a partial branch. They come from `AstArcAnalyzer.missing_arc_fragments`,
// which records why each arc might not run while it walks the code. This walk
// mirrors `arcs.rs`, carrying those reasons along.

use std::collections::HashMap;

use ruff_python_ast::{ElifElseClause, ExceptHandler, Expr, Stmt};
use ruff_text_size::{Ranged, TextSize};

use crate::arcs::Arc;
use crate::config::py_repr;
use crate::source::Source;
use crate::statements::{case_is_irrefutable, constant_truthiness, definition_line};
use crate::tokens::Multiline;

// `ArcStart`: a line an arc leaves from, and why it might not.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Start {
    line: i32,
    cause: &'static str,
}

type Exits = Vec<Start>;

const NEVER_TRUE: &str = "the condition on line {lineno} was never true";
const ALWAYS_TRUE: &str = "the condition on line {lineno} was always true";

fn start(line: i32, cause: &'static str) -> Start {
    Start { line, cause }
}

fn union(exits: &mut Exits, more: Exits) {
    for exit in more {
        if !exits.contains(&exit) {
            exits.push(exit);
        }
    }
}

enum Block {
    Loop { start: i32, break_exits: Exits },
    Function { start: i32, name: String },
    Try { handler_start: Option<i32> },
}

type Fragment = (Option<&'static str>, Option<String>);

pub struct Descriptions {
    fragments: HashMap<Arc, Vec<Fragment>>,
}

impl Descriptions {
    pub fn missing(&self, from: i32, to: i32) -> String {
        let none = [(None, None)];
        let fragments = self
            .fragments
            .get(&(from, to))
            .map_or(&none[..], Vec::as_slice);
        let mut messages = Vec::with_capacity(fragments.len());
        for (cause, action) in fragments {
            let action = match action {
                Some(action) => action.replace("{lineno}", &to.to_string()),
                None if to < 0 => "jump to the function exit".to_string(),
                None => format!("jump to line {to}"),
            };
            let mut message = format!("line {from} didn't {action}");
            if let Some(cause) = cause {
                message.push_str(" because ");
                message.push_str(&cause.replace("{lineno}", &from.to_string()));
            }
            messages.push(message);
        }
        messages.join(" or ")
    }
}

struct Analyzer<'a> {
    source: &'a Source,
    multiline: &'a Multiline,
    statements: &'a [bool],
    fragments: HashMap<Arc, Vec<Fragment>>,
    blocks: Vec<Block>,
}

pub fn describe(
    body: &[Stmt],
    source: &Source,
    multiline: &Multiline,
    statements: &[bool],
) -> Descriptions {
    let mut analyzer = Analyzer {
        source,
        multiline,
        statements,
        fragments: HashMap::new(),
        blocks: Vec::new(),
    };
    analyzer.module(body);
    analyzer.nested_code_objects(body);
    Descriptions {
        fragments: analyzer.fragments,
    }
}

fn is_constant_test_expr(expr: &Expr) -> (bool, bool) {
    if let Some(value) = constant_truthiness(expr) {
        return (true, value);
    }
    match expr {
        Expr::Name(name) if name.id.as_str() == "__debug__" => (true, true),
        Expr::UnaryOp(unary) if unary.op == ruff_python_ast::UnaryOp::Not => {
            let (is_constant, value) = is_constant_test_expr(&unary.operand);
            (is_constant, !value)
        }
        Expr::BoolOp(bool_op) => {
            let results: Vec<_> = bool_op.values.iter().map(is_constant_test_expr).collect();
            if results.iter().all(|(is_constant, _)| *is_constant) {
                let mut values = results.iter().map(|(_, value)| *value);
                let value = match bool_op.op {
                    ruff_python_ast::BoolOp::Or => values.any(|v| v),
                    ruff_python_ast::BoolOp::And => values.all(|v| v),
                };
                (true, value)
            } else {
                (false, false)
            }
        }
        _ => (false, false),
    }
}

impl Analyzer<'_> {
    fn line(&self, offset: TextSize) -> i32 {
        self.multiline.first(self.source.line_of(offset.to_u32()))
    }

    fn is_statement(&self, line: i32) -> bool {
        self.statements.get(line as usize).copied().unwrap_or(false)
    }

    fn add_arc(&mut self, from: i32, to: i32, cause: Option<&'static str>, action: Option<String>) {
        if cause.is_some() || action.is_some() {
            self.fragments
                .entry((from, to))
                .or_default()
                .push((cause, action));
        }
    }

    fn module(&mut self, body: &[Stmt]) {
        let start = self.multiline.first(1);
        if body.is_empty() {
            self.add_arc(start, -start, None, None);
        } else {
            for exit in self.process_body(body, Vec::new()) {
                self.add_arc(
                    exit.line,
                    -start,
                    Some(exit.cause),
                    Some("exit the module".to_string()),
                );
            }
        }
    }

    fn nested_code_objects(&mut self, body: &[Stmt]) {
        for stmt in body {
            match stmt {
                Stmt::FunctionDef(def) => {
                    let start = self.line(stmt.start());
                    self.blocks.push(Block::Function {
                        start,
                        name: def.name.to_string(),
                    });
                    let exits = self.process_body(&def.body, Vec::new());
                    self.process_return_exits(&exits);
                    self.blocks.pop();
                    self.nested_code_objects(&def.body);
                }
                Stmt::ClassDef(def) => {
                    let start = self.line(stmt.start());
                    let action = format!("exit class {}", py_repr(def.name.as_str()));
                    for exit in self.process_body(&def.body, Vec::new()) {
                        self.add_arc(exit.line, -start, Some(exit.cause), Some(action.clone()));
                    }
                    self.nested_code_objects(&def.body);
                }
                Stmt::If(node) => {
                    self.nested_code_objects(&node.body);
                    for clause in &node.elif_else_clauses {
                        self.nested_code_objects(&clause.body);
                    }
                }
                Stmt::For(node) => {
                    self.nested_code_objects(&node.body);
                    self.nested_code_objects(&node.orelse);
                }
                Stmt::While(node) => {
                    self.nested_code_objects(&node.body);
                    self.nested_code_objects(&node.orelse);
                }
                Stmt::With(node) => self.nested_code_objects(&node.body),
                Stmt::Try(node) => {
                    self.nested_code_objects(&node.body);
                    for ExceptHandler::ExceptHandler(handler) in &node.handlers {
                        self.nested_code_objects(&handler.body);
                    }
                    self.nested_code_objects(&node.orelse);
                    self.nested_code_objects(&node.finalbody);
                }
                Stmt::Match(node) => {
                    for case in &node.cases {
                        self.nested_code_objects(&case.body);
                    }
                }
                _ => {}
            }
        }
    }

    fn process_body(&mut self, body: &[Stmt], mut prev_starts: Exits) -> Exits {
        for stmt in body {
            let line = self.line(stmt.start());
            if !self.is_statement(line) {
                continue;
            }
            for prev in &prev_starts {
                self.add_arc(prev.line, line, Some(prev.cause), None);
            }
            prev_starts = self.node_exits(stmt, line);
        }
        prev_starts
    }

    fn process_break_exits(&mut self, exits: Exits) {
        for block in self.blocks.iter_mut().rev() {
            if let Block::Loop { break_exits, .. } = block {
                union(break_exits, exits);
                return;
            }
        }
    }

    fn process_continue_exits(&mut self, exits: &[Start]) {
        let loop_start = self.blocks.iter().rev().find_map(|block| match block {
            Block::Loop { start, .. } => Some(*start),
            _ => None,
        });
        if let Some(start) = loop_start {
            for exit in exits {
                self.add_arc(exit.line, start, Some(exit.cause), None);
            }
        }
    }

    fn process_raise_exits(&mut self, exits: &[Start]) {
        let target = self.blocks.iter().rev().find_map(|block| match block {
            Block::Function { start, name } => Some(Some((
                -*start,
                Some(format!("except from function {}", py_repr(name))),
            ))),
            Block::Try { handler_start } => Some(handler_start.map(|line| (line, None))),
            Block::Loop { .. } => None,
        });
        if let Some(Some((to, action))) = target {
            for exit in exits {
                self.add_arc(exit.line, to, Some(exit.cause), action.clone());
            }
        }
    }

    fn process_return_exits(&mut self, exits: &[Start]) {
        let function = self.blocks.iter().rev().find_map(|block| match block {
            Block::Function { start, name } => Some((*start, name.clone())),
            _ => None,
        });
        if let Some((start, name)) = function {
            let action = format!("return from function {}", py_repr(&name));
            for exit in exits {
                self.add_arc(exit.line, -start, Some(exit.cause), Some(action.clone()));
            }
        }
    }

    fn pop_loop(&mut self) -> Exits {
        match self.blocks.pop() {
            Some(Block::Loop { break_exits, .. }) => break_exits,
            _ => unreachable!("loop blocks are pushed and popped in pairs"),
        }
    }

    fn node_exits(&mut self, stmt: &Stmt, here: i32) -> Exits {
        match stmt {
            Stmt::Break(_) => {
                self.process_break_exits(vec![start(
                    here,
                    "the break on line {lineno} wasn't executed",
                )]);
                Vec::new()
            }
            Stmt::Continue(_) => {
                self.process_continue_exits(&[start(
                    here,
                    "the continue on line {lineno} wasn't executed",
                )]);
                Vec::new()
            }
            Stmt::Raise(_) => {
                self.process_raise_exits(&[start(
                    here,
                    "the raise on line {lineno} wasn't executed",
                )]);
                Vec::new()
            }
            Stmt::Return(_) => {
                self.process_return_exits(&[start(
                    here,
                    "the return on line {lineno} wasn't executed",
                )]);
                Vec::new()
            }
            Stmt::FunctionDef(def) => {
                self.decorated(stmt, def.decorator_list.iter().map(Ranged::start))
            }
            Stmt::ClassDef(def) => {
                self.decorated(stmt, def.decorator_list.iter().map(Ranged::start))
            }
            Stmt::For(node) => {
                self.blocks.push(Block::Loop {
                    start: here,
                    break_exits: Vec::new(),
                });
                let body_exits = self.process_body(
                    &node.body,
                    vec![start(here, "the loop on line {lineno} never started")],
                );
                for exit in body_exits {
                    self.add_arc(exit.line, here, Some(exit.cause), None);
                }
                let mut exits = self.pop_loop();
                let from_start = start(here, "the loop on line {lineno} didn't complete");
                if node.orelse.is_empty() {
                    union(&mut exits, vec![from_start]);
                } else {
                    let else_exits = self.process_body(&node.orelse, vec![from_start]);
                    union(&mut exits, else_exits);
                }
                exits
            }
            Stmt::While(node) => {
                let (constant_test, _) = is_constant_test_expr(&node.test);
                self.blocks.push(Block::Loop {
                    start: here,
                    break_exits: Vec::new(),
                });
                for exit in self.process_body(&node.body, vec![start(here, NEVER_TRUE)]) {
                    self.add_arc(exit.line, here, Some(exit.cause), None);
                }
                let mut exits = self.pop_loop();
                let from_start = start(here, ALWAYS_TRUE);
                if !node.orelse.is_empty() {
                    let else_exits = self.process_body(&node.orelse, vec![from_start]);
                    union(&mut exits, else_exits);
                } else if !constant_test {
                    union(&mut exits, vec![from_start]);
                }
                exits
            }
            Stmt::If(node) => self.if_chain(here, &node.test, &node.body, &node.elif_else_clauses),
            Stmt::Match(node) => {
                let mut last_start = here;
                let mut exits = Vec::new();
                for case in &node.cases {
                    let case_start = self.line(case.pattern.start());
                    self.add_arc(
                        last_start,
                        case_start,
                        Some("the pattern on line {lineno} always matched"),
                        None,
                    );
                    let body_exits = self.process_body(
                        &case.body,
                        vec![start(
                            case_start,
                            "the pattern on line {lineno} never matched",
                        )],
                    );
                    union(&mut exits, body_exits);
                    last_start = case_start;
                }
                if !node.cases.last().is_some_and(case_is_irrefutable) {
                    union(
                        &mut exits,
                        vec![start(
                            last_start,
                            "the pattern on line {lineno} always matched",
                        )],
                    );
                }
                exits
            }
            Stmt::Try(node) => {
                let handler_start = node
                    .handlers
                    .first()
                    .map(|handler| self.line(handler.start()));
                let has_finally = !node.finalbody.is_empty();
                self.blocks.push(Block::Try { handler_start });
                let mut exits = self.process_body(&node.body, vec![start(here, "")]);
                if has_finally {
                    if let Some(Block::Try { handler_start }) = self.blocks.last_mut() {
                        *handler_start = None;
                    }
                } else {
                    self.blocks.pop();
                }
                let mut handler_exits = Vec::new();
                for ExceptHandler::ExceptHandler(handler) in &node.handlers {
                    let handler_line = self.line(handler.start());
                    let body_exits = self.process_body(
                        &handler.body,
                        vec![start(
                            handler_line,
                            "the exception caught by line {lineno} didn't happen",
                        )],
                    );
                    union(&mut handler_exits, body_exits);
                }
                if !node.orelse.is_empty() {
                    exits = self.process_body(&node.orelse, exits);
                }
                union(&mut exits, handler_exits);
                if has_finally {
                    self.blocks.pop();
                    let final_exits = self.process_body(&node.finalbody, exits.clone());
                    if !exits.is_empty() {
                        exits = final_exits;
                    }
                }
                exits
            }
            Stmt::With(node) => {
                let exits = self.process_body(&node.body, vec![start(here, "")]);
                if exits.is_empty() {
                    return exits;
                }
                for exit in exits {
                    self.add_arc(exit.line, here, None, None);
                }
                vec![start(here, "")]
            }
            _ => vec![start(here, "")],
        }
    }

    fn decorated(&mut self, stmt: &Stmt, decorators: impl Iterator<Item = TextSize>) -> Exits {
        let main_line = definition_line(self.source, stmt);
        let mut last = None;
        for decorator in decorators {
            let line = self.line(decorator);
            if let Some(last) = last
                && last != line
            {
                self.add_arc(last, line, None, None);
            }
            last = Some(line);
        }
        if let Some(last) = last {
            self.add_arc(last, main_line, None, None);
        }
        vec![start(main_line, "")]
    }

    fn if_chain(
        &mut self,
        here: i32,
        test: &Expr,
        body: &[Stmt],
        clauses: &[ElifElseClause],
    ) -> Exits {
        let (constant_test, value) = is_constant_test_expr(test);
        let mut exits = Vec::new();
        if !constant_test || value {
            exits = self.process_body(body, vec![start(here, NEVER_TRUE)]);
        }
        if !constant_test || !value {
            let from_start = start(here, ALWAYS_TRUE);
            let orelse_exits = match clauses.split_first() {
                None => vec![from_start],
                Some((clause, rest)) => match &clause.test {
                    Some(test) => {
                        let line = self.line(clause.start());
                        if self.is_statement(line) {
                            self.add_arc(here, line, Some(ALWAYS_TRUE), None);
                            self.if_chain(line, test, &clause.body, rest)
                        } else {
                            vec![from_start]
                        }
                    }
                    None => self.process_body(&clause.body, vec![from_start]),
                },
            };
            union(&mut exits, orelse_exits);
        }
        exits
    }
}
