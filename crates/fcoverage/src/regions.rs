//! Functions and classes as regions of a file: coverage.py's `regions.py`.

use std::collections::BTreeSet;
use std::ops::RangeInclusive;

use ruff_python_ast::{ExceptHandler, Stmt};
use ruff_text_size::Ranged;

use crate::source::Source;
use crate::statements::definition_line;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RegionKind {
    Function,
    Class,
}

pub struct CodeRegion {
    pub kind: RegionKind,
    /// Dotted through the enclosing functions and classes.
    pub name: String,
    /// The line of the `def` or `class` keyword.
    pub start: i32,
    /// A function's body lines, less nested functions'; a class's method
    /// lines, less nested classes'. Blank and comment lines included.
    pub lines: BTreeSet<i32>,
}

pub fn code_regions(body: &[Stmt], source: &Source) -> Vec<CodeRegion> {
    let mut finder = RegionFinder {
        source,
        regions: Vec::new(),
        context: Vec::new(),
    };
    finder.body(body);
    finder.regions
}

struct RegionFinder<'a> {
    source: &'a Source,
    regions: Vec<CodeRegion>,
    /// The enclosing regions, innermost last: index and unqualified name.
    context: Vec<(usize, &'a str)>,
}

impl<'a> RegionFinder<'a> {
    fn body(&mut self, body: &'a [Stmt]) {
        for stmt in body {
            self.stmt(stmt);
        }
    }

    /// Visits what coverage.py's `STATEMENT_FIELDS` reach.
    fn stmt(&mut self, stmt: &'a Stmt) {
        match stmt {
            Stmt::FunctionDef(def) => self.function(stmt, def.name.as_str(), &def.body),
            Stmt::ClassDef(def) => self.class(stmt, def.name.as_str(), &def.body),
            Stmt::If(node) => {
                self.body(&node.body);
                for clause in &node.elif_else_clauses {
                    self.body(&clause.body);
                }
            }
            Stmt::For(node) => {
                self.body(&node.body);
                self.body(&node.orelse);
            }
            Stmt::While(node) => {
                self.body(&node.body);
                self.body(&node.orelse);
            }
            Stmt::With(node) => self.body(&node.body),
            Stmt::Try(node) => {
                self.body(&node.body);
                for ExceptHandler::ExceptHandler(handler) in &node.handlers {
                    self.body(&handler.body);
                }
                self.body(&node.orelse);
                self.body(&node.finalbody);
            }
            Stmt::Match(node) => {
                for case in &node.cases {
                    self.body(&case.body);
                }
            }
            _ => {}
        }
    }

    /// CPython's `lineno`, which for a decorated definition is past the decorators.
    fn first_line(&self, stmt: &Stmt) -> i32 {
        definition_line(self.source, stmt)
    }

    fn last_line(&self, stmt: &Stmt) -> i32 {
        self.source.line_of(stmt.end().to_u32())
    }

    fn function(&mut self, stmt: &'a Stmt, name: &'a str, body: &'a [Stmt]) {
        let (Some(first), Some(last)) = (body.first(), body.last()) else {
            return;
        };
        let lines: RangeInclusive<i32> = self.first_line(first)..=self.last_line(last);
        if let Some(&(parent, _)) = self.context.last()
            && self.regions[parent].kind == RegionKind::Class
        {
            self.regions[parent].lines.extend(lines.clone());
        }
        if let Some(&(ancestor, _)) = self
            .context
            .iter()
            .rev()
            .find(|(index, _)| self.regions[*index].kind == RegionKind::Function)
        {
            self.regions[ancestor]
                .lines
                .retain(|line| !lines.contains(line));
        }
        self.push(RegionKind::Function, stmt, name, lines.collect());
        self.body(body);
        self.context.pop();
    }

    fn class(&mut self, stmt: &'a Stmt, name: &'a str, body: &'a [Stmt]) {
        let index = self.push(RegionKind::Class, stmt, name, BTreeSet::new());
        self.body(body);
        self.context.pop();
        if let Some(&(ancestor, _)) = self
            .context
            .iter()
            .rev()
            .find(|(index, _)| self.regions[*index].kind == RegionKind::Class)
        {
            let lines = std::mem::take(&mut self.regions[index].lines);
            self.regions[ancestor]
                .lines
                .retain(|line| !lines.contains(line));
            self.regions[index].lines = lines;
        }
    }

    /// Adds a region and enters it.
    fn push(
        &mut self,
        kind: RegionKind,
        stmt: &Stmt,
        name: &'a str,
        lines: BTreeSet<i32>,
    ) -> usize {
        self.context.push((self.regions.len(), name));
        let name = self
            .context
            .iter()
            .map(|(_, name)| *name)
            .collect::<Vec<_>>()
            .join(".");
        self.regions.push(CodeRegion {
            kind,
            name,
            start: self.first_line(stmt),
            lines,
        });
        self.regions.len() - 1
    }
}
