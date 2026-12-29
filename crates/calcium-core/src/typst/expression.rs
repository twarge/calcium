use super::*;

impl Renderer {
    pub(super) fn expr(&self, expr: &Expr, parent: Prec) -> String {
        let prec = precedence(expr);
        let body = self.bare(expr);
        if prec < parent {
            format!("({body})")
        } else {
            body
        }
    }

    pub(super) fn bare(&self, expr: &Expr) -> String {
        // A unit under a power — `Hz^2`, `sqrt(Hz)` — is one unit call,
        // exponent inside, wherever it stands.
        if !matches!(expr, Expr::Var(_)) {
            if let Some((name, exp)) = self.unit_atom(expr) {
                if unit_word_like(&name) {
                    return self.unit_markup(&[(name, exp)]);
                }
            }
        }
        match expr {
            Expr::Num(value, radix) => self.number(value, *radix),
            Expr::Str(s) => format!("\"{}\"", s.replace('"', "\\\"")),
            Expr::Bool(b) => format!("\"{b}\""),
            Expr::Var(name) => self.name(name),
            Expr::AiQuery => "\"#?\"".to_string(),
            Expr::Error(message) => format!("\"error: {message}\""),
            Expr::Add(terms) => self.sum(terms),
            Expr::Mul(factors) => self.product(factors),
            Expr::Pow(base, exp) if is_half(exp) => {
                format!("sqrt({})", self.expr(base, Prec::Lowest))
            }
            Expr::Pow(base, exp) if is_minus_one(exp) => {
                format!("1/{}", self.expr(base, Prec::Atom))
            }
            Expr::Pow(base, exp) => {
                format!(
                    "{}^({})",
                    self.expr(base, Prec::Atom),
                    self.expr(exp, Prec::Lowest)
                )
            }
            Expr::Call(name, args) => {
                let list: Vec<String> = args
                    .iter()
                    .map(|arg| {
                        let value = self.expr(&arg.value, Prec::Lowest);
                        match &arg.name {
                            Some(label) => format!("{} = {value}", self.name(label)),
                            None => value,
                        }
                    })
                    .collect();
                // Typst's own operators take their arguments tightly; for
                // anything else the parentheses are juxtaposed, and the
                // space keeps a subscripted symbol from swallowing them.
                let gap = if is_builtin_math(name) { "" } else { " " };
                format!("{}{gap}({})", self.function_name(name), list.join(", "))
            }
            Expr::Index(base, indices) => {
                let list: Vec<String> =
                    indices.iter().map(|i| self.expr(i, Prec::Lowest)).collect();
                format!("{}_({})", self.expr(base, Prec::Atom), list.join(", "))
            }
            Expr::Matrix(rows) => {
                let body: Vec<String> = rows
                    .iter()
                    .map(|row| {
                        row.iter()
                            .map(|cell| self.expr(cell, Prec::Lowest))
                            .collect::<Vec<_>>()
                            .join(", ")
                    })
                    .collect();
                format!("mat(delim: \"[\", {})", body.join("; "))
            }
            Expr::Dict(_) => {
                let text = crate::format::render(expr);
                format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
            }
            Expr::Range(lo, hi) => format!(
                "{} .. {}",
                self.expr(lo, Prec::Add),
                self.expr(hi, Prec::Add)
            ),
            // Out by more one way than the other: the two sides set one
            // above the other after the value.
            Expr::PlusMinus(value, sigma)
                if matches!(crate::simplify::uncertainty_sides(sigma), Some(Ok(_))) =>
            {
                let Some(Ok((over, under))) = crate::simplify::uncertainty_sides(sigma) else {
                    unreachable!("just matched");
                };
                format!(
                    "{}^(+{})_(-{})",
                    self.expr(value, Prec::Atom),
                    self.expr(&over, Prec::Add),
                    self.expr(&under, Prec::Add)
                )
            }
            Expr::PlusMinus(value, sigma) => format!(
                "{} plus.minus {}",
                self.expr(value, Prec::Add),
                self.expr(sigma, Prec::Add)
            ),
            Expr::Abs(inner) => format!("abs({})", self.expr(inner, Prec::Lowest)),
            Expr::Norm(inner, p) => match p {
                Some(p) => format!(
                    "norm({})_({})",
                    self.expr(inner, Prec::Lowest),
                    self.expr(p, Prec::Lowest)
                ),
                None => format!("norm({})", self.expr(inner, Prec::Lowest)),
            },
            Expr::Transpose(inner) => format!("{}^\"T\"", self.expr(inner, Prec::Atom)),
            Expr::Not(inner) => format!("not {}", self.expr(inner, Prec::Atom)),
            Expr::Cmp(op, a, b) => {
                let symbol = match op {
                    CmpOp::Lt => "<",
                    CmpOp::Gt => ">",
                    CmpOp::Le => "<=",
                    CmpOp::Ge => ">=",
                    CmpOp::Eq => "=",
                    CmpOp::Ne => "!=",
                };
                format!(
                    "{} {symbol} {}",
                    self.expr(a, Prec::Add),
                    self.expr(b, Prec::Add)
                )
            }
            Expr::Relation(a, b) => {
                format!("{} = {}", self.expr(a, Prec::Add), self.expr(b, Prec::Add))
            }
            Expr::Logic(op, a, b) => {
                let word = match op {
                    LogicOp::And => "and",
                    LogicOp::Or => "or",
                };
                format!(
                    "{} {word} {}",
                    self.expr(a, Prec::Add),
                    self.expr(b, Prec::Add)
                )
            }
            Expr::Bit(op, a, b) => {
                let word = match op {
                    BitOp::And => "\" & \"",
                    BitOp::Or => "\" | \"",
                };
                format!(
                    "{}{word}{}",
                    self.expr(a, Prec::Add),
                    self.expr(b, Prec::Add)
                )
            }
            Expr::Mod(a, b) => format!(
                "{}\" mod \"{}",
                self.expr(a, Prec::Mul),
                self.expr(b, Prec::Atom)
            ),
            Expr::If(cond, then_branch, else_branch) => format!(
                "cases({} & \" if \" {}, {} & \" otherwise\")",
                self.expr(then_branch, Prec::Lowest),
                self.expr(cond, Prec::Lowest),
                self.expr(else_branch, Prec::Lowest)
            ),
            Expr::Let(name, value, body) => format!(
                "{} quad \"where\" quad {} = {}",
                self.expr(body, Prec::Lowest),
                self.name(name),
                self.expr(value, Prec::Lowest)
            ),
            // The conversion target vanishes: `x in mA` typesets as plain `x`,
            // and the folded-in answer already shows the unit it asked for.
            Expr::Convert(value, _unit) => self.bare(value),
        }
    }

