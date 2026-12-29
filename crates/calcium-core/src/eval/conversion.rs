use super::*;

type Ratio = (i64, i64);

/// Units that measure from a different zero, as `(name, degree size in K,
/// zero point in K)` — a reading `x` is `x * size + zero` kelvin.
///
/// This is the one thing the "a unit is just a definition" idea cannot reach.
/// Everything else in the prelude is a scale factor, and conversion is
/// division; an offset has nowhere to live in a product. So the sizes stay in
/// the prelude, where they belong and where they make `J/degC` equal `J/K`,
/// and only the zero points are here, applied by `in` and nowhere else.
///
/// The consequence, and it is a real one: `25 degC` is a *size* of 25 degrees
/// everywhere except under a conversion. That keeps `T2 - T1` right and makes
/// `25 degC + 25 degC` meaningless-but-defined, which is the trade most
/// practical tools make.
const AFFINE_UNITS: &[(&str, Ratio, Ratio)] = &[
    ("K", (1, 1), (0, 1)),
    ("kelvin", (1, 1), (0, 1)),
    ("kelvins", (1, 1), (0, 1)),
    ("degC", (1, 1), (27315, 100)),
    ("celsius", (1, 1), (27315, 100)),
    ("degF", (5, 9), (229835, 900)),
    ("fahrenheit", (5, 9), (229835, 900)),
    ("degR", (5, 9), (0, 1)),
    ("rankine", (5, 9), (0, 1)),
];

fn affine_unit(name: &str) -> Option<(Num, Num)> {
    AFFINE_UNITS
        .iter()
        .find(|(n, _, _)| *n == name)
        .map(|(_, size, zero)| (Num::ratio(size.0, size.1), Num::ratio(zero.0, zero.1)))
}

impl Env {
    /// `value in unit`.
    ///
    /// Both sides expand to base units so the quotient can cancel, but the
    /// *displayed* unit is the expression as the author wrote it — which is
    /// why `2 ton in sacks` answers in `sacks` and not in kilograms.
    pub(super) fn eval_convert(&self, value: &Expr, unit: &Expr, ctx: &mut Ctx) -> Expr {
        // Temperature first: between two units that measure from different
        // zeros the conversion is affine, which the division below cannot
        // express.
        if let Some(result) = self.convert_temperature(value, unit, ctx) {
            return result;
        }

        // `in hex`, `in binary`, `in base 8` change the display radix instead.
        if let Some(radix) = radix_of(unit) {
            let evaluated = self.eval_in(value, ctx);
            return match evaluated.as_num().and_then(|n| n.to_bigint()) {
                Some(_) => match &evaluated {
                    Expr::Num(v, _) => Expr::Num(v.clone(), radix),
                    _ => evaluated,
                },
                None => evaluated,
            };
        }

        let mut expanding = Ctx {
            locals: ctx.locals.clone(),
            active: ctx.active.clone(),
            expand_units: true,
            in_prelude: ctx.in_prelude,
            depth: ctx.depth,
            calls: ctx.calls,
            pm: ctx.pm.clone(),
        };
        let expanded_value = simplify(&self.eval_in(value, &mut expanding));
        let expanded_unit = simplify(&self.eval_in(unit, &mut expanding));

        if let Expr::Dict(_) = &expanded_value {
            let unit = render(unit);
            return Expr::Error(format!(
                "cannot convert a dictionary to {unit}: look up a value in it"
            ));
        }
        let quotient = simplify(&Expr::div(expanded_value.clone(), expanded_unit.clone()));

        // How the unit should be spelled in the answer. At the top level we
        // keep the author's spelling (`2 ton in sacks` answers in sacks);
        // nested inside an expansion we must hand back base units, or an outer
        // conversion sees a mix of expanded and unexpanded terms.
        let display_unit = |env: &Env, ctx: &mut Ctx| {
            if ctx.expand_units {
                expanded_unit.clone()
            } else {
                strip_unit_scale(&env.eval_in(unit, ctx), unit)
            }
        };

        // A clean conversion leaves a pure number behind.
        if quotient.as_num().is_some() {
            let unit = display_unit(self, ctx);
            return simplify(&Expr::mul(vec![quotient, unit]));
        }

        // An interval converts endpoint-wise: the quotient of a measured
        // range by the unit is a numeric range, and it takes the unit the
        // author asked for just as a number would.
        if let Expr::Range(lo, hi) = &quotient {
            if lo.as_num().is_some() && hi.as_num().is_some() {
                let unit = display_unit(self, ctx);
                return simplify(&Expr::mul(vec![quotient.clone(), unit]));
            }
        }

        // While collecting uncertainty the value carries marker symbols. A
        // quotient that is a number for every draw of those variables
        // converts like one.
        if let Some(number) = self.number_over_markers(&quotient, ctx) {
            let unit = display_unit(self, ctx);
            return simplify(&Expr::mul(vec![number, unit]));
        }

        // A dimensionless value converted to a unit just takes that unit. The
        // A basal-metabolic-rate style formula relies on this: its body divides every
        // term by its unit and then asks for the total `in kcal/day`.
        if expanded_value.as_num().is_some() && !expanded_value.is_zero() {
            let unit = display_unit(self, ctx);
            return simplify(&Expr::mul(vec![expanded_value, unit]));
        }

        // A matrix or per-element conversion: scale each cell.
        if let Expr::Matrix(rows) = &expanded_value {
            let scaled: Vec<Vec<Expr>> = rows
                .iter()
                .map(|row| {
                    row.iter()
                        .map(|cell| simplify(&Expr::div(cell.clone(), expanded_unit.clone())))
                        .collect()
                })
                .collect();
            if scaled.iter().flatten().all(|c| c.as_num().is_some()) {
                let unit = display_unit(self, ctx);
                return simplify(&Expr::mul(vec![Expr::Matrix(scaled), unit]));
            }
        }

        // Not convertible — report what is left over, which is more useful
        // than a bare "error". A marker is no name of the author's: its
        // centre is said for it.
        let expanded_value = match &ctx.pm {
            Some(pm) => {
                let centres = pm.borrow().centres(&expanded_value.free_vars());
                self.eval_with(&expanded_value, centres)
            }
            None => expanded_value,
        };
        Expr::Error(format!(
            "cannot convert {} to {}",
            render(&expanded_value),
            render(&expanded_unit)
        ))
    }
}

