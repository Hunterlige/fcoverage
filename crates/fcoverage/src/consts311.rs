//! Which code objects in dead code CPython 3.11 keeps.
//!
//! 3.11 compiles dead code like live code, then drops the dead instructions.
//! A lambda, comprehension, function or class compiled there is a constant of
//! the enclosing code object, and `trim_unused_consts` cuts the constants only
//! after the last one a live instruction loads. So a dead code object survives,
//! lines and all, when live code loads a constant added after it.
//!
//! This replays the order in which 3.11's compiler adds constants to one code
//! object. Later versions remove unused constants outright.

use std::collections::HashMap;

use ruff_python_ast::{
    CmpOp, ExceptHandler, Expr, FStringPartRef, InterpolatedStringElement, Parameters, Pattern,
    Stmt,
};
use ruff_text_size::{Ranged, TextSize};

use crate::fold::{self, Value};
use crate::python::PythonVersion;

/// A code object compiled in dead code.
pub enum Code<'a> {
    Expr(&'a Expr),
    Def(&'a Stmt),
}

pub enum Scope<'a> {
    Module,
    Class { name: &'a str },
    Function,
}

/// The code objects in `body`'s dead code that 3.11 keeps.
///
/// `live` tells whether the compiler keeps each statement, by start offset;
/// `completes` whether control runs off the end of `body`.
pub fn survivors<'a>(
    body: &'a [Stmt],
    scope: Scope<'a>,
    live: &HashMap<TextSize, bool>,
    completes: bool,
    future_annotations: bool,
) -> Vec<Code<'a>> {
    let mut table = Table {
        live,
        slots: HashMap::new(),
        max_live: 0,
        appended_live: false,
        dead: Vec::new(),
        evaluates_annotations: !matches!(scope, Scope::Function),
        future_annotations,
    };
    let docstring = match body.first() {
        Some(Stmt::Expr(expr)) => expr.value.as_string_literal_expr(),
        _ => None,
    };
    let rest = if docstring.is_some() {
        &body[1..]
    } else {
        body
    };
    let docstring = docstring.map(|doc| str_key(doc.value.to_str()));
    match scope {
        Scope::Module => {
            if let Some(doc) = docstring {
                table.add(doc, true);
            }
        }
        Scope::Class { name } => {
            table.add(str_key(name), true);
            if let Some(doc) = docstring {
                table.add(doc, true);
            }
        }
        // The first constant is the docstring or None, kept either way.
        Scope::Function => table.add(docstring.unwrap_or_else(none), false),
    }
    table.body(rest);
    // The implicit `return None`.
    table.add(none(), completes);

    let Table {
        max_live,
        appended_live,
        dead,
        ..
    } = table;
    // `max_live` starts at 0: the first constant may be a docstring, always kept.
    dead.into_iter()
        .filter(|(index, _)| appended_live || *index <= max_live)
        .map(|(_, code)| code)
        .collect()
}

fn none() -> String {
    fold::key(&Value::None)
}

fn str_key(text: &str) -> String {
    fold::key(&Value::Str(text.to_string()))
}

fn int_key(int: i128) -> String {
    fold::key(&Value::Int(int))
}

fn tuple_key(keys: impl IntoIterator<Item = String>) -> String {
    let keys: Vec<String> = keys.into_iter().collect();
    format!("t({})", keys.join("\u{0}"))
}

struct Table<'a, 'l> {
    live: &'l HashMap<TextSize, bool>,
    slots: HashMap<String, usize>,
    max_live: usize,
    /// A live tuple the optimizer folded after code generation: it lands
    /// after every constant the code generator added.
    appended_live: bool,
    dead: Vec<(usize, Code<'a>)>,
    evaluates_annotations: bool,
    future_annotations: bool,
}

impl<'a> Table<'a, '_> {
    fn add(&mut self, key: String, live: bool) {
        let next = self.slots.len();
        let index = *self.slots.entry(key).or_insert(next);
        if live {
            self.max_live = self.max_live.max(index);
        }
    }

    fn code(&mut self, code: Code<'a>, live: bool) {
        let index = self.slots.len();
        let key = format!("code@{}", code_start(&code).to_u32());
        self.slots.insert(key, index);
        if live {
            self.max_live = self.max_live.max(index);
        } else {
            self.dead.push((index, code));
        }
    }

    /// A tuple of constants that the optimizer folds from `BUILD_TUPLE`.
    fn folded_tuple(&mut self, key: String, live: bool) {
        match self.slots.get(&key) {
            Some(&index) if live => self.max_live = self.max_live.max(index),
            Some(_) => {}
            None => self.appended_live |= live,
        }
    }

