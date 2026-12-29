use super::*;

// ---------------------------------------------------------------------------
// Powers
// ---------------------------------------------------------------------------

pub(super) fn simplify_power(base: &Expr, exp: &Expr) -> Expr {
    if exp.is_zero() {
        return Expr::num(1);
    }
    if exp.is_one() {
        return base.clone();
    }
    if let (Some(b), Some(e)) = (base.as_num(), exp.as_num()) {
        if !b.is_finite_number() {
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
        _ => Expr::Pow(Box::new(base.clone()), Box::new(exp.clone())),
    }
}