impl Env {
    /// `25 degC in K`, and the rest of the affine conversions.
    ///
    /// Returns `None` unless *both* sides name a temperature scale, so
    /// everything else falls through to ordinary division.
    fn convert_temperature(&self, value: &Expr, unit: &Expr, ctx: &mut Ctx) -> Option<Expr> {
        let Expr::Var(target) = unit else { return None };
        let (to_size, to_zero) = affine_unit(target)?;

        // Which scale the value is written in. Found from the expression, not
        // from its value: `0 degC` evaluates to plain `0`, because multiplying
        // a unit by zero quite reasonably discards it, and by then there is no
        // temperature left to convert.
        let from = self.temperature_scale_of(value, 0)?;
        let (from_size, from_zero) = affine_unit(&from)?;

        // The reading is then whatever the value measures in those degrees:
        // a number, or one over markers while uncertainty is collected.
        let reading = Expr::div(value.clone(), Expr::var(&from));
        let mut reading_ctx = Ctx {
            locals: ctx.locals.clone(),
            active: ctx.active.clone(),
            expand_units: ctx.expand_units || ctx.pm.is_some(),
            in_prelude: ctx.in_prelude,
            depth: ctx.depth,
            calls: ctx.calls,
            pm: ctx.pm.clone(),
        };
        let mut reading = simplify(&self.eval_in(&reading, &mut reading_ctx));
        if reading.as_num().is_none() {
            reading = self.number_over_markers(&reading, ctx)?;
        }

        // To kelvin, then back out into the target scale.
        let scale = from_size.div(&to_size);
        let shift = from_zero.sub(&to_zero).div(&to_size);
        let converted = simplify(&Expr::add(vec![
            Expr::mul(vec![reading, Expr::Num(scale, Radix::Dec)]),
            Expr::Num(shift, Radix::Dec),
        ]));
        Some(simplify(&Expr::mul(vec![converted, Expr::var(target)])))
    }

    /// The temperature scale an expression is written in, looking through names
    /// to the definitions behind them.
    fn temperature_scale_of(&self, expr: &Expr, depth: usize) -> Option<String> {
        if depth > 8 {
            return None;
        }
        match expr {
            Expr::Var(name) => {
                if affine_unit(name).is_some() {
                    return Some(name.clone());
                }
                let def = self.defs.get(name)?;
                self.temperature_scale_of(&def.body, depth + 1)
            }
            Expr::Mul(items) | Expr::Add(items) => items
                .iter()
                .find_map(|item| self.temperature_scale_of(item, depth + 1)),
            Expr::PlusMinus(value, _) => self.temperature_scale_of(value, depth + 1),
            _ => None,
        }
    }
}

/// Keeps the author's spelling of a unit for display. If evaluating the unit
/// expression produced a scaled form (because it named a document definition),
/// fall back to the literal text the author wrote.
fn strip_unit_scale(evaluated: &Expr, written: &Expr) -> Expr {
    // A numeric factor in the evaluated form means the name carried a scale
    // (`sacks = 25 kg`); the quotient has already absorbed it, so print the
    // name. Otherwise the evaluated form is a pure product of units and is
    // safe — and preferred, since a document that writes `N = kg*m/s^2`
    // expects to see `kg*m/s^2` back.
    if contains_number(evaluated) || matches!(evaluated, Expr::Error(_)) {
        written.clone()
    } else {
        evaluated.clone()
    }
}

fn contains_number(expr: &Expr) -> bool {
    match expr {
        Expr::Num(..) => true,
        Expr::Mul(items) | Expr::Add(items) => items.iter().any(contains_number),
        Expr::Pow(a, _) => contains_number(a),
        _ => false,
    }
}

/// Recognizes `in hex`, `in binary`, `in base 8` and friends.
fn radix_of(unit: &Expr) -> Option<Radix> {
    let name = match unit {
        Expr::Var(name) => name.clone(),
        Expr::Mul(factors) => {
            // `base 2` parses as `base * 2`.
            if factors.len() == 2 {
                if let (Expr::Var(word), Expr::Num(value, _)) = (&factors[0], &factors[1]) {
                    if word == "base" {
                        return match value.to_i64() {
                            Some(2) => Some(Radix::Bin),
                            Some(8) => Some(Radix::Oct),
                            Some(10) => Some(Radix::Dec),
                            Some(16) => Some(Radix::Hex),
                            _ => None,
                        };
                    }
                }
            }
            return None;
        }
        _ => return None,
    };
    match name.as_str() {
        "bin" | "binary" => Some(Radix::Bin),
        "oct" | "octal" => Some(Radix::Oct),
        "dec" | "decimal" => Some(Radix::Dec),
        "hex" | "hexadecimal" => Some(Radix::Hex),
        _ => None,
    }
}
