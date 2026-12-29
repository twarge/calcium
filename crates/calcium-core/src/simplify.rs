//! Canonicalization and algebraic simplification.
//!
//! `simplify` turns a tree into a canonical sum-of-products: numeric factors
//! folded into one coefficient, like terms collected, factors sorted. This is
//! what makes `10*(x + 0.5x)` become `15 x` and `x + 2x + 4x = 42` solvable.
//!
//! Complex numbers are *not* a separate numeric type. `i` is an ordinary
//! symbol plus the rewrite `i^2 -> -1`, which is enough to make `i*i => -1`,
//! `i^43 => -i` and `(1+2i)*i => i - 2` all fall out of the same machinery
//! that handles units.

mod interval;
mod power;
mod product;
mod sum;

use crate::ast::*;
use interval::{as_interval, interval, interval_product, interval_sum, max_num};
use power::simplify_power;
pub(crate) use power::split_root;
use product::{expand_if_it_collapses, reduce_imaginary, simplify_product};
pub use product::{matmul, transpose};
use sum::simplify_sum;
pub(crate) use sum::{split_coefficient, uncertainty_of, uncertainty_sides};

use crate::format::render;
use crate::lexer::Radix;
use crate::num::Num;
use std::collections::HashMap;

pub fn simplify(expr: &Expr) -> Expr {
    // Simplification is where runaway symbolic growth actually spends its
    // time (collecting and expanding subtrees), so it pays into the
    // same fuel budget as evaluation. Dry means give the tree back untouched:
    // unsimplified is a correct answer, and the evaluator's own fuel check
    // turns the result into an error at the next opportunity.
    if !crate::eval::spend_fuel() {
        return expr.clone();
    }
    match expr {
        Expr::Add(terms) => simplify_sum(terms),
        Expr::Mul(factors) => simplify_product(factors),
        Expr::Pow(base, exp) => simplify_power(&simplify(base), &simplify(exp)),

        Expr::Cmp(op, a, b) => simplify_compare(*op, &simplify(a), &simplify(b)),
        Expr::Not(inner) => match simplify(inner) {
            Expr::Bool(b) => Expr::Bool(!b),
            // Numeric operands give numeric results, matching `&&` and `||`:
            // `!0 => 1`, `!1 => 0`.
            Expr::Num(n, _) => Expr::num(if n.is_zero() { 1 } else { 0 }),
            // De Morgan, which the Reference calls out explicitly.
            Expr::Logic(LogicOp::And, a, b) => simplify(&Expr::Logic(
                LogicOp::Or,
                Box::new(Expr::Not(a)),
                Box::new(Expr::Not(b)),
            )),
            Expr::Logic(LogicOp::Or, a, b) => simplify(&Expr::Logic(
                LogicOp::And,
                Box::new(Expr::Not(a)),
                Box::new(Expr::Not(b)),
            )),
            Expr::Cmp(op, a, b) => Expr::Cmp(negate_cmp(op), a, b),
            Expr::Not(inner) => *inner,
            other => Expr::Not(Box::new(other)),
        },
        Expr::Logic(op, a, b) => simplify_logic(*op, &simplify(a), &simplify(b)),
        Expr::Bit(op, a, b) => simplify_bitwise(*op, &simplify(a), &simplify(b)),
        Expr::Mod(a, b) => {
            let (a, b) = (simplify(a), simplify(b));
            match (a.as_num(), b.as_num()) {
                (Some(x), Some(y)) => Expr::Num(x.modulo(y), Radix::Dec),
                _ => Expr::Mod(Box::new(a), Box::new(b)),
            }
        }

        Expr::If(cond, then_branch, else_branch) => {
            let cond = simplify(cond);
            match cond {
                Expr::Bool(true) => simplify(then_branch),
                Expr::Bool(false) => simplify(else_branch),
                Expr::Num(ref n, _) if !n.is_zero() => simplify(then_branch),
                Expr::Num(_, _) => simplify(else_branch),
                other => Expr::If(
                    Box::new(other),
                    Box::new(simplify(then_branch)),
                    Box::new(simplify(else_branch)),
                ),
            }
        }

        Expr::Abs(inner) => simplify_abs(&simplify(inner)),
        Expr::Transpose(inner) => match simplify(inner) {
            Expr::Matrix(rows) => Expr::Matrix(transpose(&rows)),
            other => Expr::Transpose(Box::new(other)),
        },
        Expr::Matrix(rows) => Expr::Matrix(
            rows.iter()
                .map(|row| row.iter().map(simplify).collect())
                .collect(),
        ),
        Expr::Range(lo, hi) => Expr::Range(Box::new(simplify(lo)), Box::new(simplify(hi))),
        Expr::PlusMinus(value, sigma) => {
            Expr::PlusMinus(Box::new(simplify(value)), Box::new(simplify(sigma)))
        }
        Expr::Norm(inner, p) => Expr::Norm(
            Box::new(simplify(inner)),
            p.as_ref().map(|p| Box::new(simplify(p))),
        ),
        Expr::Relation(a, b) => Expr::Relation(Box::new(simplify(a)), Box::new(simplify(b))),

        // Leaves and forms the simplifier does not rewrite.
        other => other.clone(),
    }
}

