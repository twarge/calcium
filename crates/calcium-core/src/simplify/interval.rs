use super::*;

// ---------------------------------------------------------------------------
// Interval arithmetic
//
// The Reference uses ranges to carry measurement error: a room measured as
// `(10 - 5/100)..(10 + 5/100)` has area `99.0025..101.0025`.
// ---------------------------------------------------------------------------

/// A numeric interval, widening a plain number into a degenerate one.
pub(super) fn as_interval(expr: &Expr) -> Option<(Num, Num)> {
    match expr {
        Expr::Range(lo, hi) => Some((lo.as_num()?.clone(), hi.as_num()?.clone())),
        Expr::Num(value, _) => Some((value.clone(), value.clone())),
        _ => None,
    }
}

pub(super) fn interval(lo: Num, hi: Num) -> Expr {
    if lo.eq_num(&hi) {
        return Expr::Num(lo, Radix::Dec);
    }
    let flipped = lo.cmp_num(&hi) == Some(std::cmp::Ordering::Greater);
    let (lo, hi) = if flipped { (hi, lo) } else { (lo, hi) };
    Expr::Range(
        Box::new(Expr::Num(lo, Radix::Dec)),
        Box::new(Expr::Num(hi, Radix::Dec)),
    )
}

pub(super) fn interval_sum(terms: &[Expr]) -> Option<Expr> {
    let mut lo = Num::zero();
    let mut hi = Num::zero();
    for term in terms {
        let (a, b) = as_interval(term)?;
        lo = lo.add(&a);
        hi = hi.add(&b);
    }
    Some(interval(lo, hi))
}

pub(super) fn interval_product(factors: &[Expr]) -> Option<Expr> {
    let mut lo = Num::one();
    let mut hi = Num::one();
    for factor in factors {
        let (a, b) = as_interval(factor)?;
        // The extremes of a product live at the corners.
        let corners = [lo.mul(&a), lo.mul(&b), hi.mul(&a), hi.mul(&b)];
        lo = corners.iter().cloned().reduce(min_num)?;
        hi = corners.iter().cloned().reduce(max_num)?;
    }
    Some(interval(lo, hi))
}

fn min_num(a: Num, b: Num) -> Num {
    if a.cmp_num(&b) == Some(std::cmp::Ordering::Greater) {
        b
    } else {
        a
    }
}

pub(super) fn max_num(a: Num, b: Num) -> Num {
    if a.cmp_num(&b) == Some(std::cmp::Ordering::Less) {
        b
    } else {
        a
    }
}
