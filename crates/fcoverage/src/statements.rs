//! Which lines start statements.
//!
//! coverage.py asks CPython: it compiles the file and reads the line table of
//! every code object. This module derives the same lines from the syntax tree:
//! every statement the compiler emits code for, minus the ones its dead-code
//! elimination drops (statements after a `return`, the body of `if False:`,
//! code after `while True:` with no `break`, ...).

use std::collections::HashMap;

use ruff_python_ast::visitor::{self, Visitor};
use ruff_python_ast::{
    BoolOp, ElifElseClause, ExceptHandler, Expr, FStringPartRef, MatchCase, Pattern, Stmt, StmtIf,
    UnaryOp,
};
use ruff_text_size::{Ranged, TextSize};

use crate::consts311::{self, Code, Scope as ConstScope};
use crate::fold;
use crate::python::PythonVersion;
use crate::source::Source;

pub struct StatementFacts {
    /// Lines that start statements, not yet mapped to first lines.
    pub starts: Vec<i32>,
    /// Inclusive line ranges of module, class and function docstrings.
    pub docstrings: Vec<(i32, i32)>,
    /// In the order coverage.py visits the nodes: parents before children.
    pub exclusion_rules: Vec<ExclusionRule>,
}

pub enum ExclusionRule {
    /// A function or class: excluding any line from its first decorator to its
    /// `def` line excludes the whole definition.
    Definition { first: i32, header: i32, end: i32 },
    /// A `case` that always matches: when every statement in its body is
    /// excluded, so is the pattern.
    IrrefutableCase {
        body: (i32, i32),
        /// Lines in the body that hold code without starting a statement.
        continuation_code: Vec<i32>,
        pattern: (i32, i32),
    },
}

#[derive(Clone, Copy, PartialEq)]
enum Scope {
    Module,
    Class,
    Function,
}

#[derive(Clone, Copy)]
struct Context {
    scope: Scope,
    /// Inside a compound statement of this scope.
    conditional: bool,
    /// Whether the compiler keeps the code here.
    live: bool,
    /// Inside a code object named `__annotate__`, whose lines coverage.py
    /// leaves out: it takes every such code object for deferred annotations.
    silent: bool,
}

enum Frame {
    Loop {
        breaks: bool,
    },
    /// A `try` whose `finally` never completes swallows a `break` passing through.
    Finally {
        completes: bool,
    },
}

struct Walker<'a> {
    source: &'a Source,
    version: PythonVersion,
    future_annotations: bool,
    frames: Vec<Frame>,
    facts: StatementFacts,
    /// Whether the compiler keeps each statement, by start offset: 3.11 only.
    live_at: HashMap<TextSize, bool>,
}

pub fn collect(body: &[Stmt], source: &Source, version: PythonVersion) -> StatementFacts {
    let future_annotations = body.iter().any(|stmt| match stmt {
        Stmt::ImportFrom(import) => {
            import
                .module
                .as_ref()
                .is_some_and(|m| m.as_str() == "__future__")
                && import
                    .names
                    .iter()
                    .any(|alias| alias.name.as_str() == "annotations")
        }
        _ => false,
    });
    let mut walker = Walker {
        source,
        version,
        future_annotations,
        frames: Vec::new(),
        live_at: HashMap::new(),
        facts: StatementFacts {
            starts: Vec::new(),
            docstrings: Vec::new(),
            exclusion_rules: Vec::new(),
        },
    };
    walker.docstring(body);
    let context = Context {
        scope: Scope::Module,
        conditional: false,
        live: true,
        silent: false,
    };
    let completes = walker.body(body, context);
    walker.keep_dead_code_objects(body, ConstScope::Module, completes);
    walker.facts
}

/// The line of the `def`, `async` or `class` keyword, which follows the decorators.
pub fn definition_line(source: &Source, stmt: &Stmt) -> i32 {
    let decorators = match stmt {
        Stmt::FunctionDef(def) => &def.decorator_list,
        Stmt::ClassDef(def) => &def.decorator_list,
        _ => return source.line_of(stmt.start().to_u32()),
    };
    let Some(last) = decorators.last() else {
        return source.line_of(stmt.start().to_u32());
    };
    let bytes = source.text.as_bytes();
    let mut offset = last.end().to_usize();
    loop {
        match bytes.get(offset) {
            Some(b' ' | b'\t' | b'\n' | b'\\') => offset += 1,
            Some(b'#') => {
                while bytes.get(offset).is_some_and(|b| *b != b'\n') {
                    offset += 1;
                }
            }
            _ => break,
        }
    }
    source.line_of(offset as u32)
}

