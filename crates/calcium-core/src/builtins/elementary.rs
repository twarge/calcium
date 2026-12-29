use super::*;

/// Rewrites `log(a*b, base)` as a sum of logarithms, turning reciprocal
/// factors into subtractions.
pub(super) fn expand_logarithm(value: &Expr, base: &Expr) -> Option<Expr> {
    let Expr::Mul(factors) = value else {
        return None;
    };
    if factors.len() < 2 {
        return None;
    }
    let mut terms = Vec::with_capacity(factors.len());
    for factor in factors {
        // `x/y` is `x * y^-1`, whose logarithm is `-log(y, base)`.
        let (inner, sign) = match factor {
            Expr::Pow(inner, exp) if exp.as_num().map(|e| e.is_negative()).unwrap_or(false) => {
                (inner.as_ref().clone(), -1)
            }
            other => (other.clone(), 1),
        };
        let term = Expr::Call(
            "log".to_string(),
            vec![Arg::positional(inner), Arg::positional(base.clone())],
        );
        terms.push(if sign < 0 { Expr::neg(term) } else { term });
    }
    Some(simplify(&Expr::add(terms)))
}

/// Principal square root of `a + bi`, treating `i` as the ordinary symbol it
/// is everywhere else in the engine.
fn complex_sqrt(expr: &Expr) -> Option<Expr> {
    let (real, imaginary) = split_complex(expr);
    let (a, b) = (num_of(&real)?, num_of(&imaginary)?);
    if b.is_zero() {
        return None; // the real case is handled by the ordinary power rule
    }
    let magnitude = (a.to_f64().powi(2) + b.to_f64().powi(2)).sqrt();
    let re = ((magnitude + a.to_f64()) / 2.0).sqrt();
    let im = ((magnitude - a.to_f64()) / 2.0).sqrt() * if b.is_negative() { -1.0 } else { 1.0 };
    Some(simplify(&Expr::add(vec![
        float(re),
        Expr::mul(vec![float(im), Expr::var("i")]),
    ])))
}

/// A monotone-increasing function applied to an interval endpoint-wise:
/// `ln(1..e^2)` is `0..2`.
fn monotone_interval(name: &str, arg: &Expr) -> Option<Expr> {
    let Expr::Range(lo, hi) = arg else {
        return None;
    };
    let apply = |v: &Num| -> f64 {
        let x = v.to_f64();
        match name {
            "exp" => x.exp(),
            "ln" => x.ln(),
            "log2" => x.log2(),
            _ => x.log10(),
        }
    };
    let (a, b) = (apply(lo.as_num()?), apply(hi.as_num()?));
    if !a.is_finite() || !b.is_finite() {
        return None;
    }
    Some(Expr::Range(Box::new(float(a)), Box::new(float(b))))
}

