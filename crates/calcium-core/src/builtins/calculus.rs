use super::*;

// ---------------------------------------------------------------------------
// Calculus
// ---------------------------------------------------------------------------

pub(super) fn derivative(env: &Env, args: &[Arg], ctx: &mut Ctx) -> Expr {
    if args.is_empty() {
        return Expr::Call("der".to_string(), args.to_vec());
    }
    let (body, _) = body_of(env, &args[0].value);
    let body = {
        let mut inner = Ctx {
            expand_units: ctx.expand_units,
            ..Ctx::default()
        };
        // Expand definitions but keep the variable of differentiation free.
        env.eval_in(&body, &mut inner)
    };

    let variable = match args.get(1).map(|a| &a.value) {
        Some(Expr::Var(name)) => name.clone(),
        _ => match implicit_binder(env, &body).or_else(|| body.free_vars().into_iter().next()) {
            Some(name) => name,
            None => return Expr::num(0),
        },
    };
    let order = args
        .get(2)
        .and_then(|a| num_of(&env.eval_in(&a.value, ctx)))
        .and_then(|n| n.to_i64())
        .unwrap_or(1);

    if order > MAX_DERIVATIVE_ORDER {
        return Expr::Error(format!("der: order above {MAX_DERIVATIVE_ORDER}"));
    }
    let mut result = body;
    for _ in 0..order.max(0) {
        result = differentiate(&result, &variable);
    }
    simplify(&result)
}

/// The highest derivative `der` and `taylor` will take. The loops are
/// otherwise as long as the number typed, and each pass can grow the tree.
const MAX_DERIVATIVE_ORDER: i64 = 64;

/// Symbolic differentiation.
pub fn differentiate(expr: &Expr, variable: &str) -> Expr {
    match expr {
        Expr::Num(..) | Expr::Str(_) | Expr::Bool(_) => Expr::num(0),
        Expr::Var(name) => {
            if name == variable {
                Expr::num(1)
            } else {
                Expr::num(0)
            }
        }
        Expr::Add(terms) => simplify(&Expr::add(
            terms.iter().map(|t| differentiate(t, variable)).collect(),
        )),
        // Product rule, generalized to n factors.
        Expr::Mul(factors) => {
            let mut terms = Vec::new();
            for (i, factor) in factors.iter().enumerate() {
                let derivative = differentiate(factor, variable);
                if derivative.is_zero() {
                    continue;
                }
                let mut parts = Vec::with_capacity(factors.len());
                parts.extend_from_slice(&factors[..i]);
                parts.push(derivative);
                parts.extend_from_slice(&factors[i + 1..]);
                terms.push(Expr::mul(parts));
            }
            simplify(&Expr::add(terms))
        }
        Expr::Pow(base, exp) => {
            let base_prime = differentiate(base, variable);
            if !exp.mentions(variable) {
                // d/dx f^n = n f^(n-1) f'
                let reduced = simplify(&Expr::sub((**exp).clone(), Expr::num(1)));
                return simplify(&Expr::mul(vec![
                    (**exp).clone(),
                    Expr::Pow(base.clone(), Box::new(reduced)),
                    base_prime,
                ]));
            }
            // d/dx f^g = f^g * (g' ln f + g f'/f)
            let exp_prime = differentiate(exp, variable);
            let log_term = Expr::mul(vec![
                exp_prime,
                Expr::Call("ln".to_string(), vec![Arg::positional((**base).clone())]),
            ]);
            let ratio = Expr::mul(vec![
                (**exp).clone(),
                base_prime,
                Expr::Pow(base.clone(), Box::new(Expr::num(-1))),
            ]);
            simplify(&Expr::mul(vec![
                expr.clone(),
                Expr::add(vec![log_term, ratio]),
            ]))
        }
        // `der(3 + |a - 2|)` is piecewise, which the Reference shows as an
        // `if` expression.
        Expr::Abs(inner) => {
            let inner_prime = differentiate(inner, variable);
            simplify(&Expr::If(
                Box::new(Expr::Cmp(CmpOp::Lt, inner.clone(), Box::new(Expr::num(0)))),
                Box::new(Expr::neg(inner_prime.clone())),
                Box::new(inner_prime),
            ))
        }
        Expr::If(cond, then_branch, else_branch) => simplify(&Expr::If(
            cond.clone(),
            Box::new(differentiate(then_branch, variable)),
            Box::new(differentiate(else_branch, variable)),
        )),
        Expr::Call(name, args) if args.len() == 1 => {
            let inner = &args[0].value;
            if !inner.mentions(variable) {
                return Expr::num(0);
            }
            let inner_prime = differentiate(inner, variable);
            let outer = match name.as_str() {
                "sin" => Expr::Call("cos".to_string(), args.clone()),
                "cos" => Expr::neg(Expr::Call("sin".to_string(), args.clone())),
                "tan" => Expr::Pow(
                    Box::new(Expr::Call("cos".to_string(), args.clone())),
                    Box::new(Expr::num(-2)),
                ),
                "exp" => expr.clone(),
                "ln" => Expr::Pow(Box::new(inner.clone()), Box::new(Expr::num(-1))),
                "log10" | "log2" => Expr::mul(vec![
                    Expr::Pow(Box::new(inner.clone()), Box::new(Expr::num(-1))),
                    Expr::Pow(
                        Box::new(Expr::Call(
                            "ln".to_string(),
                            vec![Arg::positional(Expr::num(if name == "log10" {
                                10
                            } else {
                                2
                            }))],
                        )),
                        Box::new(Expr::num(-1)),
                    ),
                ]),
                "sqrt" | "√" => Expr::mul(vec![
                    Expr::Num(Num::ratio(1, 2), Radix::Dec),
                    Expr::Pow(
                        Box::new(inner.clone()),
                        Box::new(Expr::Num(Num::ratio(-1, 2), Radix::Dec)),
                    ),
                ]),
                "sinh" => Expr::Call("cosh".to_string(), args.clone()),
                "cosh" => Expr::Call("sinh".to_string(), args.clone()),
                _ => {
                    return Expr::Call(
                        "der".to_string(),
                        vec![
                            Arg::positional(expr.clone()),
                            Arg::positional(Expr::var(variable)),
                        ],
                    );
                }
            };
            simplify(&Expr::mul(vec![outer, inner_prime]))
        }
        Expr::Matrix(rows) => Expr::Matrix(
            rows.iter()
                .map(|row| row.iter().map(|c| differentiate(c, variable)).collect())
                .collect(),
        ),
        _ => {
            if expr.mentions(variable) {
                Expr::Call(
                    "der".to_string(),
                    vec![
                        Arg::positional(expr.clone()),
                        Arg::positional(Expr::var(variable)),
                    ],
                )
            } else {
                Expr::num(0)
            }
        }
    }
}