fn negate_cmp(op: CmpOp) -> CmpOp {
    match op {
        CmpOp::Lt => CmpOp::Ge,
        CmpOp::Ge => CmpOp::Lt,
        CmpOp::Gt => CmpOp::Le,
        CmpOp::Le => CmpOp::Gt,
        CmpOp::Eq => CmpOp::Ne,
        CmpOp::Ne => CmpOp::Eq,
    }
}

/// A term as a key to collect by. How a literal was written says nothing of
/// what it is: `g(1.5)` is the same term as `g(3/2)`.
fn collected(term: Expr) -> Expr {
    let tagged = |part: &Expr| matches!(part, Expr::Num(_, Radix::Sig(_)));
    if term.find(&tagged).is_some() {
        strip_sig(&term)
    } else {
        term
    }
}

/// Replaces every sig-figs number tag with plain decimal, recursively.
pub(crate) fn strip_sig(expr: &Expr) -> Expr {
    match expr {
        Expr::Num(value, Radix::Sig(_)) => Expr::Num(value.clone(), Radix::Dec),
        _ => expr.map_children(strip_sig),
    }
}

/// Presentation decides order only, never whether two terms are identical.
/// Break display ties deterministically, even when precision hides differences.
fn ordered<T>(map: HashMap<Expr, T>) -> Vec<(Expr, T)> {
    if map.len() <= 1 {
        return map.into_iter().collect();
    }
    let mut items: Vec<_> = map
        .into_iter()
        .map(|(expr, value)| (render(&expr), expr, value))
        .collect();
    items.sort_by(|a, b| a.0.cmp(&b.0));
    for group in items.chunk_by_mut(|a, b| a.0 == b.0) {
        if group.len() > 1 {
            group.sort_by_cached_key(|(_, expr, _)| format!("{expr:?}"));
        }
    }
    items
        .into_iter()
        .map(|(_, expr, value)| (expr, value))
        .collect()
}

// ---------------------------------------------------------------------------
// Comparison, logic, absolute value
// ---------------------------------------------------------------------------

fn simplify_compare(op: CmpOp, a: &Expr, b: &Expr) -> Expr {
    // `[1, 6; 3, 8] < [5, 2; 7, 4]` compares element by element.
    if let (Expr::Matrix(left), Expr::Matrix(right)) = (a, b) {
        if left.len() == right.len() && left.first().map(Vec::len) == right.first().map(Vec::len) {
            let compared = left
                .iter()
                .zip(right)
                .map(|(lrow, rrow)| {
                    lrow.iter()
                        .zip(rrow)
                        .map(|(x, y)| simplify_compare(op, x, y))
                        .collect()
                })
                .collect();
            return Expr::Matrix(compared);
        }
    }
    // Move a lone constant across the comparison: `a - 2 < 0` becomes `a < 2`.
    if b.is_zero() {
        if let Expr::Add(terms) = a {
            let constant: Vec<&Expr> = terms.iter().filter(|t| t.as_num().is_some()).collect();
            if constant.len() == 1 && terms.len() > 1 {
                let shift = constant[0].as_num().unwrap().neg();
                let rest: Vec<Expr> = terms
                    .iter()
                    .filter(|t| t.as_num().is_none())
                    .cloned()
                    .collect();
                return Expr::Cmp(
                    op,
                    Box::new(simplify(&Expr::add(rest))),
                    Box::new(Expr::Num(shift, Radix::Dec)),
                );
            }
        }
    }
    if let (Some(x), Some(y)) = (a.as_num(), b.as_num()) {
        if let Some(ordering) = x.cmp_num(y) {
            use std::cmp::Ordering::*;
            let truth = match op {
                CmpOp::Lt => ordering == Less,
                CmpOp::Gt => ordering == Greater,
                CmpOp::Le => ordering != Greater,
                CmpOp::Ge => ordering != Less,
                CmpOp::Eq => ordering == Equal,
                CmpOp::Ne => ordering != Equal,
            };
            return Expr::Bool(truth);
        }
    }
    // Structural equality decides the symbolic cases the numbers cannot.
    if matches!(op, CmpOp::Eq | CmpOp::Ne) && a == b {
        return Expr::Bool(op == CmpOp::Eq);
    }
    if matches!(op, CmpOp::Eq | CmpOp::Ne) {
        let difference = simplify(&Expr::sub(a.clone(), b.clone()));
        if let Some(value) = difference.as_num() {
            return Expr::Bool((op == CmpOp::Eq) == value.is_zero());
        }
    }
    Expr::Cmp(op, Box::new(a.clone()), Box::new(b.clone()))
}