    pub(super) fn function_name(&self, name: &str) -> String {
        if let Some(symbol) = self.symbols.get(name) {
            return symbol.clone();
        }
        match name {
            "sqrt" | "sin" | "cos" | "tan" | "arcsin" | "arccos" | "arctan" | "ln" | "log"
            | "exp" | "min" | "max" | "abs" | "det" | "lim" | "sum" | "gcd" | "lcm" => {
                name.to_string()
            }
            "log10" => "log_(10)".to_string(),
            "log2" => "log_(2)".to_string(),
            "asin" => "arcsin".to_string(),
            "acos" => "arccos".to_string(),
            "atan" => "arctan".to_string(),
            other => self.name(other),
        }
    }

    pub(super) fn number(&self, value: &Num, radix: Radix) -> String {
        let text = match radix {
            Radix::Dec | Radix::Sig(_) => value.format(&self.fmt),
            // Radix literals are text, not magnitudes to typeset.
            _ => {
                return format!(
                    "\"{}\"",
                    crate::format::render(&Expr::Num(value.clone(), radix))
                );
            }
        };
        // Scientific notation typesets as a power of ten.
        if let Some(at) = text.find(['e', 'E']) {
            let (mantissa, exponent) = text.split_at(at);
            let exponent = &exponent[1..];
            let mantissa = if mantissa.contains(',') {
                format!("\"{mantissa}\"")
            } else {
                mantissa.to_string()
            };
            return format!("{mantissa} times 10^({exponent})");
        }
        // Group separators read as punctuation in math mode; quoting keeps
        // them inside the numeral. The sign stays outside, where it typesets
        // as a minus rather than a hyphen.
        if text.contains(',') {
            match text.strip_prefix('-') {
                Some(rest) => format!("-\"{rest}\""),
                None => format!("\"{text}\""),
            }
        } else {
            text
        }
    }

