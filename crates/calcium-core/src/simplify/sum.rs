use super::*;

// ---------------------------------------------------------------------------
// Sums
// ---------------------------------------------------------------------------

/// Splits a term into its numeric coefficient and its symbolic remainder.
/// `-4.9 m*t^2` becomes `(-4.9, m*t^2)`.
pub(crate) fn split_coefficient(term: &Expr) -> (Num, Expr) {
    match term {
        Expr::Num(value, _) => (value.clone(), Expr::num(1)),
        Expr::Mul(factors) => {
            let mut coefficient = Num::one();
            let mut rest = Vec::new();
            for factor in factors {
                match factor {
                    Expr::Num(value, _) => coefficient = coefficient.mul(value),
                    other => rest.push(other.clone()),
                }
            }
            (coefficient, Expr::mul(rest))
        }
        other => (Num::one(), other.clone()),
    }
}

/// What is wrong with a `±[…]` that is not one side over and one under.
pub(crate) const UNEVEN_SIDES: &str =
    "an uncertainty is one size, or one over and one under: 1 ±[+0.1, -0.05]";

/// The two sides of an uncertainty that is out by more one way than the
/// other, `±[+over, -under]`, each as how far: `(0.1, 0.05)`. Either side
/// may be written first, since the signs say which is which, and either
/// may be nothing. None for a sigma that is one size, the same both ways;
/// an error for a matrix that is anything but one side over and one under.
pub(crate) fn uncertainty_sides(sigma: &Expr) -> Option<Result<(Expr, Expr), &'static str>> {
    let Expr::Matrix(rows) = sigma else {
        return None;
    };
    let [row] = rows.as_slice() else {
        return Some(Err(UNEVEN_SIDES));
    };
    let [first, second] = row.as_slice() else {
        return Some(Err(UNEVEN_SIDES));
    };
    let sign = |side: &Expr| {
        let (coefficient, _) = split_coefficient(side);
        if coefficient.is_zero() {
            0
        } else if coefficient.is_negative() {
            -1
        } else {
            1
        }
    };
    let (over, under) = match (sign(first), sign(second)) {
        (0 | 1, 0 | -1) => (first, second),
        (-1, 0 | 1) | (0, 1) => (second, first),
        _ => return Some(Err(UNEVEN_SIDES)),
    };
    Some(Ok((simplify(over), simplify(&Expr::neg(under.clone())))))
}

/// An uncertainty of `over` one way and `under` the other, each how far:
/// the row `uncertainty_sides` reads, or the one size when they are the
/// same.
pub(crate) fn uncertainty_of(over: Expr, under: Expr) -> Expr {
    if simplify(&Expr::sub(over.clone(), under.clone())).is_zero() {
        return over;
    }
    Expr::Matrix(vec![vec![over, simplify(&Expr::neg(under))]])
}

/// The notation a result should carry: any non-decimal literal in the
/// expression wins, so `0xFF + 1` answers `0x100`.
fn radix_of_terms<'a>(terms: impl Iterator<Item = &'a Expr>) -> Radix {
    for term in terms {
        let found = match term {
            // A sig-figs tag is ordinary decimal here; only true radix
            // notation infects a result.
            Expr::Num(_, Radix::Sig(_)) => Radix::Dec,
            Expr::Num(_, style) => *style,
            Expr::Mul(factors) => radix_of_terms(factors.iter()),
            _ => Radix::Dec,
        };
        if found != Radix::Dec {
            return found;
        }
    }
    Radix::Dec
}

pub(super) fn simplify_sum(terms: &[Expr]) -> Expr {
    let mut flat = Vec::new();
    for term in terms {
        match simplify(term) {
            Expr::Add(inner) => flat.extend(inner),
            other => flat.push(other),
        }
    }

    // Ranges double as intervals, so a sum of them is interval addition.
    if flat.iter().any(|t| matches!(t, Expr::Range(..))) {
        if let Some(result) = interval_sum(&flat) {
            return result;
        }
    }

    // Matrices add element-wise, and cannot be mixed into scalar collection.
    if flat.iter().any(|t| matches!(t, Expr::Matrix(_))) {
        return sum_matrices(flat);
    }

    let radix = radix_of_terms(flat.iter());
    let mut constant = Num::zero();
    let mut buckets = HashMap::<Expr, Num>::new();

    for term in flat {
        let (coefficient, rest) = split_coefficient(&term);
        if rest.is_one() {
            constant = constant.add(&coefficient);
            continue;
        }
        let total = buckets.entry(collected(rest)).or_insert_with(Num::zero);
        *total = total.add(&coefficient);
    }

    let mut out = Vec::new();
    for (rest, coefficient) in ordered(buckets) {
        if coefficient.is_zero() {
            continue;
        }
        out.push(attach_coefficient(coefficient, rest));
    }
    if !constant.is_zero() || out.is_empty() {
        out.push(Expr::Num(constant, radix));
    }
    Expr::add(out)
}

fn attach_coefficient(coefficient: Num, rest: Expr) -> Expr {
    if coefficient.is_one() {
        rest
    } else {
        Expr::mul(vec![Expr::Num(coefficient, Radix::Dec), rest])
    }
}

fn sum_matrices(terms: Vec<Expr>) -> Expr {
    let mut total: Option<Vec<Vec<Expr>>> = None;
    let mut leftovers = Vec::new();
    for term in terms {
        match term {
            Expr::Matrix(rows) => match &mut total {
                None => total = Some(rows),
                Some(acc) => {
                    if acc.len() != rows.len()
                        || acc.first().map(Vec::len) != rows.first().map(Vec::len)
                    {
                        return Expr::Error("matrix dimensions do not match".to_string());
                    }
                    for (r, row) in rows.into_iter().enumerate() {
                        for (c, cell) in row.into_iter().enumerate() {
                            acc[r][c] = simplify(&Expr::add(vec![acc[r][c].clone(), cell]));
                        }
                    }
                }
            },
            other => leftovers.push(other),
        }
    }
    let Some(mut acc) = total else {
        return Expr::add(leftovers);
    };
    // A scalar added to a matrix broadcasts element-wise.
    for leftover in leftovers {
        for row in acc.iter_mut() {
            for cell in row.iter_mut() {
                *cell = simplify(&Expr::add(vec![cell.clone(), leftover.clone()]));
            }
        }
    }
    Expr::Matrix(acc)
}
