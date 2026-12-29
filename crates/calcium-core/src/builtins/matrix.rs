use super::*;

// ---------------------------------------------------------------------------
// Absolute value, norms, indexing
// ---------------------------------------------------------------------------

pub fn abs(expr: &Expr) -> Expr {
    match expr {
        Expr::Matrix(rows) => {
            if rows.len() > 1 && rows.len() == rows[0].len() {
                // Square matrix: the determinant.
                determinant(rows)
            } else {
                // Vector: the 2-norm.
                norm(expr, None)
            }
        }
        other => simplify(&Expr::Abs(Box::new(other.clone()))),
    }
}

pub fn norm(expr: &Expr, p: Option<&Expr>) -> Expr {
    let Some(items) = flatten_matrix(expr) else {
        return simplify(&Expr::Abs(Box::new(expr.clone())));
    };
    let order = p.and_then(num_of).unwrap_or(Num::from_i64(2));
    let powered: Vec<Expr> = items
        .iter()
        .map(|item| {
            Expr::Pow(
                Box::new(Expr::Abs(Box::new(item.clone()))),
                Box::new(Expr::Num(order.clone(), Radix::Dec)),
            )
        })
        .collect();
    let total = simplify(&Expr::add(powered));
    simplify(&Expr::Pow(
        Box::new(total),
        Box::new(Expr::Num(order.div(&order).div(&order), Radix::Dec)),
    ))
}

pub fn index(base: &Expr, indices: &[Expr]) -> Expr {
    let Expr::Matrix(rows) = base else {
        return Expr::Index(Box::new(base.clone()), indices.to_vec());
    };
    match indices {
        // A single index reads in column-major order, per the Reference:
        // for `[0, 1; 2, 3]`, `mat[1]` is `2`.
        [only] => {
            if let Some(range) = as_range(only) {
                let flat = column_major(rows);
                let picked: Vec<Expr> = range
                    .iter()
                    .filter_map(|i| flat.get(*i as usize).cloned())
                    .collect();
                return Expr::Matrix(vec![picked]);
            }
            let Some(i) = num_of(only).and_then(|n| n.to_i64()) else {
                return Expr::Index(Box::new(base.clone()), indices.to_vec());
            };
            column_major(rows)
                .get(i as usize)
                .cloned()
                .unwrap_or_else(|| Expr::Error(format!("index {i} out of range")))
        }
        [row_index, column_index] => {
            let rows_wanted = as_range(row_index)
                .or_else(|| num_of(row_index).and_then(|n| n.to_i64()).map(|i| vec![i]));
            let columns_wanted = as_range(column_index).or_else(|| {
                num_of(column_index)
                    .and_then(|n| n.to_i64())
                    .map(|i| vec![i])
            });
            let (Some(rows_wanted), Some(columns_wanted)) = (rows_wanted, columns_wanted) else {
                return Expr::Index(Box::new(base.clone()), indices.to_vec());
            };
            let picked: Vec<Vec<Expr>> = rows_wanted
                .iter()
                .filter_map(|r| rows.get(*r as usize))
                .map(|row| {
                    columns_wanted
                        .iter()
                        .filter_map(|c| row.get(*c as usize).cloned())
                        .collect()
                })
                .collect();
            if picked.len() == 1 && picked[0].len() == 1 {
                picked[0][0].clone()
            } else {
                Expr::Matrix(picked)
            }
        }
        _ => Expr::Index(Box::new(base.clone()), indices.to_vec()),
    }
}

fn column_major(rows: &[Vec<Expr>]) -> Vec<Expr> {
    transpose(rows).into_iter().flatten().collect()
}

/// The longest range that is walked item by item. `1..10^10` would be
/// collected whole before any budget saw it; past this it stays symbolic.
const MAX_RANGE_ITEMS: u64 = 100_000;

pub(super) fn range_is_walkable(lo: i64, hi: i64) -> bool {
    lo.abs_diff(hi) < MAX_RANGE_ITEMS
}