    fn sum(&self, terms: &[Expr]) -> String {
        if terms.is_empty() {
            return "0".to_string();
        }
        let mut out = String::new();
        for (i, term) in terms.iter().enumerate() {
            let (negative, magnitude) = split_sign(term);
            if i == 0 {
                if negative {
                    out.push('-');
                }
            } else {
                out.push_str(if negative { " - " } else { " + " });
            }
            out.push_str(&self.expr(&magnitude, Prec::Add));
        }
        out
    }

    fn product(&self, factors: &[Expr]) -> String {
        if factors.is_empty() {
            return "1".to_string();
        }
        if let Some(quantity) = self.try_quantity(factors) {
            return quantity;
        }
        // Split into numerator and denominator by the sign of each exponent,
        // exactly as the source formatter does.
        let mut numerator: Vec<Expr> = Vec::new();
        let mut denominator: Vec<Expr> = Vec::new();
        for factor in factors {
            match factor {
                Expr::Pow(base, exp) => match exp.as_num() {
                    Some(e) if e.is_negative() => {
                        if e.eq_num(&Num::from_i64(-1)) {
                            denominator.push((**base).clone());
                        } else {
                            denominator.push(Expr::Pow(
                                base.clone(),
                                Box::new(Expr::Num(e.neg(), Radix::Dec)),
                            ));
                        }
                    }
                    _ => numerator.push(factor.clone()),
                },
                other => numerator.push(other.clone()),
            }
        }

        let top = self.juxtapose(&numerator);
        if denominator.is_empty() {
            return top;
        }
        let bottom = self.juxtapose(&denominator);
        // Typst's `/` binds tighter than juxtaposition, so any side that is
        // not one atom needs parentheses — which Typst absorbs into the
        // drawn fraction, so wrapping costs nothing visually.
        let wrap = |text: String, factors: &[Expr]| {
            let needed = factors.len() > 1 || factors.first().is_some_and(|f| needs_wrap(f, &text));
            if needed && !fully_parenthesized(&text) {
                format!("({text})")
            } else {
                text
            }
        };
        format!("{}/{}", wrap(top, &numerator), wrap(bottom, &denominator))
    }

    /// Factors side by side, with a separator chosen by what touches: `dot`
    /// keeps two numerals apart, a thin space sets a numeral or letter off
    /// from upright text, and letters simply sit next to each other.
    fn juxtapose(&self, factors: &[Expr]) -> String {
        if factors.is_empty() {
            return "1".to_string();
        }
        let rendered: Vec<String> = factors.iter().map(|f| self.expr(f, Prec::Mul)).collect();
        let mut out = rendered[0].clone();
        for pair in rendered.windows(2) {
            let left = pair[0].chars().last().unwrap_or(' ');
            let right = pair[1].chars().next().unwrap_or(' ');
            // A factor that opens with a digit reads as part of whatever it
            // follows; an explicit dot keeps `2 E dot 1 #unit[Hz]` unambiguous.
            if right.is_ascii_digit() {
                out.push_str(" dot ");
            } else if tight_unit(&pair[1]) {
                // `45#unit[°]` — the degree sign sits against its number.
            } else if left == '"' || right == '"' || right == '#' || left == ']' {
                out.push_str(" thin ");
            } else {
                out.push(' ');
            }
            out.push_str(&pair[1]);
        }
        out
    }
}

/// Whether one pair of parentheses already encloses the whole text — a
/// second pair would survive Typst's stripping and show in print.
fn fully_parenthesized(text: &str) -> bool {
    if !text.starts_with('(') || !text.ends_with(')') {
        return false;
    }
    let mut depth = 0usize;
    for (index, c) in text.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return index == text.len() - 1;
                }
            }
            _ => {}
        }
    }
    false
}