pub fn case_is_irrefutable(case: &MatchCase) -> bool {
    case.guard.is_none() && pattern_is_irrefutable(&case.pattern)
}

fn pattern_is_irrefutable(mut pattern: &Pattern) -> bool {
    while let Pattern::MatchOr(or) = pattern {
        match or.patterns.last() {
            Some(last) => pattern = last,
            None => return false,
        }
    }
    loop {
        match pattern {
            Pattern::MatchAs(matched) => match &matched.pattern {
                Some(inner) => pattern = inner,
                None => return true,
            },
            _ => return false,
        }
    }
}

/// Whether a test can come out true, and whether it can come out false, as the
/// compiler sees it: it folds jumps on constants and on nothing else.
fn outcomes(test: &Expr, version: PythonVersion) -> (bool, bool) {
    if version < PythonVersion::PY314
        && let Some(truthy) = fold::truthiness(test, version)
    {
        return (truthy, !truthy);
    }
    match test {
        Expr::BooleanLiteral(literal) => (literal.value, !literal.value),
        Expr::NoneLiteral(_) => (false, true),
        Expr::EllipsisLiteral(_) => (true, false),
        Expr::NumberLiteral(_) | Expr::StringLiteral(_) | Expr::BytesLiteral(_) => {
            let truthy = constant_truthiness(test).unwrap_or(true);
            (truthy, !truthy)
        }
        Expr::FString(fstring) => {
            // An f-string with no replacement fields compiles to a constant.
            let mut empty = true;
            for part in &fstring.value {
                match part {
                    FStringPartRef::Literal(literal) => empty &= literal.value.is_empty(),
                    FStringPartRef::FString(fstring) => {
                        for element in &fstring.elements {
                            match element.as_literal() {
                                Some(literal) => empty &= literal.value.is_empty(),
                                None => return (true, true),
                            }
                        }
                    }
                }
            }
            if empty && version < PythonVersion::PY313 {
                // Not yet a constant: it compiles to an empty string build.
                return (true, true);
            }
            (!empty, empty)
        }
        Expr::Name(name) if name.id.as_str() == "__debug__" => (true, false),
        Expr::UnaryOp(unary) if unary.op == UnaryOp::Not => {
            let (can_be_true, can_be_false) = outcomes(&unary.operand, version);
            (can_be_false, can_be_true)
        }
        Expr::BoolOp(bool_op) => {
            // `and` reaches its next operand through a true one and leaves
            // early through a false one; `or` is the mirror image.
            let is_and = bool_op.op == BoolOp::And;
            let mut reached = true;
            let mut left_early = false;
            for value in &bool_op.values {
                if !reached {
                    break;
                }
                let (can_be_true, can_be_false) = outcomes(value, version);
                let (goes_on, leaves) = if is_and {
                    (can_be_true, can_be_false)
                } else {
                    (can_be_false, can_be_true)
                };
                left_early |= leaves;
                reached = goes_on;
            }
            if is_and {
                (reached, left_early)
            } else {
                (left_early, reached)
            }
        }
        Expr::If(conditional) => {
            let (test_true, test_false) = outcomes(&conditional.test, version);
            let (body_true, body_false) = outcomes(&conditional.body, version);
            let (else_true, else_false) = outcomes(&conditional.orelse, version);
            (
                (test_true && body_true) || (test_false && else_true),
                (test_true && body_false) || (test_false && else_false),
            )
        }
        _ => (true, true),
    }
}

/// `bool(node.value)` for an `ast.Constant`, or `None` for any other node.
pub fn constant_truthiness(expr: &Expr) -> Option<bool> {
    use ruff_python_ast::Number;
    Some(match expr {
        Expr::BooleanLiteral(literal) => literal.value,
        Expr::NoneLiteral(_) => false,
        Expr::EllipsisLiteral(_) => true,
        Expr::NumberLiteral(number) => match &number.value {
            Number::Int(int) => int.as_u64() != Some(0),
            Number::Float(float) => *float != 0.0,
            Number::Complex { real, imag } => *real != 0.0 || *imag != 0.0,
        },
        Expr::StringLiteral(string) => !string.value.is_empty(),
        Expr::BytesLiteral(bytes) => !bytes.value.is_empty(),
        _ => return None,
    })
}

fn deletes_nothing(target: &Expr) -> bool {
    match target {
        Expr::Tuple(tuple) => tuple.elts.iter().all(deletes_nothing),
        Expr::List(list) => list.elts.iter().all(deletes_nothing),
        _ => false,
    }
}

fn is_docstring(stmt: &Stmt) -> bool {
    matches!(stmt, Stmt::Expr(expr) if expr.value.is_string_literal_expr())
}

