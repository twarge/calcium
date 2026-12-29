use super::*;

pub(super) fn apply_directive(env: &mut Env, name: &str, value: Option<&Expr>) {
    // Directives change how bodies evaluate without touching a definition.
    env.clear_value_cache();
    let key = name.trim_start_matches('@');
    match key {
        "precision" | "p" | "prec" => {
            if let Some(n) = value
                .map(|v| env.eval(v))
                .and_then(|v| v.as_num().and_then(|n| n.to_i64()))
            {
                // Guard against `@p = 1000` asking for a thousand digits.
                env.fmt.precision = n.clamp(0, 40) as usize;
            }
        }
        "group" | "g" | "grouping" => {
            if let Some(v) = value.map(|v| env.eval(v)) {
                env.fmt.grouping = !matches!(v, Expr::Bool(false))
                    && !matches!(&v, Expr::Num(n, _) if n.is_zero());
            }
        }
        "sigfigs" | "sigfig" | "sf" => {
            env.sigfigs = match value.map(|v| env.eval(v)) {
                None => true,
                Some(v) => {
                    !matches!(v, Expr::Bool(false))
                        && !matches!(&v, Expr::Num(n, _) if n.is_zero())
                        && !matches!(&v, Expr::Var(word) if word == "off" || word == "no")
                }
            };
        }
        "unit" | "units" => {
            for name in unit_names(value) {
                env.declare_unit(&name);
            }
        }
        culture => apply_culture(&mut env.fmt, culture),
    }
}

/// The names a `@unit = burrito` directive declares: bare names, alone or
/// under a product — `@unit = burrito * taco` declares both. Anything else
/// in the value is ignored, as directives do.
pub(crate) fn unit_names(value: Option<&Expr>) -> Vec<String> {
    fn collect(expr: &Expr, out: &mut Vec<String>) {
        match expr {
            Expr::Var(name) => out.push(name.clone()),
            Expr::Mul(factors) => factors.iter().for_each(|f| collect(f, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    if let Some(value) = value {
        collect(value, &mut out);
    }
    out
}

/// `@fr-FR` and friends. Only the separators matter to the engine. Switching
/// culture also restores grouping, so `3 141,59` still groups after an earlier
/// `@group = false`.
fn apply_culture(fmt: &mut NumFormat, culture: &str) {
    fmt.grouping = true;
    let comma_decimal = matches!(
        culture.split('-').next().unwrap_or(""),
        "fr" | "de"
            | "es"
            | "it"
            | "pt"
            | "nl"
            | "ru"
            | "pl"
            | "tr"
            | "sv"
            | "da"
            | "fi"
            | "cs"
            | "id"
            | "vi"
            | "ro"
            | "uk"
            | "el"
            | "hu"
            | "nb"
            | "ca"
    );
    if comma_decimal {
        fmt.decimal_sep = ',';
        fmt.group_sep = if culture.starts_with("fr") {
            '\u{202f}' // narrow no-break space, as French convention wants
        } else {
            '.'
        };
    } else {
        fmt.decimal_sep = '.';
        fmt.group_sep = ',';
    }
}