/// Truthiness for the logical operators, which accept both booleans and the
/// numbers `1` and `0` (`1 && 1 => 1`, `true && false => false`).
pub fn truth_of(expr: &Expr) -> Option<bool> {
    match expr {
        Expr::Bool(b) => Some(*b),
        Expr::Num(n, _) => Some(!n.is_zero()),
        _ => None,
    }
}

fn simplify_logic(op: LogicOp, a: &Expr, b: &Expr) -> Expr {
    // `&&` and `||` return one of their operands rather than a fresh boolean.
    // That single rule explains every case in the Reference: `true && false`
    // gives `false`, `1 && 0` gives `0`, and `0b0100 || 1` gives `0b100`
    // — notation and all.
    if let (Some(x), Some(_)) = (truth_of(a), truth_of(b)) {
        let short_circuits = match op {
            LogicOp::And => !x,
            LogicOp::Or => x,
        };
        return if short_circuits { a.clone() } else { b.clone() };
    }
    match (op, truth_of(a), truth_of(b)) {
        (LogicOp::And, Some(false), _) | (LogicOp::And, _, Some(false)) => Expr::Bool(false),
        (LogicOp::Or, Some(true), _) | (LogicOp::Or, _, Some(true)) => Expr::Bool(true),
        (LogicOp::And, Some(true), _) => b.clone(),
        (LogicOp::And, _, Some(true)) => a.clone(),
        (LogicOp::Or, Some(false), _) => b.clone(),
        (LogicOp::Or, _, Some(false)) => a.clone(),
        _ => Expr::Logic(op, Box::new(a.clone()), Box::new(b.clone())),
    }
}

fn simplify_bitwise(op: BitOp, a: &Expr, b: &Expr) -> Expr {
    if let (Some(x), Some(y)) = (
        a.as_num().and_then(|n| n.to_i64()),
        b.as_num().and_then(|n| n.to_i64()),
    ) {
        // Computer numbers are 32-bit, per the Reference.
        let (x, y) = (x as u32, y as u32);
        let result = match op {
            BitOp::And => x & y,
            BitOp::Or => x | y,
        };
        let radix = match (a, b) {
            (Expr::Num(_, Radix::Bin), _) | (_, Expr::Num(_, Radix::Bin)) => Radix::Bin,
            (Expr::Num(_, Radix::Hex), _) | (_, Expr::Num(_, Radix::Hex)) => Radix::Hex,
            _ => Radix::Dec,
        };
        // A zero result prints plainly, matching `0b0101 & 0b1010 => 0`.
        let radix = if result == 0 { Radix::Dec } else { radix };
        return Expr::Num(Num::from_i64(result as i64), radix);
    }
    Expr::Bit(op, Box::new(a.clone()), Box::new(b.clone()))
}

fn simplify_abs(inner: &Expr) -> Expr {
    match inner {
        Expr::Num(value, _) => Expr::Num(value.abs(), Radix::Dec),
        // `|m|` on a square matrix is the determinant; on a vector it is the
        // 2-norm. Both are handled in eval where the builtins live.
        Expr::Matrix(_) => Expr::Abs(Box::new(inner.clone())),
        // `|-x|` is `|x|`.
        Expr::Mul(factors) => {
            let mut coefficient = Num::one();
            let mut rest = Vec::new();
            for factor in factors {
                match factor {
                    Expr::Num(value, Radix::Dec) => coefficient = coefficient.mul(value),
                    other => rest.push(other.clone()),
                }
            }
            if coefficient.is_negative() || rest.len() != factors.len() {
                let magnitude = coefficient.abs();
                let inner = Expr::mul(rest);
                let wrapped = if inner.is_one() {
                    Expr::num(1)
                } else {
                    Expr::Abs(Box::new(inner))
                };
                return simplify(&Expr::mul(vec![Expr::Num(magnitude, Radix::Dec), wrapped]));
            }
            Expr::Abs(Box::new(inner.clone()))
        }
        _ => Expr::Abs(Box::new(inner.clone())),
    }
}

#[cfg(test)]
mod tests;
