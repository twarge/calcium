use super::*;

/// The deepest `g(g(g(…)))` a symbolic `reduce` will build.
const MAX_SYMBOLIC_REDUCE: usize = 100;

/// The items an iteration argument produces.
fn items_of(expr: &Expr) -> Option<Vec<Expr>> {
    match expr {
        Expr::Range(lo, hi) => {
            let lo = num_of(lo)?.to_i64()?;
            let hi = num_of(hi)?.to_i64()?;
            if !range_is_walkable(lo, hi) {
                return None;
            }
            Some(
                if lo <= hi {
                    (lo..=hi).collect::<Vec<_>>()
                } else {
                    (hi..=lo).rev().collect::<Vec<_>>()
                }
                .into_iter()
                .map(Expr::num)
                .collect(),
            )
        }
        Expr::Matrix(rows) => Some(rows.iter().flatten().cloned().collect()),
        _ => None,
    }
}

/// Picks the variable an iteration binds when it was not named explicitly:
/// the first free variable of the body that the environment does not already
/// define. That is what lets `sum(x, data)` bind `x` while
/// `sum((age_i - mean)^2, ages)` binds `age_i` and leaves `mean` alone.
/// Builtin names are never binders, so `map(cos(n/8), 0..8)` binds `n`,
/// not `cos`.
pub(super) fn implicit_binder(env: &Env, body: &Expr) -> Option<String> {
    body.free_vars()
        .into_iter()
        .find(|name| !env.is_defined(name) && !is_builtin(name))
}

/// Resolves an iteration body: a bare name that refers to a definition is
/// replaced by its body, so `sum(sq, v=1..5)` sums `v^2`.
pub(super) fn body_of(env: &Env, expr: &Expr) -> (Expr, Option<Vec<String>>) {
    if let Expr::Var(name) = expr {
        if let Some(def) = env.get(name) {
            if !def.is_unit {
                return (def.body.clone(), Some(def.params()));
            }
        }
    }
    (expr.clone(), None)
}

/// Applies a per-item body, either as a function call or by substitution.
fn apply_item(
    env: &Env,
    source: &Expr,
    binder: &Option<String>,
    item: &Expr,
    ctx: &mut Ctx,
) -> Expr {
    // A bare name that is a builtin or a declared function is applied.
    if let Expr::Var(name) = source {
        let is_function = env
            .get(name)
            .map(|d| d.params.is_some())
            .unwrap_or_else(|| call_unary(name, &Expr::num(0)).is_some());
        if is_function {
            let mut inner = Ctx {
                expand_units: ctx.expand_units,
                ..Ctx::default()
            };
            return env.eval_in(
                &Expr::Call(name.clone(), vec![Arg::positional(item.clone())]),
                &mut inner,
            );
        }
    }
    let (body, _) = body_of(env, source);
    let mut inner = Ctx {
        locals: ctx.locals.clone(),
        active: ctx.active.clone(),
        expand_units: ctx.expand_units,
        in_prelude: ctx.in_prelude,
        depth: ctx.depth,
        calls: ctx.calls,
        pm: ctx.pm.clone(),
    };
    if let Some(binder) = binder {
        inner.locals.insert(binder.clone(), item.clone());
    }
    simplify(&env.eval_in(&body, &mut inner))
}

pub(super) enum Folding {
    Sum,
    Product,
}

pub(super) fn fold(env: &Env, args: &[Arg], ctx: &mut Ctx, kind: Folding) -> Expr {
    // `sum([1, 2, 3])` sums a matrix directly.
    if args.len() == 1 {
        let value = env.eval_in(&args[0].value, ctx);
        if let Some(items) = items_of(&value) {
            return match kind {
                Folding::Sum => simplify(&Expr::add(items)),
                Folding::Product => simplify(&Expr::mul(items)),
            };
        }
        return Expr::Call("sum".to_string(), args.to_vec());
    }
    if args.len() < 2 {
        return Expr::Call("sum".to_string(), args.to_vec());
    }

    let source = &args[0].value;
    let iteration = &args[1];
    let items_expr = env.eval_in(&iteration.value, ctx);
    let Some(items) = items_of(&items_expr) else {
        return Expr::Call("sum".to_string(), args.to_vec());
    };

    let (body, _) = body_of(env, source);
    let binder = iteration
        .name
        .clone()
        .or_else(|| implicit_binder(env, &body));

    let mapped: Vec<Expr> = items
        .iter()
        .map(|item| apply_item(env, source, &binder, item, ctx))
        .collect();
    match kind {
        Folding::Sum => simplify(&Expr::add(mapped)),
        Folding::Product => simplify(&Expr::mul(mapped)),
    }
}

