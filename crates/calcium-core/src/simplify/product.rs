use super::*;

// ---------------------------------------------------------------------------
// Products
// ---------------------------------------------------------------------------

pub(super) fn simplify_product(factors: &[Expr]) -> Expr {
    let mut flat = Vec::new();
    for factor in factors {
        match simplify(factor) {
            Expr::Mul(inner) => flat.extend(inner),
            other => flat.push(other),
        }
    }

    if flat.iter().any(|f| matches!(f, Expr::Range(..))) {
        if let Some(result) = interval_product(&flat) {
            return result;
        }
        // A mixed product — numbers, intervals and symbols together — folds
        // its numeric part into one interval and leaves the symbols to the
        // ordinary machinery: `30 * (1..3) * mA` is `(30..90)*mA`, and unit
        // cancellation still happens below.
        let (numeric, symbolic): (Vec<Expr>, Vec<Expr>) =
            flat.iter().cloned().partition(|f| as_interval(f).is_some());
        if numeric.len() > 1 {
            if let Some(folded) = interval_product(&numeric) {
                let mut parts = vec![folded];
                parts.extend(symbolic);
                flat = parts;
            }
        }
    }

    if flat.iter().any(|f| matches!(f, Expr::Matrix(_))) {
        return multiply_matrices(flat);
    }

    let mut coefficient = Num::one();
    let mut powers = HashMap::<Expr, Expr>::new();
    // A hex or binary literal takes part in arithmetic like any other number,
    // but its notation infects the result: `round(f*0xFF)` answers in hex.
    let mut radix = Radix::Dec;

    for factor in flat {
        match factor {
            Expr::Num(value, style) => {
                // Only true radix notation infects a product; a sig-figs
                // tag is a fact about one literal, not about arithmetic.
                if style != Radix::Dec && !matches!(style, Radix::Sig(_)) {
                    radix = style;
                }
                coefficient = coefficient.mul(&value);
            }
            Expr::Pow(base, exp) => add_power(&mut powers, *base, *exp),
            other => add_power(&mut powers, other, Expr::num(1)),
        }
    }

    if coefficient.is_zero() {
        return Expr::num(0);
    }

    // `i^n` collapses on a period of four.
    if let Some(exponent) = powers.get(&Expr::var("i")) {
        if let Some(n) = exponent.as_num().and_then(|e| e.to_i64()) {
            let (factor, remainder) = reduce_imaginary(n);
            coefficient = coefficient.mul(&factor);
            powers.remove(&Expr::var("i"));
            if remainder != 0 {
                add_power(&mut powers, Expr::var("i"), Expr::num(remainder));
            }
        }
    }

    let mut rebuilt = Vec::new();
    for (base, exponent) in ordered(powers) {
        if exponent.is_zero() {
            continue;
        }
        if exponent.is_one() {
            rebuilt.push(base);
        } else {
            rebuilt.push(Expr::Pow(Box::new(base), Box::new(exponent)));
        }
    }

    // Two or more sums: expanding is only worth it when the result collapses.
    // (See `expand_if_it_collapses`.)
    // `(2 + 3i)*(2 - 3i)` becomes the single term `13`, but `(a + 1)*(a + 2)`
    // would grow to three terms, and the Reference shows
    // `(a + 1)*(a + 2)*(a + 3)` staying factored. So we try the expansion and
    // keep it only if it is no longer than the widest factor.
    let sum_count = rebuilt.iter().filter(|f| matches!(f, Expr::Add(_))).count();
    if sum_count > 1 {
        let widest = rebuilt
            .iter()
            .map(|f| match f {
                Expr::Add(terms) => terms.len(),
                _ => 1,
            })
            .max()
            .unwrap_or(1);
        let mut factors = rebuilt.clone();
        factors.push(Expr::Num(coefficient.clone(), radix));
        if let Some(collapsed) = expand_if_it_collapses(&factors, widest) {
            return collapsed;
        }
    }

    // Exactly one sum: distribute into it. `2*(3 + x)` becomes `2x + 6`, and
    // `(2i + 1)*i` becomes `i - 2`.
    if sum_count == 1 && (rebuilt.len() > 1 || !coefficient.is_one()) {
        let i = rebuilt
            .iter()
            .position(|f| matches!(f, Expr::Add(_)))
            .unwrap();
        let Expr::Add(terms) = rebuilt.remove(i) else {
            unreachable!()
        };
        let mut multipliers = rebuilt;
        if !coefficient.is_one() {
            multipliers.push(Expr::Num(coefficient, Radix::Dec));
        }
        let distributed: Vec<Expr> = terms
            .into_iter()
            .map(|term| {
                let mut parts = multipliers.clone();
                parts.push(term);
                Expr::mul(parts)
            })
            .collect();
        return simplify_sum(&distributed);
    }

    if !coefficient.is_one() || rebuilt.is_empty() {
        rebuilt.insert(0, Expr::Num(coefficient, radix));
    }
    Expr::mul(rebuilt)
}

