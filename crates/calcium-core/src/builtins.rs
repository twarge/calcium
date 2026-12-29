//! The standard library.
//!
//! Functions come in three flavours:
//!
//! * **strict** — arguments are evaluated first (`sqrt`, `min`, `round`)
//! * **expanding** — arguments are evaluated with units expanded, so
//!   `cos(60°)` can reduce `°` to radians before computing
//! * **lazy** — arguments arrive unevaluated, because the function binds a
//!   variable of its own (`sum(x*x, x=1..5)` must not see an outer `x`)

mod calculus;
mod collections;
mod elementary;
mod matrix;
mod statistics;

use crate::ast::*;
pub use calculus::differentiate;
use calculus::{derivative, jacobian, taylor};
use collections::{Folding, body_of, filter, fold, implicit_binder, map, reduce};
use elementary::{call_unary, conjugate, expand_logarithm, imaginary_part, real_part, time_of_day};
use matrix::range_is_walkable;
pub use matrix::{abs, determinant, index, matrix_inverse, norm, solve_linear_system};
use statistics::{binomial, extreme_quantity, flatten_matrix, spread};

use crate::eval::{Ctx, Env};
use crate::lexer::Radix;
use crate::num::Num;
use crate::simplify::{matmul, simplify, transpose};

/// Functions whose arguments bind variables, and so must not be pre-evaluated.
const LAZY: &[&str] = &[
    "sum", "∑", "prod", "∏", "map", "reduce", "filter", "der", "∂", "jacobian", "taylor", "solve",
    "plot",
];

/// Functions that need their arguments in base units.
const EXPANDING: &[&str] = &[
    "sin", "cos", "tan", "sinh", "cosh", "tanh", "tod", "exp", "ln", "log", "log2", "log10",
];

/// Every name the standard library claims. Used to keep builtins out of the
/// implicit parameter list of a definition: `color = round(f*0xFF)` takes one
/// parameter, `f`, not two.
const STRICT: &[&str] = &[
    "sqrt", "√", "abs", "sign", "inv", "conj", "re", "im", "round", "ceil", "floor", "truncate",
    "min", "max", "average", "mean", "choose", "nCr", "dot", "cross", "len", "atan2", "asin",
    "acos", "atan", "color", "exp",
];

pub fn is_builtin(name: &str) -> bool {
    STRICT.contains(&name) || LAZY.contains(&name) || EXPANDING.contains(&name)
}

pub fn is_lazy(name: &str) -> bool {
    LAZY.contains(&name)
}

pub fn expands_args(name: &str) -> bool {
    EXPANDING.contains(&name)
}

fn num_of(expr: &Expr) -> Option<Num> {
    expr.as_num().cloned()
}

/// Drops a `rad` factor, so an angle written with units becomes a plain
/// number: `60°` expands to `pi*rad/3` and comes back as `1.0472`.
fn radians(expr: &Expr) -> Option<Num> {
    if let Some(value) = num_of(expr) {
        return Some(value);
    }
    let stripped = simplify(&Expr::div(expr.clone(), Expr::var("rad")));
    num_of(&stripped)
}

fn angle(value: Num) -> Expr {
    simplify(&Expr::mul(vec![
        Expr::Num(value, Radix::Dec),
        Expr::var("rad"),
    ]))
}

fn float(value: f64) -> Expr {
    Expr::Num(Num::from_f64(value), Radix::Dec)
}

fn positional(args: &[Arg]) -> Vec<Expr> {
    args.iter().map(|a| a.value.clone()).collect()
}

// ---------------------------------------------------------------------------
// Strict builtins
// ---------------------------------------------------------------------------

