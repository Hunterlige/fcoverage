//! The constant folding of CPython 3.11 to 3.13's AST optimizer.
//!
//! Before 3.14 the compiler folds `-1`, `1 + 1`, `(1,)` and `'ab'[0]` into
//! constants before it compiles a test, so a jump on them folds as well. 3.14
//! moved that folding after code generation, where jumps no longer see it.

use ruff_python_ast::{Expr, FStringPartRef, Number, Operator, UnaryOp};

use crate::python::PythonVersion;

// Python/ast_opt.c refuses to build constants past these sizes.
const MAX_INT_SIZE: u32 = 128;
const MAX_COLLECTION_SIZE: usize = 256;
const MAX_STR_SIZE: usize = 4096;

#[derive(Clone)]
pub enum Value {
    None,
    Ellipsis,
    Bool(bool),
    Int(i128),
    Float(f64),
    Complex(f64, f64),
    Str(String),
    Bytes(Vec<u8>),
    Tuple(Vec<Value>),
}

/// `bool(expr)` when the optimizer folds `expr` into a constant.
pub fn truthiness(expr: &Expr, version: PythonVersion) -> Option<bool> {
    fold(expr, version).map(|value| truthy(&value))
}

fn truthy(value: &Value) -> bool {
    match value {
        Value::None => false,
        Value::Ellipsis => true,
        Value::Bool(value) => *value,
        Value::Int(int) => *int != 0,
        Value::Float(float) => *float != 0.0,
        Value::Complex(real, imag) => *real != 0.0 || *imag != 0.0,
        Value::Str(text) => !text.is_empty(),
        Value::Bytes(bytes) => !bytes.is_empty(),
        Value::Tuple(items) => !items.is_empty(),
    }
}

/// The code object constant's identity, as `_PyCode_ConstantKey` tells them
/// apart: `1`, `1.0` and `True` are three constants, and so are `0.0` and `-0.0`.
pub fn key(value: &Value) -> String {
    match value {
        Value::None => "None".to_string(),
        Value::Ellipsis => "...".to_string(),
        Value::Bool(value) => format!("b{value}"),
        Value::Int(int) => format!("i{int}"),
        Value::Float(float) => format!("f{}", float.to_bits()),
        Value::Complex(real, imag) => format!("c{},{}", real.to_bits(), imag.to_bits()),
        Value::Str(text) => format!("s{text}"),
        Value::Bytes(bytes) => format!("y{bytes:?}"),
        Value::Tuple(items) => {
            let items: Vec<String> = items.iter().map(key).collect();
            format!("t({})", items.join("\u{0}"))
        }
    }
}

/// The constant the optimizer folds `expr` into, if any.
pub fn fold(expr: &Expr, version: PythonVersion) -> Option<Value> {
    Some(match expr {
        Expr::NoneLiteral(_) => Value::None,
        Expr::EllipsisLiteral(_) => Value::Ellipsis,
        Expr::BooleanLiteral(literal) => Value::Bool(literal.value),
        Expr::NumberLiteral(number) => match &number.value {
            Number::Int(int) => Value::Int(int.as_u64()?.into()),
            Number::Float(float) => Value::Float(*float),
            Number::Complex { real, imag } => Value::Complex(*real, *imag),
        },
        Expr::StringLiteral(string) => Value::Str(string.value.to_str().to_string()),
        Expr::BytesLiteral(bytes) => Value::Bytes(bytes.value.bytes().collect()),
        // Before 3.13 an f-string without replacement fields is a constant
        // only when it holds some text.
        Expr::FString(fstring) if version < PythonVersion::PY313 => {
            let mut text = String::new();
            for part in &fstring.value {
                match part {
                    FStringPartRef::Literal(literal) => text.push_str(&literal.value),
                    FStringPartRef::FString(fstring) => {
                        for element in &fstring.elements {
                            text.push_str(&element.as_literal()?.value);
                        }
                    }
                }
            }
            if text.is_empty() {
                return None;
            }
            Value::Str(text)
        }
        Expr::Tuple(tuple) => Value::Tuple(
            tuple
                .elts
                .iter()
                .map(|elt| fold(elt, version))
                .collect::<Option<_>>()?,
        ),
        Expr::UnaryOp(unary) => {
            let operand = fold(&unary.operand, version)?;
            match (unary.op, as_int(operand)) {
                (UnaryOp::Not, operand) => Value::Bool(!truthy(&operand)),
                (UnaryOp::USub, Value::Int(int)) => Value::Int(int.checked_neg()?),
                (UnaryOp::USub, Value::Float(float)) => Value::Float(-float),
                (UnaryOp::USub, Value::Complex(real, imag)) => Value::Complex(-real, -imag),
                (UnaryOp::UAdd, value @ (Value::Int(_) | Value::Float(_) | Value::Complex(..))) => {
                    value
                }
                (UnaryOp::Invert, Value::Int(int)) => Value::Int(!int),
                _ => return None,
            }
        }
        Expr::BinOp(binop) => binary(
            binop.op,
            as_int(fold(&binop.left, version)?),
            as_int(fold(&binop.right, version)?),
        )?,
        Expr::Subscript(subscript) => {
            let Value::Int(index) = as_int(fold(&subscript.slice, version)?) else {
                return None;
            };
            match fold(&subscript.value, version)? {
                Value::Tuple(items) => items[position(index, items.len())?].clone(),
                Value::Str(text) => {
                    let chars: Vec<char> = text.chars().collect();
                    Value::Str(chars[position(index, chars.len())?].to_string())
                }
                Value::Bytes(bytes) => Value::Int(bytes[position(index, bytes.len())?].into()),
                _ => return None,
            }
        }
        _ => return None,
    })
}