pub(super) fn jacobian(env: &Env, args: &[Arg], ctx: &mut Ctx) -> Expr {
    // Functions may be listed directly or wrapped in a matrix; trailing bare
    // variables name the differentiation variables.
    let mut functions = Vec::new();
    let mut variables = Vec::new();
    for arg in args {
        let (body, _) = body_of(env, &arg.value);
        match &body {
            Expr::Matrix(rows) => functions.extend(rows.iter().flatten().cloned()),
            Expr::Var(name) if env.get(name).is_none() && !functions.is_empty() => {
                variables.push(name.clone())
            }
            other => functions.push(other.clone()),
        }
    }
    let functions: Vec<Expr> = functions
        .iter()
        .map(|f| {
            let mut inner = Ctx {
                expand_units: ctx.expand_units,
                ..Ctx::default()
            };
            env.eval_in(f, &mut inner)
        })
        .collect();
    if variables.is_empty() {
        for function in &functions {
            for name in function.free_vars() {
                if !env.is_defined(&name) && !variables.contains(&name) {
                    variables.push(name);
                }
            }
        }
        variables.sort();
    }
    let rows: Vec<Vec<Expr>> = functions
        .iter()
        .map(|function| {
            variables
                .iter()
                .map(|variable| differentiate(function, variable))
                .collect()
        })
        .collect();
    Expr::Matrix(rows)
}

pub(super) fn taylor(env: &Env, args: &[Arg], ctx: &mut Ctx) -> Expr {
    if args.len() < 2 {
        return Expr::Call("taylor".to_string(), args.to_vec());
    }
    let (body, _) = body_of(env, &args[0].value);
    let body = {
        let mut inner = Ctx {
            expand_units: ctx.expand_units,
            ..Ctx::default()
        };
        env.eval_in(&body, &mut inner)
    };
    // The second argument is `x = point`.
    let Some(variable) = args[1].name.clone() else {
        return Expr::Call("taylor".to_string(), args.to_vec());
    };
    let point = env.eval_in(&args[1].value, ctx);
    let order = args
        .get(2)
        .and_then(|a| num_of(&env.eval_in(&a.value, ctx)))
        .and_then(|n| n.to_i64())
        .unwrap_or(1);

    if order > MAX_DERIVATIVE_ORDER {
        return Expr::Error(format!("taylor: order above {MAX_DERIVATIVE_ORDER}"));
    }
    let mut terms = Vec::new();
    let mut derivative = body;
    let mut factorial = Num::one();
    for k in 0..=order.max(0) {
        if k > 0 {
            factorial = factorial.mul(&Num::from_i64(k));
        }
        let mut inner = Ctx::default();
        inner.locals.insert(variable.clone(), point.clone());
        let value = simplify(&env.eval_in(&derivative, &mut inner));
        let shift = Expr::sub(Expr::var(&variable), point.clone());
        terms.push(simplify(&Expr::mul(vec![
            Expr::Num(Num::one().div(&factorial), Radix::Dec),
            value,
            Expr::Pow(Box::new(shift), Box::new(Expr::num(k))),
        ])));
        derivative = differentiate(&derivative, &variable);
    }
    simplify(&Expr::add(terms))
}