/// Whether a lone fraction operand still needs parentheses: sums and
/// products always, and numbers only when they typeset as more than one
/// token, as a power of ten does.
fn needs_wrap(factor: &Expr, text: &str) -> bool {
    match factor {
        Expr::Convert(inner, _) => needs_wrap(inner, text),
        Expr::Add(_) | Expr::Mul(_) => true,
        Expr::Num(..) => text.contains(' '),
        // A user function typesets as symbol-next-to-parentheses, and `/`
        // would take just the parentheses; Typst's own operators hold on to
        // their arguments.
        Expr::Call(name, _) => !is_builtin_math(name),
        _ => false,
    }
}

/// Function names Typst's math mode takes as operators, arguments and all.
fn is_builtin_math(name: &str) -> bool {
    matches!(
        name,
        "sqrt"
            | "sin"
            | "cos"
            | "tan"
            | "arcsin"
            | "arccos"
            | "arctan"
            | "asin"
            | "acos"
            | "atan"
            | "ln"
            | "log"
            | "log10"
            | "log2"
            | "exp"
            | "min"
            | "max"
            | "abs"
            | "det"
            | "lim"
            | "gcd"
            | "lcm"
    )
}

fn precedence(expr: &Expr) -> Prec {
    match expr {
        Expr::Add(_) => Prec::Add,
        Expr::Mul(_) | Expr::Mod(..) => Prec::Mul,
        Expr::Cmp(..) | Expr::Relation(..) | Expr::Logic(..) | Expr::Bit(..) => Prec::Lowest,
        Expr::Range(..) | Expr::PlusMinus(..) | Expr::If(..) | Expr::Let(..) => Prec::Lowest,
        Expr::Convert(value, _) => precedence(value),
        _ => Prec::Atom,
    }
}

fn is_half(exp: &Expr) -> bool {
    exp.as_num()
        .map(|e| e.eq_num(&Num::ratio(1, 2)))
        .unwrap_or(false)
}

fn is_minus_one(exp: &Expr) -> bool {
    exp.as_num()
        .map(|e| e.eq_num(&Num::from_i64(-1)))
        .unwrap_or(false)
}

/// Splits a leading minus out of a term, returning the positive remainder.
fn split_sign(term: &Expr) -> (bool, Expr) {
    match term {
        Expr::Num(value, radix) if value.is_negative() => (true, Expr::Num(value.neg(), *radix)),
        Expr::Mul(factors) => {
            if let Some(Expr::Num(value, radix)) = factors.first() {
                if value.is_negative() {
                    let mut rest = factors.clone();
                    if value.abs().is_one() && factors.len() > 1 {
                        rest.remove(0);
                    } else {
                        rest[0] = Expr::Num(value.neg(), *radix);
                    }
                    return (true, Expr::mul(rest));
                }
            }
            (false, term.clone())
        }
        _ => (false, term.clone()),
    }
}

/// Whether a unit name survives the fancy-units body grammar: letters only
/// (µ, Ω and friends included), plus the two symbols that convention sets
/// tight against their number.
pub(super) fn unit_word_like(name: &str) -> bool {
    name == "°" || name == "%" || (!name.is_empty() && name.chars().all(|c| c.is_alphabetic()))
}

/// The two units that take no space before them: `45#unit[°]`, `37.5#unit[%]`.
pub(super) fn tight_unit(text: &str) -> bool {
    matches!(text, "#unit[°]" | "#unit[%]")
}

/// Names Typst's math mode already knows as Greek letters.
pub(super) fn is_greek(name: &str) -> bool {
    matches!(
        name,
        "alpha"
            | "beta"
            | "gamma"
            | "delta"
            | "epsilon"
            | "zeta"
            | "eta"
            | "theta"
            | "iota"
            | "kappa"
            | "lambda"
            | "mu"
            | "nu"
            | "xi"
            | "omicron"
            | "pi"
            | "rho"
            | "sigma"
            | "tau"
            | "upsilon"
            | "phi"
            | "chi"
            | "psi"
            | "omega"
            | "Gamma"
            | "Delta"
            | "Theta"
            | "Lambda"
            | "Xi"
            | "Pi"
            | "Sigma"
            | "Upsilon"
            | "Phi"
            | "Psi"
            | "Omega"
    )
}