    fn constant(&self, expr: &Expr) -> Option<String> {
        fold::fold(expr, PythonVersion::PY311).map(|value| fold::key(&value))
    }

    fn body(&mut self, body: &'a [Stmt]) {
        for stmt in body {
            self.stmt(stmt);
        }
    }

    fn stmt(&mut self, stmt: &'a Stmt) {
        let live = self.live.get(&stmt.start()).copied().unwrap_or(false);
        match stmt {
            Stmt::Expr(node) => {
                // A constant statement compiles to nothing.
                if self.constant(&node.value).is_none() {
                    self.expr(&node.value, live);
                }
            }
            Stmt::Assign(node) => {
                self.expr(&node.value, live);
                for target in &node.targets {
                    self.target(target, live);
                }
            }
            Stmt::AugAssign(node) => {
                self.target(&node.target, live);
                self.expr(&node.value, live);
            }
            Stmt::AnnAssign(node) => {
                if let Some(value) = &node.value {
                    self.expr(value, live);
                    self.target(&node.target, live);
                } else if !matches!(&*node.target, Expr::Name(_)) {
                    self.target(&node.target, live);
                }
                if self.evaluates_annotations {
                    self.annotation(&node.annotation, live);
                    if let (true, Expr::Name(name)) = (node.simple, &*node.target) {
                        self.add(str_key(name.id.as_str()), live);
                    }
                }
            }
            Stmt::Return(node) => match &node.value {
                Some(value) => self.expr(value, live),
                None => self.add(none(), live),
            },
            Stmt::Delete(node) => {
                for target in &node.targets {
                    self.target(target, live);
                }
            }
            Stmt::Raise(node) => {
                if let Some(exc) = &node.exc {
                    self.expr(exc, live);
                }
                if let Some(cause) = &node.cause {
                    self.expr(cause, live);
                }
            }
            Stmt::Assert(node) => {
                self.test(&node.test, live);
                if let Some(msg) = &node.msg {
                    self.expr(msg, live);
                }
            }
            Stmt::Import(node) => {
                for _ in &node.names {
                    self.add(int_key(0), live);
                    self.add(none(), live);
                }
            }
            Stmt::ImportFrom(node) => {
                self.add(int_key(node.level.into()), live);
                let names = node.names.iter().map(|alias| str_key(alias.name.as_str()));
                self.add(tuple_key(names), live);
            }
            Stmt::If(node) => {
                self.test(&node.test, live);
                self.body(&node.body);
                for clause in &node.elif_else_clauses {
                    if let Some(test) = &clause.test {
                        let clause_live = clause
                            .body
                            .first()
                            .and_then(|first| self.live.get(&first.start()))
                            .copied()
                            .unwrap_or(live);
                        self.test(test, clause_live);
                    }
                    self.body(&clause.body);
                }
            }
            Stmt::While(node) => {
                self.test(&node.test, live);
                self.body(&node.body);
                self.body(&node.orelse);
            }
            Stmt::For(node) => {
                self.iterable(&node.iter, live);
                self.target(&node.target, live);
                self.body(&node.body);
                self.body(&node.orelse);
            }
            Stmt::With(node) => {
                for item in &node.items {
                    self.expr(&item.context_expr, live);
                    if let Some(vars) = &item.optional_vars {
                        self.target(vars, live);
                    }
                }
                self.body(&node.body);
                // `__exit__(None, None, None)`.
                for _ in &node.items {
                    self.add(none(), live);
                }
            }
            Stmt::Try(node) => {
                self.body(&node.body);
                self.body(&node.orelse);
                for handler in &node.handlers {
                    let ExceptHandler::ExceptHandler(handler) = handler;
                    if let Some(type_) = &handler.type_ {
                        self.expr(type_, live);
                    }
                    self.body(&handler.body);
                    if handler.name.is_some() {
                        // `name = None; del name` after the handler.
                        self.add(none(), live);
                    }
                }
                self.body(&node.finalbody);
            }
            Stmt::Match(node) => {
                self.expr(&node.subject, live);
                for case in &node.cases {
                    self.pattern(&case.pattern, live);
                    if let Some(guard) = &case.guard {
                        self.test(guard, live);
                    }
                    self.body(&case.body);
                }
            }
            Stmt::FunctionDef(def) => {
                for decorator in &def.decorator_list {
                    self.expr(&decorator.expression, live);
                }
                self.parameters(&def.parameters, def.returns.as_deref(), live);
                self.code(Code::Def(stmt), live);
            }
            Stmt::ClassDef(def) => {
                for decorator in &def.decorator_list {
                    self.expr(&decorator.expression, live);
                }
                self.code(Code::Def(stmt), live);
                self.add(str_key(def.name.as_str()), live);
                if let Some(arguments) = &def.arguments {
                    self.call_arguments(arguments, live);
                }
            }
            _ => {}
        }
    }