pub(super) fn call_unary(name: &str, arg: &Expr) -> Option<Expr> {
    // Trigonometry accepts an angle with units and returns a plain number.
    let trig = |f: fn(f64) -> f64| radians(arg).map(|v| float(f(v.to_f64())));
    // Rounding preserves how the argument was written, so the Reference's
    // `color = round(f*0xFF)` answers in hex.
    let radix = match arg {
        // A sig-figs tag stops here: `round(2.5)` answers a plain 2, not
        // one dressed in the argument's decimal places.
        Expr::Num(_, Radix::Sig(_)) => Radix::Dec,
        Expr::Num(_, style) => *style,
        _ => Radix::Dec,
    };
    let rounded = |v: Num| Expr::Num(v, radix);
    match name {
        "sin" => trig(f64::sin),
        "cos" => trig(f64::cos),
        "tan" => trig(f64::tan),
        "sinh" => trig(f64::sinh),
        "cosh" => trig(f64::cosh),
        "tanh" => trig(f64::tanh),
        // The inverse functions return angles, so their results carry `rad`.
        "asin" => num_of(arg).map(|v| angle(Num::from_f64(v.to_f64().asin()))),
        "acos" => num_of(arg).map(|v| angle(Num::from_f64(v.to_f64().acos()))),
        "atan" => num_of(arg).map(|v| angle(Num::from_f64(v.to_f64().atan()))),
        // The monotone functions extend to an interval endpoint-wise.
        "exp" | "ln" | "log2" | "log10" if matches!(arg, Expr::Range(..)) => {
            monotone_interval(name, arg)
        }
        "exp" => num_of(arg).map(|v| float(v.to_f64().exp())),
        "ln" => num_of(arg).map(|v| float(v.to_f64().ln())),
        "log2" => num_of(arg).map(|v| float(v.to_f64().log2())),
        "log10" => num_of(arg).map(|v| float(v.to_f64().log10())),
        "sqrt" | "√" => complex_sqrt(arg).or_else(|| {
            Some(simplify(&Expr::Pow(
                Box::new(arg.clone()),
                Box::new(Expr::Num(Num::ratio(1, 2), Radix::Dec)),
            )))
        }),
        "round" => num_of(arg).map(|v| rounded(v.round())),
        "ceil" => num_of(arg).map(|v| rounded(v.ceil())),
        "floor" => num_of(arg).map(|v| rounded(v.floor())),
        "truncate" => num_of(arg).map(|v| rounded(v.truncate())),
        "sign" => num_of(arg).map(|v| Expr::Num(v.sign(), Radix::Dec)),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Complex parts
// ---------------------------------------------------------------------------

/// Splits an expression into its real and imaginary parts, treating `i` as an
/// ordinary symbol.
fn split_complex(expr: &Expr) -> (Expr, Expr) {
    let terms: Vec<Expr> = match expr {
        Expr::Add(terms) => terms.clone(),
        other => vec![other.clone()],
    };
    let mut real = Vec::new();
    let mut imaginary = Vec::new();
    for term in terms {
        let factors: Vec<Expr> = match &term {
            Expr::Mul(factors) => factors.clone(),
            other => vec![other.clone()],
        };
        let has_i = factors
            .iter()
            .any(|f| matches!(f, Expr::Var(name) if name == "i"));
        if has_i {
            let rest: Vec<Expr> = factors
                .into_iter()
                .filter(|f| !matches!(f, Expr::Var(name) if name == "i"))
                .collect();
            imaginary.push(Expr::mul(rest));
        } else {
            real.push(term);
        }
    }
    (simplify(&Expr::add(real)), simplify(&Expr::add(imaginary)))
}

pub(super) fn conjugate(expr: &Expr) -> Expr {
    let (real, imaginary) = split_complex(expr);
    if imaginary.is_zero() {
        // `conj(a)` on an unknown stays symbolic.
        if matches!(expr, Expr::Var(_)) {
            return Expr::Call("conj".to_string(), vec![Arg::positional(expr.clone())]);
        }
        return real;
    }
    simplify(&Expr::sub(real, Expr::mul(vec![imaginary, Expr::var("i")])))
}

pub(super) fn real_part(expr: &Expr) -> Expr {
    split_complex(expr).0
}

pub(super) fn imaginary_part(expr: &Expr) -> Expr {
    split_complex(expr).1
}

// ---------------------------------------------------------------------------
// Time of day
// ---------------------------------------------------------------------------

pub(super) fn time_of_day(expr: &Expr) -> Expr {
    // The argument arrives already expanded, so a time value is a multiple of
    // the base unit `s`; a bare number is taken as seconds.
    let seconds =
        num_of(expr).or_else(|| num_of(&simplify(&Expr::div(expr.clone(), Expr::var("s")))));
    let Some(seconds) = seconds else {
        return Expr::Call("tod".to_string(), vec![Arg::positional(expr.clone())]);
    };
    let day = 24 * 60 * 60;
    let mut total = seconds.to_f64().round() as i64 % day;
    if total < 0 {
        total += day;
    }
    let (hours, minutes, secs) = (total / 3600, (total % 3600) / 60, total % 60);
    let mut parts = Vec::new();
    if hours != 0 {
        parts.push(Expr::mul(vec![Expr::num(hours), Expr::var("hr")]));
    }
    if minutes != 0 {
        parts.push(Expr::mul(vec![Expr::num(minutes), Expr::var("mins")]));
    }
    if secs != 0 {
        parts.push(Expr::mul(vec![Expr::num(secs), Expr::var("s")]));
    }
    if parts.is_empty() {
        return Expr::num(0);
    }
    Expr::add(parts)
}
