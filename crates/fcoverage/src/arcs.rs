// A port of coverage.py's `AstArcAnalyzer`: the arcs a file's code can take.
//
// Every line here is already the first line of its statement. An expression
// always sits on its statement's logical line, so coverage.py's per-node line
// lookups (`_line__Assign`, `_line__Dict`, ...) all reduce to the statement's
// own first line.

use std::collections::{HashMap, HashSet};

use ruff_python_ast::{BoolOp, ElifElseClause, ExceptHandler, Expr, Stmt, UnaryOp};
use ruff_text_size::{Ranged, TextSize};

use crate::source::Source;
use crate::statements::{case_is_irrefutable, constant_truthiness, definition_line};
use crate::tokens::Multiline;

pub type Arc = (i32, i32);

// The lines arcs can start from to leave a statement.
type Exits = Vec<i32>;

pub struct ArcFacts {
    pub arcs: HashSet<Arc>,
    // Arcs to rewrite (or, for `None`, to drop) so that leaving a `with`
    // doesn't show as a jump back to its first line.
    pub with_jump_fixers: HashMap<Arc, Option<Arc>>,
    // What coverage.py says an arc out of a module, class or function does.
    pub actions: HashMap<Arc, String>,
}

enum Block {
    Loop { start: i32, break_exits: Exits },
    Function { start: i32, name: String },
    Try { handler_start: Option<i32> },
}

struct Analyzer<'a> {
    source: &'a Source,
    multiline: &'a Multiline,
    // Indexed by line: does a statement start here?
    statements: &'a [bool],
    arcs: HashSet<Arc>,
    actions: HashMap<Arc, String>,
    blocks: Vec<Block>,
    current_with_starts: HashSet<i32>,
    all_with_starts: HashSet<i32>,
    with_entries: HashSet<Arc>,
    with_exits: HashSet<Arc>,
}

pub fn analyze(
    body: &[Stmt],
    source: &Source,
    multiline: &Multiline,
    statements: &[bool],
) -> Result<ArcFacts, String> {
    let mut analyzer = Analyzer {
        source,
        multiline,
        statements,
        arcs: HashSet::new(),
        actions: HashMap::new(),
        blocks: Vec::new(),
        current_with_starts: HashSet::new(),
        all_with_starts: HashSet::new(),
        with_entries: HashSet::new(),
        with_exits: HashSet::new(),
    };
    analyzer.module(body);
    analyzer.nested_code_objects(body);
    let with_jump_fixers = analyzer.with_jump_fixers()?;
    Ok(ArcFacts {
        arcs: analyzer.arcs,
        with_jump_fixers,
        actions: analyzer.actions,
    })
}

fn union(exits: &mut Exits, more: Exits) {
    exits.extend(more);
    exits.sort_unstable();
    exits.dedup();
}