    /// A test the compiler jumps on: a constant here folds into the jump,
    /// so it takes a slot without a live load.
    fn test(&mut self, expr: &'a Expr, live: bool) {
        if let Some(key) = self.constant(expr) {
            self.add(key, false);
            return;
        }
        match expr {
            Expr::BoolOp(node) => {
                for value in &node.values {
                    self.test(value, live);
                }
            }
            Expr::UnaryOp(node) if node.op == ruff_python_ast::UnaryOp::Not => {
                self.test(&node.operand, live);
            }
            Expr::If(node) => {
                self.test(&node.test, live);
                self.test(&node.body, live);
                self.test(&node.orelse, live);
            }
            _ => self.expr(expr, live),
        }
    }

    /// A `for` loop's iterable or an `in` operand: a list or set of
    /// constants folds into a tuple or frozenset.
    fn iterable(&mut self, expr: &'a Expr, live: bool) {
        let elts = match expr {
            Expr::List(list) => &list.elts,
            Expr::Set(set) => &set.elts,
            _ => return self.expr(expr, live),
        };
        match elts
            .iter()
            .map(|elt| self.constant(elt))
            .collect::<Option<Vec<_>>>()
        {
            Some(keys) if matches!(expr, Expr::List(_)) => self.add(tuple_key(keys), live),
            Some(keys) => self.add(format!("frozenset{}", tuple_key(keys)), live),
            None => self.expr(expr, live),
        }
    }

    fn annotation(&mut self, expr: &'a Expr, live: bool) {
        if self.future_annotations {
            // The source text stands in for `ast.unparse`.
            self.add(format!("annotation@{}", expr.start().to_u32()), live);
        } else {
            self.expr(expr, live);
        }
    }

    fn target(&mut self, expr: &'a Expr, live: bool) {
        match expr {
            Expr::Attribute(node) => self.expr(&node.value, live),
            Expr::Subscript(node) => {
                self.expr(&node.value, live);
                self.slice(&node.slice, live);
            }
            Expr::Tuple(node) => node.elts.iter().for_each(|elt| self.target(elt, live)),
            Expr::List(node) => node.elts.iter().for_each(|elt| self.target(elt, live)),
            Expr::Starred(node) => self.target(&node.value, live),
            _ => {}
        }
    }

    fn slice(&mut self, expr: &'a Expr, live: bool) {
        match expr {
            Expr::Slice(slice) => {
                for bound in [&slice.lower, &slice.upper] {
                    match bound {
                        Some(bound) => self.expr(bound, live),
                        None => self.add(none(), live),
                    }
                }
                if let Some(step) = &slice.step {
                    self.expr(step, live);
                }
            }
            _ => self.expr(expr, live),
        }
    }