fn as_range(expr: &Expr) -> Option<Vec<i64>> {
    match expr {
        Expr::Range(lo, hi) => {
            let lo = num_of(lo)?.to_i64()?;
            let hi = num_of(hi)?.to_i64()?;
            if !range_is_walkable(lo, hi) {
                return None;
            }
            Some(if lo <= hi {
                (lo..=hi).collect()
            } else {
                (hi..=lo).rev().collect()
            })
        }
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Matrices
// ---------------------------------------------------------------------------

const MAX_SYMBOLIC_DETERMINANT: usize = 6;

/// The determinant of a matrix of plain numbers, by Gaussian elimination
/// with exact arithmetic. `None` if any cell is not a bare number.
fn numeric_determinant(rows: &[Vec<Expr>]) -> Option<Num> {
    let n = rows.len();
    let mut work: Vec<Vec<Num>> = rows
        .iter()
        .map(|row| {
            row.iter()
                .map(|cell| match cell {
                    Expr::Num(value, _) => Some(value.clone()),
                    _ => None,
                })
                .collect::<Option<Vec<Num>>>()
        })
        .collect::<Option<_>>()?;
    if work.iter().any(|row| row.len() != n) {
        return None;
    }
    let mut det = Num::one();
    for col in 0..n {
        let Some(pivot) = (col..n).find(|&r| !work[r][col].is_zero()) else {
            return Some(Num::zero());
        };
        if pivot != col {
            work.swap(pivot, col);
            det = det.neg();
        }
        det = det.mul(&work[col][col]);
        let (above, below) = work.split_at_mut(col + 1);
        let pivot_row = &above[col];
        for row in below {
            if row[col].is_zero() {
                continue;
            }
            let factor = row[col].div(&pivot_row[col]);
            for (cell, pivot_cell) in row[col..].iter_mut().zip(&pivot_row[col..]) {
                *cell = cell.sub(&pivot_cell.mul(&factor));
            }
        }
    }
    Some(det)
}

pub fn determinant(rows: &[Vec<Expr>]) -> Expr {
    let n = rows.len();
    if n == 0 {
        return Expr::num(0);
    }
    if n == 1 {
        return rows[0][0].clone();
    }
    if n == 2 {
        return simplify(&Expr::sub(
            Expr::mul(vec![rows[0][0].clone(), rows[1][1].clone()]),
            Expr::mul(vec![rows[0][1].clone(), rows[1][0].clone()]),
        ));
    }
    // All plain numbers: eliminate, exactly, in cubic time.
    if let Some(value) = numeric_determinant(rows) {
        return Expr::Num(value, Radix::Dec);
    }
    // Cofactor expansion along the first row. Fine for the small matrices a
    // symbolic inverse is useful on — and factorial beyond them, where the
    // budget ran dry and a half-expanded sum came back as the answer.
    if n > MAX_SYMBOLIC_DETERMINANT {
        return Expr::Error(format!(
            "determinant: symbolic matrices larger than {MAX_SYMBOLIC_DETERMINANT}x{MAX_SYMBOLIC_DETERMINANT} are not expanded"
        ));
    }
    let mut terms = Vec::new();
    for (c, cell) in rows[0].iter().enumerate() {
        let minor: Vec<Vec<Expr>> = rows[1..]
            .iter()
            .map(|row| {
                row.iter()
                    .enumerate()
                    .filter(|(j, _)| *j != c)
                    .map(|(_, v)| v.clone())
                    .collect()
            })
            .collect();
        let sign = if c % 2 == 0 { 1 } else { -1 };
        terms.push(Expr::mul(vec![
            Expr::num(sign),
            cell.clone(),
            determinant(&minor),
        ]));
    }
    simplify(&Expr::add(terms))
}

/// Gauss-Jordan elimination. Works symbolically because every arithmetic step
/// goes through `simplify` rather than through floating point.
pub fn matrix_inverse(rows: &[Vec<Expr>]) -> Expr {
    let n = rows.len();
    if n == 0 || rows.iter().any(|row| row.len() != n) {
        return Expr::Error("only square matrices can be inverted".to_string());
    }
    let mut work: Vec<Vec<Expr>> = rows
        .iter()
        .enumerate()
        .map(|(r, row)| {
            let mut extended = row.clone();
            for c in 0..n {
                extended.push(if r == c { Expr::num(1) } else { Expr::num(0) });
            }
            extended
        })
        .collect();

    for pivot in 0..n {
        // Prefer a row whose pivot is a nonzero number; fall back to any
        // structurally nonzero entry so symbolic matrices still work.
        let chosen = (pivot..n)
            .find(|r| {
                work[*r][pivot]
                    .as_num()
                    .map(|v| !v.is_zero())
                    .unwrap_or(false)
            })
            .or_else(|| (pivot..n).find(|r| !work[*r][pivot].is_zero()));
        let Some(chosen) = chosen else {
            return Expr::Error("matrix is singular".to_string());
        };
        work.swap(pivot, chosen);

        let divisor = work[pivot][pivot].clone();
        let (before, rest) = work.split_at_mut(pivot);
        let (pivot_row, after) = rest.split_first_mut().unwrap();
        for cell in pivot_row.iter_mut() {
            *cell = simplify(&Expr::div(cell.clone(), divisor.clone()));
        }
        for row in before.iter_mut().chain(after) {
            if row[pivot].is_zero() {
                continue;
            }
            let factor = row[pivot].clone();
            for (cell, pivot_cell) in row.iter_mut().zip(pivot_row.iter()) {
                let adjustment = Expr::mul(vec![factor.clone(), pivot_cell.clone()]);
                *cell = simplify(&Expr::sub(cell.clone(), adjustment));
            }
        }
    }

    Expr::Matrix(work.into_iter().map(|row| row[n..].to_vec()).collect())
}

/// Solves `a * x = b` for the vector `x`.
pub fn solve_linear_system(a: &[Vec<Expr>], b: &[Vec<Expr>]) -> Expr {
    match matrix_inverse(a) {
        Expr::Matrix(inverse) => match matmul(&inverse, b) {
            Ok(product) => Expr::Matrix(product),
            Err(message) => Expr::Error(message),
        },
        other => other,
    }
}