/// `bool` is an `int` subclass: arithmetic treats `True` as `1`.
fn as_int(value: Value) -> Value {
    match value {
        Value::Bool(value) => Value::Int(value.into()),
        value => value,
    }
}

fn position(index: i128, len: usize) -> Option<usize> {
    let len = len as i128;
    let index = if index < 0 { index + len } else { index };
    (0..len).contains(&index).then_some(index as usize)
}

fn bits(int: i128) -> u32 {
    128 - int.unsigned_abs().leading_zeros()
}

fn binary(op: Operator, left: Value, right: Value) -> Option<Value> {
    use Value::{Bytes, Float, Int, Str, Tuple};
    Some(match (op, left, right) {
        (Operator::Add, Str(a), Str(b)) => Str(a + &b),
        (Operator::Add, Bytes(a), Bytes(b)) => Bytes([a, b].concat()),
        (Operator::Add, Tuple(a), Tuple(b)) => Tuple([a, b].concat()),
        (Operator::Mult, Str(text), Int(n)) | (Operator::Mult, Int(n), Str(text)) => {
            Str(text.repeat(repeat(n, text.len(), MAX_STR_SIZE)?))
        }
        (Operator::Mult, Bytes(bytes), Int(n)) | (Operator::Mult, Int(n), Bytes(bytes)) => {
            Bytes(bytes.repeat(repeat(n, bytes.len(), MAX_STR_SIZE)?))
        }
        (Operator::Mult, Tuple(items), Int(n)) | (Operator::Mult, Int(n), Tuple(items)) => {
            let n = repeat(n, items.len(), MAX_COLLECTION_SIZE)?;
            Tuple(
                items
                    .iter()
                    .cloned()
                    .cycle()
                    .take(items.len() * n)
                    .collect(),
            )
        }
        (op, Int(a), Int(b)) => integer(op, a, b)?,
        (op, a, b) => Float(float(op, as_float(&a)?, as_float(&b)?)?),
    })
}

/// How many times `seq * n` repeats a sequence of `len` items, if the result fits.
fn repeat(n: i128, len: usize, limit: usize) -> Option<usize> {
    let n = n.max(0) as usize;
    (len == 0 || n <= limit / len).then_some(n)
}

fn integer(op: Operator, a: i128, b: i128) -> Option<Value> {
    Some(Value::Int(match op {
        Operator::Add => a.checked_add(b)?,
        Operator::Sub => a.checked_sub(b)?,
        Operator::Mult => {
            if a != 0 && b != 0 && bits(a) + bits(b) > MAX_INT_SIZE {
                return None;
            }
            a.checked_mul(b)?
        }
        Operator::FloorDiv | Operator::Mod if b == 0 => return None,
        Operator::FloorDiv => floor_div(a, b),
        Operator::Mod => a - b * floor_div(a, b),
        Operator::Div => return Some(Value::Float(float(op, a as f64, b as f64)?)),
        Operator::Pow if b < 0 => return Some(Value::Float(float(op, a as f64, b as f64)?)),
        Operator::Pow => {
            if a != 0 && u128::from(bits(a)) * b as u128 > u128::from(MAX_INT_SIZE) {
                return None;
            }
            a.checked_pow(u32::try_from(b).ok()?)?
        }
        Operator::LShift => {
            if b < 0 || (a != 0 && (b > i128::from(MAX_INT_SIZE) || bits(a) as i128 > 128 - b)) {
                return None;
            }
            a.checked_shl(b as u32)?
        }
        Operator::RShift => {
            if b < 0 {
                return None;
            }
            a >> b.min(127)
        }
        Operator::BitAnd => a & b,
        Operator::BitOr => a | b,
        Operator::BitXor => a ^ b,
        Operator::MatMult => return None,
    }))
}

fn floor_div(a: i128, b: i128) -> i128 {
    let quotient = a / b;
    if (a % b != 0) && ((a < 0) != (b < 0)) {
        quotient - 1
    } else {
        quotient
    }
}

fn as_float(value: &Value) -> Option<f64> {
    match value {
        Value::Int(int) => Some(*int as f64),
        Value::Float(float) => Some(*float),
        _ => None,
    }
}

fn float(op: Operator, a: f64, b: f64) -> Option<f64> {
    Some(match op {
        Operator::Add => a + b,
        Operator::Sub => a - b,
        Operator::Mult => a * b,
        Operator::Div if b != 0.0 => a / b,
        Operator::FloorDiv if b != 0.0 => (a / b).floor(),
        Operator::Mod if b != 0.0 => {
            let rem = a % b;
            if rem != 0.0 && (rem < 0.0) != (b < 0.0) {
                rem + b
            } else {
                rem
            }
        }
        Operator::Pow if !(a == 0.0 && b < 0.0) => a.powf(b),
        _ => return None,
    })
}