    fn parameters(&mut self, parameters: &'a Parameters, returns: Option<&'a Expr>, live: bool) {
        let positional: Vec<_> = parameters
            .posonlyargs
            .iter()
            .chain(&parameters.args)
            .filter_map(|p| p.default.as_deref())
            .collect();
        if !positional.is_empty() {
            let keys: Option<Vec<String>> = positional.iter().map(|d| self.constant(d)).collect();
            match keys {
                Some(keys) => {
                    // Loaded one by one, then replaced by the folded tuple.
                    for key in &keys {
                        self.add(key.clone(), false);
                    }
                    self.folded_tuple(tuple_key(keys), live);
                }
                None => positional.iter().for_each(|d| self.expr(d, live)),
            }
        }
        let keyword: Vec<_> = parameters
            .kwonlyargs
            .iter()
            .filter(|p| p.default.is_some())
            .collect();
        if !keyword.is_empty() {
            for parameter in &keyword {
                if let Some(default) = parameter.default.as_deref() {
                    self.expr(default, live);
                }
            }
            let names = keyword.iter().map(|p| str_key(p.parameter.name.as_str()));
            self.add(tuple_key(names), live);
        }
        // 3.11 evaluates annotations when it defines the function, as a
        // tuple of (name, annotation) pairs.
        let mut annotated: Vec<(&str, &'a Expr)> = Vec::new();
        for parameter in parameters
            .posonlyargs
            .iter()
            .chain(&parameters.args)
            .map(|p| &p.parameter)
            .chain(parameters.vararg.as_deref())
            .chain(parameters.kwonlyargs.iter().map(|p| &p.parameter))
            .chain(parameters.kwarg.as_deref())
        {
            if let Some(annotation) = parameter.annotation.as_deref() {
                annotated.push((parameter.name.as_str(), annotation));
            }
        }
        if let Some(returns) = returns {
            annotated.push(("return", returns));
        }
        if annotated.is_empty() {
            return;
        }
        let mut keys = Vec::new();
        let mut all_constant = true;
        for (name, annotation) in annotated {
            self.add(str_key(name), live);
            keys.push(str_key(name));
            if self.future_annotations {
                let key = format!("annotation@{}", annotation.start().to_u32());
                self.add(key.clone(), live);
                keys.push(key);
            } else {
                match self.constant(annotation) {
                    Some(key) => {
                        self.add(key.clone(), live);
                        keys.push(key);
                    }
                    None => {
                        all_constant = false;
                        self.expr(annotation, live);
                    }
                }
            }
        }
        if all_constant {
            self.folded_tuple(tuple_key(keys), live);
        }
    }

    fn call_arguments(&mut self, arguments: &'a ruff_python_ast::Arguments, live: bool) {
        let starred = arguments.args.iter().any(Expr::is_starred_expr)
            || arguments.keywords.iter().any(|k| k.arg.is_none());
        for arg in &arguments.args {
            self.expr(arg, live);
        }
        if starred {
            for keyword in &arguments.keywords {
                if let Some(name) = &keyword.arg {
                    self.add(str_key(name.as_str()), live);
                }
                self.expr(&keyword.value, live);
            }
        } else if !arguments.keywords.is_empty() {
            for keyword in &arguments.keywords {
                self.expr(&keyword.value, live);
            }
            // `KW_NAMES`, which keeps constants up to its own.
            let names = arguments
                .keywords
                .iter()
                .filter_map(|k| k.arg.as_ref())
                .map(|name| str_key(name.as_str()));
            self.add(tuple_key(names), live);
        }
    }

    fn pattern(&mut self, pattern: &'a Pattern, live: bool) {
        match pattern {
            Pattern::MatchValue(node) => self.expr(&node.value, live),
            Pattern::MatchSingleton(node) => {
                let value = match node.value {
                    ruff_python_ast::Singleton::None => Value::None,
                    ruff_python_ast::Singleton::True => Value::Bool(true),
                    ruff_python_ast::Singleton::False => Value::Bool(false),
                };
                self.add(fold::key(&value), live);
            }
            Pattern::MatchSequence(node) => {
                self.add(int_key(node.patterns.len() as i128), live);
                node.patterns.iter().for_each(|p| self.pattern(p, live));
            }
            Pattern::MatchMapping(node) => {
                node.keys.iter().for_each(|k| self.expr(k, live));
                node.patterns.iter().for_each(|p| self.pattern(p, live));
            }
            Pattern::MatchClass(node) => {
                self.expr(&node.cls, live);
                let names = node
                    .arguments
                    .keywords
                    .iter()
                    .map(|k| str_key(k.attr.as_str()));
                self.add(tuple_key(names), live);
                node.arguments
                    .patterns
                    .iter()
                    .for_each(|p| self.pattern(p, live));
                node.arguments
                    .keywords
                    .iter()
                    .for_each(|k| self.pattern(&k.pattern, live));
            }
            Pattern::MatchAs(node) => {
                if let Some(pattern) = &node.pattern {
                    self.pattern(pattern, live);
                }
            }
            Pattern::MatchOr(node) => node.patterns.iter().for_each(|p| self.pattern(p, live)),
            Pattern::MatchStar(_) => {}
        }
    }

    fn expr(&mut self, expr: &'a Expr, live: bool) {
        if let Some(key) = self.constant(expr) {
            self.add(key, live);
            return;
        }
        match expr {
            Expr::BoolOp(node) => node.values.iter().for_each(|v| self.expr(v, live)),
            Expr::Named(node) => self.expr(&node.value, live),
            Expr::BinOp(node) => {
                self.expr(&node.left, live);
                self.expr(&node.right, live);
            }
            Expr::UnaryOp(node) => self.expr(&node.operand, live),
            Expr::Lambda(node) => {
                if let Some(parameters) = &node.parameters {
                    self.parameters(parameters, None, live);
                }
                self.code(Code::Expr(expr), live);
            }
            Expr::If(node) => {
                self.test(&node.test, live);
                self.expr(&node.body, live);
                self.expr(&node.orelse, live);
            }
            Expr::Dict(node) => {
                let keys: Option<Vec<String>> = node
                    .items
                    .iter()
                    .map(|item| item.key.as_ref().and_then(|k| self.constant(k)))
                    .collect();
                match keys {
                    Some(keys) if keys.len() > 1 => {
                        node.items
                            .iter()
                            .for_each(|item| self.expr(&item.value, live));
                        self.add(tuple_key(keys), live);
                    }
                    _ => {
                        for item in &node.items {
                            if let Some(key) = &item.key {
                                self.expr(key, live);
                            }
                            self.expr(&item.value, live);
                        }
                    }
                }
            }
            Expr::Set(node) => self.sequence(&node.elts, true, live),
            Expr::List(node) => self.sequence(&node.elts, false, live),
            Expr::Tuple(node) => node.elts.iter().for_each(|e| self.expr(e, live)),
            Expr::ListComp(node) => self.comprehension(expr, &node.generators, live),
            Expr::SetComp(node) => self.comprehension(expr, &node.generators, live),
            Expr::DictComp(node) => self.comprehension(expr, &node.generators, live),
            Expr::Generator(node) => self.comprehension(expr, &node.generators, live),
            Expr::Await(node) => {
                self.expr(&node.value, live);
                self.add(none(), live);
            }
            Expr::YieldFrom(node) => {
                self.expr(&node.value, live);
                self.add(none(), live);
            }
            Expr::Yield(node) => match &node.value {
                Some(value) => self.expr(value, live),
                None => self.add(none(), live),
            },
            Expr::Compare(node) => {
                let (left, comparators) = node.operands.split_first().expect("a left operand");
                self.expr(left, live);
                for (op, comparator) in node.ops.iter().zip(comparators) {
                    if matches!(op, CmpOp::In | CmpOp::NotIn) {
                        self.iterable(comparator, live);
                    } else {
                        self.expr(comparator, live);
                    }
                }
            }
            Expr::Call(node) => {
                self.expr(&node.func, live);
                self.call_arguments(&node.arguments, live);
            }
            Expr::FString(node) => {
                // Adjacent literal text, across implicit concatenation, is one constant.
                let mut text = String::new();
                for part in &node.value {
                    match part {
                        FStringPartRef::Literal(literal) => text.push_str(&literal.value),
                        FStringPartRef::FString(fstring) => {
                            self.fstring_elements(&fstring.elements, &mut text, live);
                        }
                    }
                }
                self.flush(&mut text, live);
            }
            Expr::Attribute(node) => self.expr(&node.value, live),
            Expr::Subscript(node) => {
                self.expr(&node.value, live);
                self.slice(&node.slice, live);
            }
            Expr::Starred(node) => self.expr(&node.value, live),
            // A literal too big to fold.
            Expr::NumberLiteral(_) => self.add(format!("number@{}", expr.start().to_u32()), live),
            _ => {}
        }
    }

    fn fstring_elements(
        &mut self,
        elements: &'a ruff_python_ast::InterpolatedStringElements,
        text: &mut String,
        live: bool,
    ) {
        for element in elements {
            match element {
                InterpolatedStringElement::Literal(literal) => text.push_str(&literal.value),
                InterpolatedStringElement::Interpolation(field) => {
                    self.flush(text, live);
                    self.expr(&field.expression, live);
                    if let Some(spec) = &field.format_spec {
                        let mut spec_text = String::new();
                        self.fstring_elements(&spec.elements, &mut spec_text, live);
                        self.flush(&mut spec_text, live);
                    }
                }
            }
        }
    }

    fn flush(&mut self, text: &mut String, live: bool) {
        if !text.is_empty() {
            self.add(str_key(text), live);
            text.clear();
        }
    }

    /// A list or set display: more than two constants load as one.
    fn sequence(&mut self, elts: &'a [Expr], set: bool, live: bool) {
        let keys: Option<Vec<String>> = elts.iter().map(|e| self.constant(e)).collect();
        match keys {
            Some(keys) if keys.len() > 2 => {
                let key = tuple_key(keys);
                self.add(if set { format!("frozenset{key}") } else { key }, live);
            }
            _ => elts.iter().for_each(|e| self.expr(e, live)),
        }
    }

    fn comprehension(
        &mut self,
        expr: &'a Expr,
        generators: &'a [ruff_python_ast::Comprehension],
        live: bool,
    ) {
        self.code(Code::Expr(expr), live);
        if let Some(first) = generators.first() {
            self.expr(&first.iter, live);
        }
    }
}

fn code_start(code: &Code) -> TextSize {
    match code {
        Code::Expr(expr) => expr.start(),
        Code::Def(stmt) => stmt.start(),
    }
}