struct ExpressionLines<'a> {
    source: &'a Source,
    lines: Vec<i32>,
}

impl<'a> Visitor<'a> for ExpressionLines<'_> {
    fn visit_expr(&mut self, expr: &'a Expr) {
        self.lines.push(self.source.line_of(expr.start().to_u32()));
        visitor::walk_expr(self, expr);
    }
}

/// Finds the expressions that compile to code objects of their own, without
/// entering nested functions and classes.
struct NestedCodeLines<'a> {
    source: &'a Source,
    /// Comprehensions are inlined into functions but not into annotations.
    comprehensions: bool,
    lines: Vec<i32>,
}

impl<'a> Visitor<'a> for NestedCodeLines<'_> {
    fn visit_expr(&mut self, expr: &'a Expr) {
        let own_code = match expr {
            Expr::Lambda(_) | Expr::Generator(_) => true,
            Expr::ListComp(_) | Expr::SetComp(_) | Expr::DictComp(_) => self.comprehensions,
            _ => false,
        };
        if own_code {
            self.lines.push(self.source.line_of(expr.start().to_u32()));
        }
        visitor::walk_expr(self, expr);
    }

    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        match stmt {
            Stmt::FunctionDef(def) => {
                def.decorator_list
                    .iter()
                    .for_each(|decorator| self.visit_decorator(decorator));
                self.visit_parameters(&def.parameters);
            }
            Stmt::ClassDef(def) => {
                def.decorator_list
                    .iter()
                    .for_each(|decorator| self.visit_decorator(decorator));
                def.arguments
                    .iter()
                    .for_each(|arguments| self.visit_arguments(arguments));
            }
            _ => visitor::walk_stmt(self, stmt),
        }
    }
}

