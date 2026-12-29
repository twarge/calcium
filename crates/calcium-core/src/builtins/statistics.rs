use super::*;

/// `min(1, 2, 3)` and `min([1, 2, 3])` mean the same thing.
/// `min`/`max` over quantities: `min(2 min, 90 s)` is `90 s`. Each item is
/// compared in base units and the winner returned as it was written.
/// `None` — the call stays symbolic — unless every item is a number times
/// units and all share one dimension; `min(2 x, 3 x)` for an unknown `x`
/// has no answer, and neither does `min(2 m, 3 s)`.
pub(super) fn extreme_quantity(env: &Env, smallest: bool, items: &[Expr]) -> Option<Expr> {
    let mut best: Option<(Num, &Expr)> = None;
    let mut dimension: Option<Expr> = None;
    for item in items {
        let expanded = env.eval_expanded(item);
        let (value, units) = crate::simplify::split_coefficient(&expanded);
        if !units.free_vars().iter().all(|name| env.is_unit_name(name)) {
            return None;
        }
        match &dimension {
            None => dimension = Some(units),
            Some(shared) if *shared == units => {}
            Some(_) => return None,
        }
        let wins = match &best {
            None => true,
            Some((current, _)) => {
                let order = value.cmp_num(current)?;
                if smallest {
                    order == std::cmp::Ordering::Less
                } else {
                    order == std::cmp::Ordering::Greater
                }
            }
        };
        if wins {
            best = Some((value, item));
        }
    }
    best.map(|(_, item)| item.clone())
}

pub(super) fn spread(values: &[Expr]) -> Vec<Expr> {
    if values.len() == 1 {
        if let Expr::Matrix(rows) = &values[0] {
            return rows.iter().flatten().cloned().collect();
        }
    }
    values.to_vec()
}

pub(super) fn flatten_matrix(expr: &Expr) -> Option<Vec<Expr>> {
    match expr {
        Expr::Matrix(rows) => Some(rows.iter().flatten().cloned().collect()),
        _ => None,
    }
}

pub(super) const MAX_BINOMIAL_STEPS: i64 = 2_000;

pub(super) fn binomial(n: i64, k: i64) -> Num {
    if k < 0 || k > n {
        return Num::zero();
    }
    let k = k.min(n - k);
    let mut result = Num::one();
    for i in 0..k {
        result = result.mul(&Num::from_i64(n - i));
        result = result.div(&Num::from_i64(i + 1));
    }
    result
}