// coverage.py's `is_constant_test_expr`: `(is_constant, value)`.
fn is_constant_test_expr(expr: &Expr) -> (bool, bool) {
    if let Some(value) = constant_truthiness(expr) {
        return (true, value);
    }
    match expr {
        Expr::Name(name) if name.id.as_str() == "__debug__" => (true, true),
        Expr::UnaryOp(unary) if unary.op == UnaryOp::Not => {
            let (is_constant, value) = is_constant_test_expr(&unary.operand);
            (is_constant, !value)
        }
        Expr::BoolOp(bool_op) => {
            let results: Vec<_> = bool_op.values.iter().map(is_constant_test_expr).collect();
            if results.iter().all(|(is_constant, _)| *is_constant) {
                let mut values = results.iter().map(|(_, value)| *value);
                let value = match bool_op.op {
                    BoolOp::Or => values.any(|v| v),
                    BoolOp::And => values.all(|v| v),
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

    fn add_arc(&mut self, start: i32, end: i32) {
        self.arcs.insert((start, end));
        if self.current_with_starts.contains(&start) {
            self.with_entries.insert((start, end));
        }
    }

    fn add_arc_doing(&mut self, start: i32, end: i32, action: String) {
        self.actions.entry((start, end)).or_insert(action);
        self.add_arc(start, end);
    }

    fn module(&mut self, body: &[Stmt]) {
        let start = self.multiline.first(1);
        if body.is_empty() {
            self.add_arc(start, -start);
        } else {
            for exit in self.process_body(body, Vec::new()) {
                self.add_arc_doing(exit, -start, "exit the module".to_string());
            }
        }
    }

    // Analyzes every function and class under `body` as its own code object.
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
                    for exit in self.process_body(&def.body, Vec::new()) {
                        self.add_arc_doing(exit, -start, format!("exit class '{}'", def.name));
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
                self.add_arc(*prev, line);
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

    fn process_continue_exits(&mut self, exits: &[i32]) {
        let loop_start = self.blocks.iter().rev().find_map(|block| match block {
            Block::Loop { start, .. } => Some(*start),
            _ => None,
        });
        if let Some(start) = loop_start {
            for exit in exits {
                self.add_arc(*exit, start);
            }
        }
    }

    fn process_raise_exits(&mut self, exits: &[i32]) {
        let target = self.blocks.iter().rev().find_map(|block| match block {
            Block::Function { start, name } => Some(Some((
                -*start,
                Some(format!("except from function '{name}'")),
            ))),
            // A `try` with only a `finally` takes the raise and adds no arc.
            Block::Try { handler_start } => Some(handler_start.map(|start| (start, None))),
            Block::Loop { .. } => None,
        });
        if let Some(Some((target, action))) = target {
            for exit in exits {
                match &action {
                    Some(action) => self.add_arc_doing(*exit, target, action.clone()),
                    None => self.add_arc(*exit, target),
                }
            }
        }
    }

    fn process_return_exits(&mut self, exits: &[i32]) {
        let function = self.blocks.iter().rev().find_map(|block| match block {
            Block::Function { start, name } => Some((*start, name.clone())),
            _ => None,
        });
        if let Some((start, name)) = function {
            for exit in exits {
                self.add_arc_doing(*exit, -start, format!("return from function '{name}'"));
            }
        }
    }

    fn pop_loop(&mut self) -> Exits {
        match self.blocks.pop() {
            Some(Block::Loop { break_exits, .. }) => break_exits,
            _ => unreachable!("loop blocks are pushed and popped in pairs"),
        }
    }

    // The arc starts leaving `stmt`, whose first line is `here`.
    fn node_exits(&mut self, stmt: &Stmt, here: i32) -> Exits {
        match stmt {
            Stmt::Break(_) => {
                self.process_break_exits(vec![here]);
                Vec::new()
            }
            Stmt::Continue(_) => {
                self.process_continue_exits(&[here]);
                Vec::new()
            }
            Stmt::Raise(_) => {
                self.process_raise_exits(&[here]);
                Vec::new()
            }
            Stmt::Return(_) => {
                self.process_return_exits(&[here]);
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
                for exit in self.process_body(&node.body, vec![here]) {
                    self.add_arc(exit, here);
                }
                let mut exits = self.pop_loop();
                if node.orelse.is_empty() {
                    union(&mut exits, vec![here]);
                } else {
                    let else_exits = self.process_body(&node.orelse, vec![here]);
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
                for exit in self.process_body(&node.body, vec![here]) {
                    self.add_arc(exit, here);
                }
                let mut exits = self.pop_loop();
                if !node.orelse.is_empty() {
                    let else_exits = self.process_body(&node.orelse, vec![here]);
                    union(&mut exits, else_exits);
                } else if !constant_test {
                    union(&mut exits, vec![here]);
                }
                exits
            }
            Stmt::If(node) => self.if_chain(here, &node.test, &node.body, &node.elif_else_clauses),
            Stmt::Match(node) => {
                let mut last_start = here;
                let mut exits = Vec::new();
                for case in &node.cases {
                    let case_start = self.line(case.pattern.start());
                    self.add_arc(last_start, case_start);
                    let body_exits = self.process_body(&case.body, vec![case_start]);
                    union(&mut exits, body_exits);
                    last_start = case_start;
                }
                if !node.cases.last().is_some_and(case_is_irrefutable) {
                    union(&mut exits, vec![last_start]);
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
                let mut exits = self.process_body(&node.body, vec![here]);
                if has_finally {
                    // Raises in the handlers and the `else` go to the `finally`.
                    if let Some(Block::Try { handler_start }) = self.blocks.last_mut() {
                        *handler_start = None;
                    }
                } else {
                    self.blocks.pop();
                }
                let mut handler_exits = Vec::new();
                for ExceptHandler::ExceptHandler(handler) in &node.handlers {
                    let start = self.line(handler.start());
                    let body_exits = self.process_body(&handler.body, vec![start]);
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
                self.current_with_starts.insert(here);
                self.all_with_starts.insert(here);
                let exits = self.process_body(&node.body, vec![here]);
                self.current_with_starts.remove(&here);
                if exits.is_empty() {
                    return exits;
                }
                for exit in exits {
                    self.add_arc(exit, here);
                    self.with_exits.insert((exit, here));
                }
                vec![here]
            }
            _ => vec![here],
        }
    }

    fn decorated(&mut self, stmt: &Stmt, decorators: impl Iterator<Item = TextSize>) -> Exits {
        let main_line = definition_line(self.source, stmt);
        let mut last = None;
        for decorator in decorators {
            let start = self.line(decorator);
            if let Some(last) = last
                && last != start
            {
                self.add_arc(last, start);
            }
            last = Some(start);
        }
        if let Some(last) = last {
            self.add_arc(last, main_line);
        }
        vec![main_line]
    }

    // `start` is the line of an `if` or `elif`; `clauses` are the ones after it.
    fn if_chain(
        &mut self,
        start: i32,
        test: &Expr,
        body: &[Stmt],
        clauses: &[ElifElseClause],
    ) -> Exits {
        let (constant_test, value) = is_constant_test_expr(test);
        let mut exits = Vec::new();
        if !constant_test || value {
            exits = self.process_body(body, vec![start]);
        }
        if !constant_test || !value {
            let orelse_exits = match clauses.split_first() {
                None => vec![start],
                Some((clause, rest)) => match &clause.test {
                    // Python's AST holds an `elif` as an `if` alone in the `else`.
                    Some(test) => {
                        let line = self.line(clause.start());
                        if self.is_statement(line) {
                            self.add_arc(start, line);
                            self.if_chain(line, test, &clause.body, rest)
                        } else {
                            vec![start]
                        }
                    }
                    None => self.process_body(&clause.body, vec![start]),
                },
            };
            union(&mut exits, orelse_exits);
        }
        exits
    }

    fn with_jump_fixers(&self) -> Result<HashMap<Arc, Option<Arc>>, String> {
        let mut nexts: HashMap<i32, i32> = HashMap::new();
        for arc in &self.arcs {
            if self.all_with_starts.contains(&arc.0)
                && !self.with_entries.contains(arc)
                && let Some(other) = nexts.insert(arc.0, arc.1)
                && other != arc.1
            {
                return Err(format!(
                    "expected one arc leaving the with statement on line {}, got {} and {}",
                    arc.0, other, arc.1
                ));
            }
        }
        let final_next = |mut start: i32| {
            let mut next = nexts[&start];
            while self.with_exits.contains(&(start, next)) && nexts.contains_key(&next) {
                (start, next) = (next, nexts[&next]);
            }
            next
        };
        let mut fixers = HashMap::new();
        for (end, start) in &self.with_exits {
            if nexts.contains_key(start) {
                fixers.insert((*end, *start), Some((*end, final_next(*start))));
            }
        }
        for (start, next) in &nexts {
            if !self.with_exits.contains(&(*start, *start)) {
                fixers.insert((*start, *next), None);
            }
        }
        Ok(fixers)
    }
}