impl Walker<'_> {
    fn line(&self, offset: TextSize) -> i32 {
        self.source.line_of(offset.to_u32())
    }

    fn start(&mut self, context: Context, line: i32) {
        if context.live && !context.silent {
            self.facts.starts.push(line);
        }
    }

    fn nested_code_lines(&self, comprehensions: bool) -> NestedCodeLines<'_> {
        NestedCodeLines {
            source: self.source,
            comprehensions,
            lines: Vec::new(),
        }
    }

    fn docstring(&mut self, body: &[Stmt]) {
        if let Some(first) = body.first().filter(|stmt| is_docstring(stmt)) {
            self.facts
                .docstrings
                .push((self.line(first.start()), self.line(first.end())));
        }
    }

    /// Walks `body`; returns whether control can run off its end.
    fn body(&mut self, body: &[Stmt], context: Context) -> bool {
        let mut live = context.live;
        for stmt in body {
            let completes = self.stmt(stmt, Context { live, ..context });
            live &= completes;
        }
        live
    }

    fn nested(&mut self, body: &[Stmt], context: Context) -> bool {
        self.body(
            body,
            Context {
                conditional: true,
                ..context
            },
        )
    }

    fn definition(&mut self, stmt: &Stmt, body: &[Stmt], context: Context, scope: Scope) {
        let first = self.line(stmt.start());
        let header = definition_line(self.source, stmt);
        let decorators = match stmt {
            Stmt::FunctionDef(def) => &def.decorator_list,
            Stmt::ClassDef(def) => &def.decorator_list,
            _ => unreachable!("definition() takes a function or a class"),
        };
        if context.silent {
            // The definition's own code object still counts, and starts here.
            self.start(
                Context {
                    silent: false,
                    ..context
                },
                first,
            );
        } else {
            for decorator in decorators {
                self.start(context, self.line(decorator.start()));
            }
            self.start(context, header);
        }
        self.docstring(body);
        self.facts.exclusion_rules.push(ExclusionRule::Definition {
            first,
            header,
            end: self.line(stmt.end()),
        });

        self.code_object(stmt, body, context.live, scope);
    }

    /// Walks the code object a definition compiles to.
    fn code_object(&mut self, stmt: &Stmt, body: &[Stmt], live: bool, scope: Scope) {
        let name = match stmt {
            Stmt::FunctionDef(def) => def.name.as_str(),
            Stmt::ClassDef(def) => def.name.as_str(),
            _ => unreachable!("code_object() takes a function or a class"),
        };
        let silent = name == "__annotate__";
        if silent && live {
            // Before 3.12 comprehensions are code objects of their own too.
            let mut nested = self.nested_code_lines(self.version < PythonVersion::PY312);
            nested.visit_body(body);
            self.facts.starts.extend(nested.lines);
        }

        let outer_frames = std::mem::take(&mut self.frames);
        let inner = Context {
            scope,
            conditional: false,
            live,
            silent,
        };
        let completes = match body.split_first() {
            // A function's docstring is a constant of its code object: no code runs for it.
            Some((first, rest)) if scope == Scope::Function && is_docstring(first) => {
                self.body(rest, inner)
            }
            _ => self.body(body, inner),
        };
        self.frames = outer_frames;
        if live {
            let scope = match scope {
                Scope::Class => ConstScope::Class { name },
                _ => ConstScope::Function,
            };
            self.keep_dead_code_objects(body, scope, completes);
        }
    }

    /// 3.11 keeps some code objects that were compiled in dead code.
    fn keep_dead_code_objects(&mut self, body: &[Stmt], scope: ConstScope, completes: bool) {
        if self.version != PythonVersion::PY311 {
            return;
        }
        let survivors = consts311::survivors(
            body,
            scope,
            &self.live_at,
            completes,
            self.future_annotations,
        );
        for code in survivors {
            match code {
                Code::Expr(expr) => {
                    let mut nested = self.nested_code_lines(true);
                    nested.visit_expr(expr);
                    self.facts.starts.extend(nested.lines);
                }
                Code::Def(stmt) => {
                    // Its code starts at the first decorator.
                    self.facts.starts.push(self.line(stmt.start()));
                    match stmt {
                        Stmt::FunctionDef(def) => {
                            self.code_object(stmt, &def.body, true, Scope::Function)
                        }
                        Stmt::ClassDef(def) => {
                            self.code_object(stmt, &def.body, true, Scope::Class)
                        }
                        _ => unreachable!("only definitions are statements with code objects"),
                    }
                }
            }
        }
    }

    /// Whether a `break` here reaches the end of its loop.
    fn record_break(&mut self) {
        for frame in self.frames.iter_mut().rev() {
            match frame {
                Frame::Finally { completes: false } => return,
                Frame::Finally { completes: true } => {}
                Frame::Loop { breaks } => {
                    *breaks = true;
                    return;
                }
            }
        }
    }

    fn pop_loop(&mut self) -> bool {
        match self.frames.pop() {
            Some(Frame::Loop { breaks }) => breaks,
            _ => unreachable!("loop frames are pushed and popped in pairs"),
        }
    }

    fn if_chain(
        &mut self,
        test: &Expr,
        body: &[Stmt],
        clauses: &[ElifElseClause],
        context: Context,
    ) -> bool {
        let (can_be_true, can_be_false) = outcomes(test, self.version);
        let body_completes = self.nested(
            body,
            Context {
                live: context.live && can_be_true,
                ..context
            },
        );
        let orelse = Context {
            live: context.live && can_be_false,
            ..context
        };
        let orelse_completes = match clauses.split_first() {
            None => orelse.live,
            Some((clause, rest)) => match &clause.test {
                Some(test) => {
                    self.start(orelse, self.line(clause.start()));
                    // An `elif` is an `if` nested in the `else`, so its
                    // branches sit one conditional block deeper.
                    self.if_chain(
                        test,
                        &clause.body,
                        rest,
                        Context {
                            conditional: true,
                            ..orelse
                        },
                    )
                }
                None => self.nested(&clause.body, orelse),
            },
        };
        body_completes || orelse_completes
    }

    /// Records `stmt` and everything in it; returns whether control can pass it.
    fn stmt(&mut self, stmt: &Stmt, context: Context) -> bool {
        if self.version == PythonVersion::PY311 {
            self.live_at.insert(stmt.start(), context.live);
        }
        let line = self.line(stmt.start());
        match stmt {
            Stmt::FunctionDef(def) => {
                self.definition(stmt, &def.body, context, Scope::Function);
                context.live
            }
            Stmt::ClassDef(def) => {
                self.definition(stmt, &def.body, context, Scope::Class);
                context.live
            }
            Stmt::Global(_) | Stmt::Nonlocal(_) => context.live,
            // `del ()` and `del []` delete nothing and compile to no code.
            Stmt::Delete(delete) if delete.targets.iter().all(deletes_nothing) => context.live,
            Stmt::AnnAssign(assign) if assign.value.is_none() => {
                let runs_code = match &*assign.target {
                    // The object of `self.x: int` or `xs[0]: int` is evaluated.
                    Expr::Attribute(_) | Expr::Subscript(_) => true,
                    // Before 3.14 annotations outside functions are evaluated
                    // eagerly, and stored when the target is a bare name.
                    Expr::Name(_) if self.version < PythonVersion::PY314 => {
                        context.scope != Scope::Function
                            && (assign.simple || !self.future_annotations)
                    }
                    Expr::Name(_) if assign.simple => match context.scope {
                        Scope::Module => true,
                        Scope::Class => {
                            self.future_annotations || context.conditional || {
                                // The annotation is deferred, but a lambda or
                                // comprehension in it is a code object with a line.
                                let mut nested = self.nested_code_lines(true);
                                nested.visit_expr(&assign.annotation);
                                !nested.lines.is_empty()
                            }
                        }
                        Scope::Function => false,
                    },
                    _ => false,
                };
                if runs_code {
                    self.start(context, line);
                }
                context.live
            }
            Stmt::Return(_) | Stmt::Raise(_) | Stmt::Continue(_) => {
                self.start(context, line);
                false
            }
            Stmt::Break(_) => {
                self.start(context, line);
                if context.live {
                    self.record_break();
                }
                false
            }
            Stmt::Assert(assert) => {
                self.start(context, line);
                context.live && outcomes(&assert.test, self.version).0
            }
            Stmt::If(StmtIf {
                test,
                body,
                elif_else_clauses,
                ..
            }) => {
                self.start(context, line);
                self.if_chain(test, body, elif_else_clauses, context)
            }
            Stmt::While(node) => {
                self.start(context, line);
                let (can_be_true, can_be_false) = outcomes(&node.test, self.version);
                self.frames.push(Frame::Loop { breaks: false });
                self.nested(
                    &node.body,
                    Context {
                        live: context.live && can_be_true,
                        ..context
                    },
                );
                let breaks = self.pop_loop();
                let orelse_completes = self.nested(
                    &node.orelse,
                    Context {
                        live: context.live && can_be_false,
                        ..context
                    },
                );
                orelse_completes || breaks
            }
            Stmt::For(node) => {
                self.start(context, line);
                self.frames.push(Frame::Loop { breaks: false });
                self.nested(&node.body, context);
                let breaks = self.pop_loop();
                let orelse_completes = self.nested(&node.orelse, context);
                orelse_completes || breaks
            }
            Stmt::With(node) => {
                self.start(context, line);
                self.nested(&node.body, context);
                // A context manager can swallow the exception that ended its
                // body, so the compiler keeps what follows a `with`.
                context.live
            }
            Stmt::Try(node) => {
                self.start(context, line);
                let finally_completes = self.nested(&node.finalbody, context);
                let has_finally = !node.finalbody.is_empty();
                if has_finally {
                    self.frames.push(Frame::Finally {
                        completes: finally_completes,
                    });
                }
                let body_completes = self.nested(&node.body, context);
                let mut completes = self.nested(
                    &node.orelse,
                    Context {
                        live: context.live && body_completes,
                        ..context
                    },
                );
                for handler in &node.handlers {
                    let ExceptHandler::ExceptHandler(handler) = handler;
                    self.start(context, self.line(handler.start()));
                    completes |= self.nested(&handler.body, context);
                }
                if has_finally {
                    self.frames.pop();
                }
                completes && finally_completes
            }
            Stmt::Match(node) => {
                self.start(context, line);
                let mut completes = false;
                let mut reached = context.live;
                for case in &node.cases {
                    let pattern_line = self.line(case.pattern.start());
                    self.start(
                        Context {
                            live: reached,
                            ..context
                        },
                        pattern_line,
                    );
                    let (guard_true, guard_false) = case
                        .guard
                        .as_deref()
                        .map_or((true, false), |guard| outcomes(guard, self.version));
                    let refutable = !pattern_is_irrefutable(&case.pattern);
                    if case_is_irrefutable(case) {
                        self.irrefutable_case(case);
                    }
                    completes |= self.nested(
                        &case.body,
                        Context {
                            live: reached && guard_true,
                            ..context
                        },
                    );
                    reached &= refutable || guard_false;
                }
                completes || reached
            }
            _ => {
                self.start(context, line);
                context.live
            }
        }
    }

    fn irrefutable_case(&mut self, case: &MatchCase) {
        let (Some(first), Some(last)) = (case.body.first(), case.body.last()) else {
            return;
        };
        let mut expressions = ExpressionLines {
            source: self.source,
            lines: Vec::new(),
        };
        for stmt in &case.body {
            expressions.visit_stmt(stmt);
        }
        self.facts
            .exclusion_rules
            .push(ExclusionRule::IrrefutableCase {
                body: (self.line(first.start()), self.line(last.end())),
                continuation_code: expressions.lines,
                pattern: (
                    self.line(case.pattern.start()),
                    self.line(case.pattern.end()),
                ),
            });
    }
}
