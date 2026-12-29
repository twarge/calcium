use super::*;

// ---------------------------------------------------------------------------
// Powers
// ---------------------------------------------------------------------------

pub(super) fn simplify_power(base: &Expr, exp: &Expr) -> Expr {
    // `x^1.5` is one power however its exponent was arrived at.
    if let Expr::Num(value, Radix::Sig(_)) = exp {
        return simplify_power(base, &Expr::Num(value.clone(), Radix::Dec));
    }
    if exp.is_zero() {
        return Expr::num(1);
    }
    if exp.is_one() {
        return base.clone();
    }
    if let (Some(b), Some(e)) = (base.as_num(), exp.as_num()) {
        if !b.is_finite_number() && (!b.is_negative() || e.is_integer()) {
            return Expr::Num(b.pow(e), Radix::Dec);
        }
        // A negative base with a fractional exponent leaves the reals; the
        // square-root case comes back as an imaginary instead.
        if b.is_negative() && !e.is_integer() {
            if e.eq_num(&Num::ratio(1, 2)) {
                let magnitude = b.neg().pow(&Num::ratio(1, 2));
                return simplify(&Expr::mul(vec![
                    Expr::Num(magnitude, Radix::Dec),
                    Expr::var("i"),
                ]));
            }
        } else {
            return Expr::Num(b.pow(e), Radix::Dec);
        }
    }
    // `i^n` folds even when it is not inside a product.
    if matches!(base, Expr::Var(name) if name == "i") {
        if let Some(n) = exp.as_num().and_then(|e| e.to_i64()) {
            let (factor, remainder) = reduce_imaginary(n);
            let mut parts = vec![Expr::Num(factor, Radix::Dec)];
            if remainder != 0 {
                parts.push(Expr::var("i"));
            }
            return simplify(&Expr::mul(parts));
        }
    }
    if let (Expr::Range(..), Some(power)) = (base, exp.as_num()) {
        if let Some((a, b)) = as_interval(base) {
            let (lo, hi) = if a.cmp_num(&b) == Some(std::cmp::Ordering::Greater) {
                (b, a)
            } else {
                (a, b)
            };
            let crosses_zero = (lo.is_negative() || lo.is_zero()) && !hi.is_negative();
            // A reciprocal crossing zero is discontinuous. Keep it symbolic.
            if !(power.is_negative() && crosses_zero) && (!lo.is_negative() || power.is_integer()) {
                let (left, right) = (lo.pow(power), hi.pow(power));
                if crosses_zero && power.to_bigint().is_some_and(|n| !n.bit(0)) {
                    return interval(Num::zero(), max_num(left, right));
                }
                return interval(left, right);
            }
        }
    }
    if let (Expr::Add(terms), Some(power)) = (base, exp.as_num().and_then(|e| e.to_i64())) {
        if (2..=8).contains(&power) {
            if let Some(collapsed) =
                expand_if_it_collapses(&vec![base.clone(); power as usize], terms.len())
            {
                return collapsed;
            }
        }
    }
    match base {
        // Principal roots cannot in general be distributed or collapsed.
        // `split_root` takes out what can be.
        Expr::Pow(inner_base, inner_exp) if exp.as_num().is_some_and(Num::is_integer) => {
            simplify_power(
                inner_base,
                &simplify(&Expr::mul(vec![(**inner_exp).clone(), exp.clone()])),
            )
        }
        // An integer power distributes over a product so units come apart:
        // `(m/s)^2` is `m^2/s^2`.
        Expr::Mul(factors) if exp.as_num().is_some_and(Num::is_integer) => {
            let raised: Vec<Expr> = factors
                .iter()
                .map(|f| Expr::Pow(Box::new(f.clone()), Box::new(exp.clone())))
                .collect();
            simplify(&Expr::mul(raised))
        }
        _ => exp
            .as_num()
            .and_then(|power| split_root(base, power, |_| false))
            .unwrap_or_else(|| Expr::Pow(Box::new(base.clone()), Box::new(exp.clone()))),
    }
}

/// Takes out of a fractional power the factors it distributes over: those
/// that are real and never negative. `sqrt(4x)` is `2*sqrt(x)`, but
/// `sqrt(x*y)` is not `sqrt(x)*sqrt(y)` when both are negative.
///
/// Numbers, absolute values and intervals say so themselves; `positive`
/// answers for the rest, as the evaluator can for units. None when nothing
/// comes out.
pub(crate) fn split_root(
    base: &Expr,
    power: &Num,
    positive: impl Fn(&Expr) -> bool,
) -> Option<Expr> {
    let factors = match base {
        Expr::Mul(items) => items.as_slice(),
        Expr::Pow(..) => std::slice::from_ref(base),
        _ => return None,
    };
    if power.is_integer() {
        return None;
    }
    let mut number = Num::one();
    let mut out = Vec::new();
    let mut rest = Vec::new();
    for factor in factors {
        if let Some(value) = factor.as_num() {
            number = number.mul(value);
            continue;
        }
        let (inner, exponent) = match factor {
            Expr::Pow(inner, e) => (inner.as_ref(), e.as_num().cloned()),
            other => (other, Some(Num::one())),
        };
        match exponent {
            Some(e) if never_negative(inner) || positive(inner) => out.push(Expr::Pow(
                Box::new(inner.clone()),
                Box::new(Expr::Num(e.mul(power), Radix::Dec)),
            )),
            _ => rest.push(factor.clone()),
        }
    }
    // Only the square root of a negative number has a name to go by, `i`.
    if number.is_negative() && !power.eq_num(&Num::ratio(1, 2)) {
        return None;
    }
    // Beside a symbol, a number comes out only where its root is exact:
    // `sqrt(2x)` squared is then still exactly `2x`.
    let magnitude = number.abs();
    let root = magnitude.pow(power);
    if !magnitude.is_one() && (rest.is_empty() || matches!(root, Num::Rat(_))) {
        out.push(Expr::Num(root, Radix::Dec));
        number = Num::from_i64(if number.is_negative() { -1 } else { 1 });
    }
    if out.is_empty() {
        return None;
    }
    if !number.is_one() {
        rest.insert(0, Expr::Num(number, Radix::Dec));
    }
    if !rest.is_empty() {
        out.push(Expr::Pow(
            Box::new(Expr::mul(rest)),
            Box::new(Expr::Num(power.clone(), Radix::Dec)),
        ));
    }
    Some(simplify(&Expr::mul(out)))
}

fn never_negative(expr: &Expr) -> bool {
    match expr {
        Expr::Abs(_) => true,
        Expr::Range(..) => {
            as_interval(expr).is_some_and(|(lo, hi)| !lo.is_negative() && !hi.is_negative())
        }
        _ => false,
    }
}