/// Multiplies a list of factors out, keeping the result only if it is no wider
/// than `widest` terms. That is what lets `(2 + 3i)*(2 - 3i)` collapse to `13`
/// and `(1 + i)^2` to `2i`, while `(a + 1)*(a + 2)*(a + 3)` stays factored.
pub(super) fn expand_if_it_collapses(factors: &[Expr], widest: usize) -> Option<Expr> {
    const LIMIT: usize = 64;
    let mut expanded = vec![Expr::num(1)];
    for factor in factors {
        let terms: Vec<Expr> = match factor {
            Expr::Add(terms) => terms.clone(),
            other => vec![other.clone()],
        };
        let mut next = Vec::with_capacity(expanded.len() * terms.len());
        for partial in &expanded {
            for term in &terms {
                next.push(Expr::mul(vec![partial.clone(), term.clone()]));
            }
        }
        if next.len() > LIMIT {
            return None;
        }
        expanded = next;
    }
    let collapsed = simplify_sum(&expanded);
    let width = match &collapsed {
        Expr::Add(terms) => terms.len(),
        _ => 1,
    };
    (width <= widest).then_some(collapsed)
}

fn add_power(powers: &mut HashMap<Expr, Expr>, base: Expr, exponent: Expr) {
    use std::collections::hash_map::Entry;
    match powers.entry(collected(base)) {
        Entry::Occupied(mut entry) => {
            let total = simplify(&Expr::add(vec![entry.get().clone(), exponent]));
            entry.insert(total);
        }
        Entry::Vacant(entry) => {
            entry.insert(exponent);
        }
    }
}

/// `i^n` for integer `n`, as a numeric factor times `i^remainder`.
pub(super) fn reduce_imaginary(n: i64) -> (Num, i64) {
    match n.rem_euclid(4) {
        0 => (Num::one(), 0),
        1 => (Num::one(), 1),
        2 => (Num::from_i64(-1), 0),
        _ => (Num::from_i64(-1), 1),
    }
}

fn multiply_matrices(factors: Vec<Expr>) -> Expr {
    let mut scalars = Vec::new();
    let mut matrices = Vec::new();
    for factor in factors {
        match factor {
            Expr::Matrix(rows) => matrices.push(rows),
            other => scalars.push(other),
        }
    }
    let mut acc = matrices.remove(0);
    for next in matrices {
        match matmul(&acc, &next) {
            Ok(product) => acc = product,
            Err(message) => return Expr::Error(message),
        }
    }
    if !scalars.is_empty() {
        let scale = Expr::mul(scalars);
        for row in acc.iter_mut() {
            for cell in row.iter_mut() {
                *cell = simplify(&Expr::mul(vec![cell.clone(), scale.clone()]));
            }
        }
    }
    Expr::Matrix(acc)
}

pub fn matmul(a: &[Vec<Expr>], b: &[Vec<Expr>]) -> Result<Vec<Vec<Expr>>, String> {
    if a.is_empty() || b.is_empty() {
        return Err("cannot multiply an empty matrix".to_string());
    }
    let inner = a[0].len();
    if inner != b.len() {
        return Err(format!(
            "cannot multiply a {}x{} matrix by a {}x{} one",
            a.len(),
            inner,
            b.len(),
            b[0].len()
        ));
    }
    let mut out = vec![vec![Expr::num(0); b[0].len()]; a.len()];
    for (r, out_row) in out.iter_mut().enumerate() {
        for (c, cell) in out_row.iter_mut().enumerate() {
            let terms: Vec<Expr> = (0..inner)
                .map(|k| Expr::mul(vec![a[r][k].clone(), b[k][c].clone()]))
                .collect();
            *cell = simplify(&Expr::add(terms));
        }
    }
    Ok(out)
}

pub fn transpose(rows: &[Vec<Expr>]) -> Vec<Vec<Expr>> {
    if rows.is_empty() {
        return Vec::new();
    }
    (0..rows[0].len())
        .map(|c| rows.iter().map(|row| row[c].clone()).collect())
        .collect()
}