/// Returns `None` when the call should stay symbolic.
pub fn call(env: &Env, name: &str, args: &[Arg], ctx: &mut Ctx) -> Option<Expr> {
    let values = positional(args);
    let first = values.first();

    // Elementary functions of one real argument.
    if values.len() == 1 {
        if matches!(name, "sqrt" | "√") {
            if let Some(root) =
                env.quantity_power(&values[0], &Expr::Num(Num::ratio(1, 2), Radix::Dec))
            {
                return Some(root);
            }
        }
        if let Some(result) = call_unary(name, first.unwrap()) {
            return Some(result);
        }
    }

    match name {
        "log" if values.len() == 2 => {
            if let (Some(x), Some(base)) = (num_of(&values[0]), num_of(&values[1])) {
                return Some(float(x.to_f64().log(base.to_f64())));
            }
            // Logarithms turn products into sums, which is the identity the
            // Math example is built around:
            //   log(x*y, b) => log(x, b) + log(y, b)
            //   log(x/y, b) => log(x, b) - log(y, b)
            if let Some(expanded) = expand_logarithm(&values[0], &values[1]) {
                return Some(expanded);
            }
            // A recognizable base gets its shorthand: `log(x, 10) => log10(x)`.
            let shorthand = match &values[1] {
                Expr::Num(n, _) if n.eq_num(&Num::from_i64(10)) => Some("log10"),
                Expr::Num(n, _) if n.eq_num(&Num::from_i64(2)) => Some("log2"),
                Expr::Num(n, _) if (n.to_f64() - std::f64::consts::E).abs() < 1e-12 => Some("ln"),
                _ => None,
            }?;
            Some(Expr::Call(
                shorthand.to_string(),
                vec![Arg::positional(values[0].clone())],
            ))
        }
        // A cell of a table, in the unit of its column: one that has a unit
        // of its own keeps it, and so does what is not a number.
        crate::table::OF_UNIT if values.len() == 2 => Some(if crate::eval::is_bare(&values[0]) {
            simplify(&Expr::mul(values.clone()))
        } else {
            values[0].clone()
        }),
        "atan2" if values.len() == 2 => {
            let (y, x) = (num_of(&values[0])?, num_of(&values[1])?);
            Some(angle(Num::from_f64(y.to_f64().atan2(x.to_f64()))))
        }
        "min" | "max" if spread(&values).iter().any(|item| num_of(item).is_none()) => {
            extreme_quantity(env, name == "min", &spread(&values))
        }
        "min" | "max" => {
            let items = spread(&values);
            let mut best: Option<Num> = None;
            for item in &items {
                let value = num_of(item)?;
                best = Some(match best {
                    None => value,
                    Some(current) => {
                        let take_new = if name == "min" {
                            value.cmp_num(&current)? == std::cmp::Ordering::Less
                        } else {
                            value.cmp_num(&current)? == std::cmp::Ordering::Greater
                        };
                        if take_new { value } else { current }
                    }
                });
            }
            Some(Expr::Num(best?, Radix::Dec))
        }
        "average" | "mean" => {
            let items = spread(&values);
            if items.is_empty() {
                return None;
            }
            let total = Expr::add(items.clone());
            Some(simplify(&Expr::div(total, Expr::num(items.len() as i64))))
        }
        "choose" | "nCr" if values.len() == 2 => {
            let (n, k) = (num_of(&values[0])?.to_i64()?, num_of(&values[1])?.to_i64()?);
            // Exact while the loop is short; `choose(10^9, 5*10^8)` is a
            // number nobody can read and a loop nobody can wait for.
            if k.min(n.saturating_sub(k)) > statistics::MAX_BINOMIAL_STEPS {
                return Some(Expr::Error("choose: too large to compute".to_string()));
            }
            Some(Expr::Num(binomial(n, k), Radix::Dec))
        }
        "len" => match first? {
            Expr::Matrix(rows) => Some(if rows.len() == 1 {
                Expr::num(rows[0].len() as i64)
            } else if rows.iter().all(|r| r.len() == rows[0].len()) {
                Expr::num(rows.len() as i64)
            } else {
                Expr::Matrix(vec![
                    rows.iter().map(|r| Expr::num(r.len() as i64)).collect(),
                ])
            }),
            Expr::Str(s) => Some(Expr::num(s.chars().count() as i64)),
            Expr::Dict(entries) => Some(Expr::num(entries.len() as i64)),
            _ => None,
        },
        "dot" if values.len() == 2 => {
            let (a, b) = (flatten_matrix(&values[0])?, flatten_matrix(&values[1])?);
            if a.len() != b.len() {
                return Some(Expr::Error("dot needs equal-length vectors".to_string()));
            }
            let terms = a
                .iter()
                .zip(&b)
                .map(|(x, y)| Expr::mul(vec![x.clone(), y.clone()]))
                .collect();
            Some(simplify(&Expr::add(terms)))
        }
        "cross" if values.len() == 2 => {
            let (a, b) = (flatten_matrix(&values[0])?, flatten_matrix(&values[1])?);
            if a.len() != 3 || b.len() != 3 {
                return Some(Expr::Error("cross needs 3-vectors".to_string()));
            }
            let component = |i: usize, j: usize| {
                simplify(&Expr::sub(
                    Expr::mul(vec![a[i].clone(), b[j].clone()]),
                    Expr::mul(vec![a[j].clone(), b[i].clone()]),
                ))
            };
            Some(Expr::Matrix(vec![vec![
                component(1, 2),
                component(2, 0),
                component(0, 1),
            ]]))
        }
        "inv" => match first? {
            Expr::Matrix(rows) => Some(matrix_inverse(rows)),
            other => Some(simplify(&Expr::Pow(
                Box::new(other.clone()),
                Box::new(Expr::num(-1)),
            ))),
        },
        "conj" => Some(conjugate(first?)),
        "re" => Some(real_part(first?)),
        "im" => Some(imaginary_part(first?)),
        "color" => {
            let value = num_of(first?)?;
            Some(Expr::Num(value.round(), Radix::Hex))
        }
        "tod" => Some(time_of_day(first?)),
        "abs" => Some(abs(first?)),
        _ => {
            let _ = (env, ctx);
            None
        }
    }
}

// ---------------------------------------------------------------------------
// Lazy builtins
// ---------------------------------------------------------------------------

pub fn call_lazy(env: &Env, name: &str, args: &[Arg], ctx: &mut Ctx) -> Expr {
    match name {
        "sum" | "∑" => fold(env, args, ctx, Folding::Sum),
        "prod" | "∏" => fold(env, args, ctx, Folding::Product),
        "map" => map(env, args, ctx),
        "filter" => filter(env, args, ctx),
        "reduce" => reduce(env, args, ctx),
        "der" | "∂" => derivative(env, args, ctx),
        "jacobian" => jacobian(env, args, ctx),
        "taylor" => taylor(env, args, ctx),
        // `plot` is a display directive; the engine passes it through so a UI
        // layer can pick it up.
        "plot" => Expr::Call(
            "plot".to_string(),
            args.iter()
                .map(|a| Arg {
                    name: a.name.clone(),
                    value: a.value.clone(),
                })
                .collect(),
        ),
        // `solve(x)` isolates x from the surrounding document, so a solution
        // can be stored: `sol = solve(x coord)`.
        "solve" => match args.first().map(|a| &a.value) {
            Some(Expr::Var(target)) => crate::solve::solve_for(env, target)
                .unwrap_or_else(|| Expr::Error(format!("cannot solve for {target}"))),
            _ => Expr::Call("solve".to_string(), args.to_vec()),
        },
        _ => Expr::Call(name.to_string(), args.to_vec()),
    }
}

#[cfg(test)]
mod tests;