pub(super) fn map(env: &Env, args: &[Arg], ctx: &mut Ctx) -> Expr {
    if args.len() < 2 {
        return Expr::Call("map".to_string(), args.to_vec());
    }
    let source = &args[0].value;
    let (body, _) = body_of(env, source);

    // Several named iterables zip together:
    // `map(10*y + x, x = [1, 2], y = [3, 4]) => [31, 42]`
    let iterations: Vec<(&Arg, Vec<Expr>)> = args[1..]
        .iter()
        .filter_map(|arg| {
            let value = env.eval_in(&arg.value, &mut ctx.clone());
            items_of(&value).map(|items| (arg, items))
        })
        .collect();
    if iterations.len() != args.len() - 1 {
        return Expr::Call("map".to_string(), args.to_vec());
    }

    let length = iterations
        .iter()
        .map(|(_, items)| items.len())
        .min()
        .unwrap_or(0);
    let mut out = Vec::with_capacity(length);
    for i in 0..length {
        if iterations.len() == 1 && iterations[0].0.name.is_none() {
            let binder = implicit_binder(env, &body);
            out.push(apply_item(env, source, &binder, &iterations[0].1[i], ctx));
            continue;
        }
        let mut inner = Ctx {
            locals: ctx.locals.clone(),
            active: ctx.active.clone(),
            expand_units: ctx.expand_units,
            in_prelude: ctx.in_prelude,
            depth: ctx.depth,
            calls: ctx.calls,
            pm: ctx.pm.clone(),
        };
        for (arg, items) in &iterations {
            let binder = arg
                .name
                .clone()
                .or_else(|| implicit_binder(env, &body))
                .unwrap_or_else(|| "x".to_string());
            inner.locals.insert(binder, items[i].clone());
        }
        out.push(simplify(&env.eval_in(&body, &mut inner)));
    }
    Expr::Matrix(vec![out])
}

pub(super) fn filter(env: &Env, args: &[Arg], ctx: &mut Ctx) -> Expr {
    if args.len() != 2 {
        return Expr::Call("filter".to_string(), args.to_vec());
    }
    let predicate = &args[0].value;
    let value = env.eval_in(&args[1].value, ctx);
    let Some(items) = items_of(&value) else {
        return Expr::Call("filter".to_string(), args.to_vec());
    };
    let binder = args[1]
        .name
        .clone()
        .or_else(|| implicit_binder(env, predicate));
    let kept: Vec<Expr> = items
        .into_iter()
        .filter(|item| {
            matches!(
                crate::simplify::truth_of(&apply_item(env, predicate, &binder, item, ctx)),
                Some(true)
            )
        })
        .collect();
    Expr::Matrix(vec![kept])
}

pub(super) fn reduce(env: &Env, args: &[Arg], ctx: &mut Ctx) -> Expr {
    if args.len() < 2 {
        return Expr::Call("reduce".to_string(), args.to_vec());
    }
    let source = &args[0].value;
    let value = env.eval_in(&args[1].value, ctx);
    let Some(items) = items_of(&value) else {
        return Expr::Call("reduce".to_string(), args.to_vec());
    };
    if items.is_empty() {
        return Expr::num(0);
    }

    let (body, params) = body_of(env, source);
    // The first two unbound names are the accumulator and the element, in
    // order of appearance: `reduce(acc + x + b, ...)` folds over `acc` and `x`
    // and leaves `b` free.
    let names: Vec<String> = params.unwrap_or_else(|| {
        body.free_vars()
            .into_iter()
            .filter(|n| !env.is_defined(n))
            .collect()
    });

    let mut iter = items.into_iter();
    let mut accumulator = match args.get(2) {
        Some(initial) => env.eval_in(&initial.value, ctx),
        None => iter.next().unwrap(),
    };

    // An undefined function name reduces symbolically: `reduce(g, [1, 2, 3])`
    // gives `g(g(1, 2), 3)`.
    // A bare name that is not a real function reduces symbolically:
    // `reduce(g, [1, 2, 3])` gives `g(g(1, 2), 3)`.
    let symbolic = matches!(source, Expr::Var(name)
        if (!env.is_defined(name) || env.is_unit_name(name)) && names.len() < 2);

    // Each item is one more level of `g(g(g(…)))`, a tree everything
    // downstream walks recursively.
    if symbolic && iter.len() > MAX_SYMBOLIC_REDUCE {
        return Expr::Error("reduce: too many items to nest".to_string());
    }
    for item in iter {
        if symbolic {
            let Expr::Var(name) = source else {
                unreachable!()
            };
            accumulator = Expr::Call(
                name.clone(),
                vec![Arg::positional(accumulator), Arg::positional(item)],
            );
            continue;
        }
        let mut inner = Ctx {
            locals: ctx.locals.clone(),
            active: ctx.active.clone(),
            expand_units: ctx.expand_units,
            in_prelude: ctx.in_prelude,
            depth: ctx.depth,
            calls: ctx.calls,
            pm: ctx.pm.clone(),
        };
        if let Some(name) = names.first() {
            inner.locals.insert(name.clone(), accumulator.clone());
        }
        if let Some(name) = names.get(1) {
            inner.locals.insert(name.clone(), item.clone());
        }
        accumulator = simplify(&env.eval_in(&body, &mut inner));
    }
    accumulator
}
