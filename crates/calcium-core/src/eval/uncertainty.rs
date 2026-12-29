use super::*;

/// The `±` occurrences met while collecting: each becomes one independent
/// random variable, keyed by where it appeared, so a definition expanded
/// twice contributes one variable rather than two uncorrelated copies.
#[derive(Debug, Default)]
pub struct PmState {
    pub table: Vec<PmSource>,
    /// (owning definition, source form) -> marker index.
    keys: HashMap<(String, Expr), usize>,
}

/// One source of uncertainty, already evaluated.
#[derive(Clone, Debug)]
pub struct PmSource {
    pub centre: Expr,
    /// How far out it may be: one size, or the row of two that
    /// `±[+over, -under]` is.
    pub sigma: Expr,
    /// How the marker stands for it.
    pub(super) stands: Stands,
    /// Implied by a literal's significant figures rather than written `±`.
    /// A result whose uncertainty is entirely implied displays as a plain
    /// number rounded to its significant digits, not as `a ± b`.
    pub implied: bool,
}

/// How a marker stands for a measurement. A marker is a number, so the unit
/// is beside it, where a conversion can cancel it.
#[derive(Clone, Debug)]
pub(super) enum Stands {
    /// For all of it: a number, or something a unit cannot be taken from.
    Whole,
    /// Times this unit, which both parts are written in: `20 mm ± 0.1 mm`.
    Of(Expr),
    /// Times this unit and beside the value, for how far that is off. The
    /// value is in units of its own: `1 inch ± 0.1 mm`.
    Off(Expr),
}

impl PmState {
    /// The centres of those of `names` that are markers.
    pub(super) fn centres(&self, names: &[String]) -> HashMap<String, Expr> {
        let centre = |name: &String| {
            let index: usize = name.strip_prefix('±')?.parse().ok()?;
            Some((name.clone(), self.table.get(index)?.centre.clone()))
        };
        names.iter().filter_map(centre).collect()
    }

    /// Registers one occurrence, or finds the marker it already has.
    pub(super) fn intern(&mut self, key: (String, Expr), source: PmSource) -> usize {
        match self.keys.get(&key) {
            Some(&index) => index,
            None => {
                let index = self.table.len();
                self.table.push(source);
                self.keys.insert(key, index);
                index
            }
        }
    }
}

/// Internal marker symbols carry the one character no user name can start
/// with, since the lexer reads `±` as an operator.
pub(super) fn marker_name(index: usize) -> String {
    format!("±{index}")
}

pub(super) fn is_marker(name: &str) -> bool {
    name.starts_with('±')
}

/// Whether a value is numbers and nothing else, which a unit can be put to: a
/// marker stands for a number.
pub(crate) fn is_bare(value: &Expr) -> bool {
    match value {
        Expr::Num(..) => true,
        Expr::Var(name) => is_marker(name),
        Expr::Add(items) | Expr::Mul(items) => items.iter().all(is_bare),
        Expr::Matrix(rows) => rows.iter().flatten().all(is_bare),
        Expr::Pow(a, b) | Expr::PlusMinus(a, b) | Expr::Range(a, b) => is_bare(a) && is_bare(b),
        _ => false,
    }
}

/// While uncertainty is collected, makes an entry of a dictionary the owner of
/// the `±` in it: two rows both out by `± 0.08` are out by it separately, and
/// one cell looked up twice is one measurement. True when `ctx.active` has a
/// name more to pop.
pub(super) fn own_entry(key: &str, ctx: &mut Ctx) -> bool {
    if ctx.pm.is_none() {
        return false;
    }
    let owner = ctx.active.last().map_or("", |name| name);
    let owner = format!("{owner}\u{1}{key}");
    ctx.active.push(owner);
    true
}

/// A value cut off at its uncertainty's leading digit: 6.2199 with sigma
/// 0.17 rounds to 6.2. Requires both to be quantities of the same thing.
fn round_to_sigma(centre: &Expr, sigma: &Expr) -> Option<Expr> {
    let (v, v_rest) = crate::simplify::split_coefficient(centre);
    let (s, s_rest) = crate::simplify::split_coefficient(sigma);
    if v_rest != s_rest {
        return None;
    }
    let width = s.to_f64();
    if !width.is_finite() || width <= 0.0 {
        return None;
    }
    // The last meaningful place is the one whose half-ULP the uncertainty
    // amounts to: sigma 0.05 marks the tenths as the final digit, which is
    // exactly the classic sig-figs answer.
    let place = (2.0 * width).abs().log10().floor() as i32;
    let quantum = 10f64.powi(place);
    let rounded = Num::from_f64((v.to_f64() / quantum).round() * quantum);
    let style = if place < 0 {
        Radix::Sig(-place)
    } else {
        Radix::Dec
    };
    // Assembled by hand, not simplified: the simplifier treats the sig-figs
    // tag as arithmetic-inert and would strip the trailing zeros this
    // rounding exists to show.
    let number = Expr::Num(rounded, style);
    if v_rest.is_one() {
        return Some(number);
    }
    Some(Expr::mul(vec![number, v_rest]))
}

/// Whether a source of uncertainty appears anywhere in the expression: a
/// `±` always counts, and with sig-figs on, so does a decimal-pointed
/// literal.
fn mentions_uncertain(expr: &Expr, sigfigs: bool) -> bool {
    expr.find(&|node| {
        matches!(node, Expr::PlusMinus(..))
            || (sigfigs && matches!(node, Expr::Num(_, Radix::Sig(_))))
    })
    .is_some()
}

impl Env {
    /// First-order Gaussian error propagation for a top-level `=>`.
    ///
    /// Returns None when nothing reachable carries a `±`, so the caller
    /// keeps its ordinary path. Otherwise: every `±` occurrence becomes an
    /// independent random variable, the expression is evaluated symbolically
    /// over those variables — correlations through shared definitions
    /// survive, so `m - m` is exactly 0 — and the result is
    /// centre ± sqrt(sum of (∂f/∂xᵢ · σᵢ)²), the partials taken
    /// symbolically and evaluated at the centres.
    ///
    /// A source out by more one way than the other, `±[+over, -under]`,
    /// gives each side of the result its own sum: what a source is over by
    /// goes to the side the result moves to when the source rises — over
    /// where the partial is positive, under where it is negative.
    pub fn eval_uncertain(&self, expr: &Expr) -> Option<Expr> {
        if !self.reaches_pm(expr) {
            return None;
        }
        let state = std::rc::Rc::new(std::cell::RefCell::new(PmState::default()));
        let mut collect = Ctx {
            pm: Some(state.clone()),
            ..Ctx::default()
        };
        let symbolic = simplify(&self.eval_in(expr, &mut collect));
        let table: Vec<PmSource> = state.borrow().table.clone();
        if table.is_empty() {
            return None;
        }
        Some(self.propagate(&symbolic, &table))
    }

    /// A value over the markers of `table` as centre ± sigma: a dictionary's
    /// entries each on their own.
    fn propagate(&self, symbolic: &Expr, table: &[PmSource]) -> Expr {
        if let Expr::Dict(entries) = symbolic {
            let entries = entries
                .iter()
                .map(|(key, value)| (key.clone(), self.propagate(value, table)));
            return Expr::Dict(entries.collect());
        }
        // Only what the value depends on: a row of a long table has a few
        // sources of the many in it.
        let reached = symbolic.free_vars();
        let table: Vec<(String, &PmSource)> = table
            .iter()
            .enumerate()
            .map(|(index, source)| (marker_name(index), source))
            .filter(|(marker, _)| reached.contains(marker))
            .collect();

        let centres: HashMap<String, Expr> = table
            .iter()
            .map(|(marker, source)| (marker.clone(), source.centre.clone()))
            .collect();
        let at_centres = |e: &Expr| -> Expr {
            let mut ctx = Ctx {
                locals: centres.clone(),
                ..Ctx::default()
            };
            simplify(&self.eval_in(e, &mut ctx))
        };
        let centre = at_centres(symbolic);

        if table
            .iter()
            .any(|(_, source)| uncertainty_sides(&source.sigma).is_some())
        {
            // Each side summed apart.
            let mut over = Vec::new();
            let mut under = Vec::new();
            for (marker, source) in &table {
                let slope = at_centres(&builtins::differentiate(symbolic, marker));
                let (up, down) = match uncertainty_sides(&source.sigma) {
                    Some(Ok(sides)) => sides,
                    Some(Err(why)) => return Expr::Error(why.to_string()),
                    None => (source.sigma.clone(), source.sigma.clone()),
                };
                let falls = split_coefficient(&slope).0.is_negative();
                let (rise, fall) = if falls { (down, up) } else { (up, down) };
                for (side, parts) in [(rise, &mut over), (fall, &mut under)] {
                    let contribution = simplify(&Expr::mul(vec![slope.clone(), side]));
                    if !contribution.is_zero() {
                        parts.push(contribution);
                    }
                }
            }
            if over.is_empty() && under.is_empty() {
                return centre;
            }
            return Expr::PlusMinus(
                Box::new(centre),
                Box::new(uncertainty_of(
                    self.in_quadrature(over),
                    self.in_quadrature(under),
                )),
            );
        }

        let mut contributions = Vec::new();
        let mut explicit = false;
        for (marker, source) in &table {
            let slope = builtins::differentiate(symbolic, marker);
            let contribution = simplify(&Expr::mul(vec![at_centres(&slope), source.sigma.clone()]));
            if contribution.is_zero() {
                continue;
            }
            explicit |= !source.implied;
            contributions.push(contribution);
        }
        // Every derivative vanished: the uncertainty cancelled out exactly.
        if contributions.is_empty() {
            return centre;
        }
        let sigma = self.in_quadrature(contributions);
        // Purely implied uncertainty — significant figures, no written `±` —
        // displays as a plain number cut where the digits stop meaning
        // anything, which is what sig-figs arithmetic is.
        if !explicit {
            if let Some(rounded) = round_to_sigma(&centre, &sigma) {
                return rounded;
            }
        }
        Expr::PlusMinus(Box::new(centre), Box::new(sigma))
    }

    /// Independent contributions to one uncertainty, summed as the root of
    /// their squares.
    ///
    /// What they all share comes out first, so that `±` works for a name
    /// that is no declared unit, as in `5 apples ± 1 apples`: the root of
    /// `4 apples^2` stays a root, since any symbol may be negative, but a
    /// symbol that is the measure of every part is the measure of the sum.
    fn in_quadrature(&self, contributions: Vec<Expr>) -> Expr {
        let split: Vec<(Num, Vec<Expr>)> = contributions
            .iter()
            .map(|part| match split_coefficient(part) {
                (size, Expr::Mul(factors)) => (size, factors),
                (size, Expr::Num(..)) => (size, Vec::new()),
                (size, other) => (size, vec![other]),
            })
            .collect();
        let Some((_, first)) = split.first() else {
            return Expr::num(0);
        };
        // A sum has a sign of its own, so it stays under the root.
        let shared: Vec<Expr> = first
            .iter()
            .filter(|factor| !matches!(factor, Expr::Add(_)))
            .filter(|factor| split.iter().all(|(_, factors)| factors.contains(factor)))
            .cloned()
            .collect();
        let squares = split.into_iter().map(|(size, factors)| {
            let mut own = vec![Expr::Num(size, Radix::Dec)];
            own.extend(factors.into_iter().filter(|f| !shared.contains(f)));
            Expr::Pow(Box::new(Expr::mul(own)), Box::new(Expr::num(2)))
        });
        let root = Expr::Pow(
            Box::new(Expr::add(squares.collect())),
            Box::new(Expr::Num(Num::ratio(1, 2), Radix::Dec)),
        );
        let mut sigma = vec![root];
        sigma.extend(shared);
        self.eval(&Expr::mul(sigma))
    }

    /// Whether the expression, or any definition reachable from it, carries
    /// a source of uncertainty — the cheap gate in front of the propagation
    /// machinery. Prelude definitions are skipped: their decimals are exact.
    fn reaches_pm(&self, expr: &Expr) -> bool {
        if mentions_uncertain(expr, self.sigfigs) {
            return true;
        }
        let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut work: Vec<String> = expr.free_vars();
        while let Some(name) = work.pop() {
            if !seen.insert(name.clone()) {
                continue;
            }
            if let Some(def) = self.get(&name) {
                if def.from_prelude {
                    continue;
                }
                if mentions_uncertain(&def.body, self.sigfigs) {
                    return true;
                }
                work.extend(def.body.free_vars());
            }
        }
        false
    }

    /// A `±` as it stands: its own function, so that what it needs is not
    /// on the stack of every step of a deep evaluation.
    #[inline(never)]
    pub(super) fn eval_plus_minus(
        &self,
        expr: &Expr,
        value: &Expr,
        sigma: &Expr,
        ctx: &mut Ctx,
    ) -> Expr {
        // The parts of a `±` are exact by declaration: `2.0 ± 0.5`
        // has a sigma of exactly 0.5, and the written uncertainty
        // supersedes any the literals would imply. Collection stops
        // at this node's boundary and resumes after.
        let collecting = ctx.pm.take();
        let value = self.eval_in(value, ctx);
        let sigma = self.eval_in(sigma, ctx);
        ctx.pm = collecting;
        // `±[+over, -under]`: the side over first, and one size
        // where the two come to the same.
        let sigma = match uncertainty_sides(&sigma) {
            Some(Ok((over, under))) => uncertainty_of(over, under),
            Some(Err(why)) => return Expr::Error(why.to_string()),
            None => sigma,
        };
        if let Some(pm) = ctx.pm.clone() {
            // Collecting: this occurrence becomes a marker symbol.
            // The key ties repeated expansions of one definition to
            // one random variable.
            let owner = ctx.active.last().cloned().unwrap_or_default();
            let key = (owner, expr.clone());
            // Of one form whether a conversion expands its units or not, so
            // that a marker met in both is the same number.
            let source = if ctx.expand_units {
                let mut plain = Ctx {
                    locals: ctx.locals.clone(),
                    active: ctx.active.clone(),
                    in_prelude: ctx.in_prelude,
                    depth: ctx.depth,
                    calls: ctx.calls,
                    ..Ctx::default()
                };
                match self.eval_in(expr, &mut plain) {
                    Expr::PlusMinus(value, sigma) => self.pm_source(*value, *sigma),
                    other => return other,
                }
            } else {
                self.pm_source(value.clone(), sigma)
            };
            let index = pm.borrow_mut().intern(key, source);
            let marker = Expr::var(marker_name(index));
            let stands = pm.borrow().table[index].stands.clone();
            return match stands {
                Stands::Whole => marker,
                Stands::Of(unit) => {
                    let unit = self.eval_in(&unit, ctx);
                    simplify(&Expr::mul(vec![marker, unit]))
                }
                Stands::Off(unit) => {
                    let unit = self.eval_in(&unit, ctx);
                    simplify(&Expr::add(vec![value, Expr::mul(vec![marker, unit])]))
                }
            };
        }
        Expr::PlusMinus(Box::new(value), Box::new(sigma))
    }

    /// What `quotient`, a value over a unit with both in base units, is as a
    /// number over markers. None where it is none, as a length over a mass.
    ///
    /// The units need not cancel as written, as under the root of
    /// `sqrt(a^2 + b^2)`. Where they do cancel with every marker at its
    /// centre, the quotient is the same in any units, so also with each base
    /// unit as 1.
    pub(super) fn number_over_markers(&self, quotient: &Expr, ctx: &Ctx) -> Option<Expr> {
        let pm = ctx.pm.as_ref()?;
        let names = quotient.free_vars();
        let centres = pm.borrow().centres(&names);
        if centres.is_empty() || !centres.values().all(is_bare) {
            return None;
        }
        let units: Vec<String> = names.into_iter().filter(|name| !is_marker(name)).collect();
        if units.is_empty() {
            return Some(quotient.clone());
        }
        if !is_bare(&self.eval_with(quotient, centres)) {
            return None;
        }
        let ones = units.into_iter().map(|unit| (unit, Expr::num(1)));
        Some(self.eval_with(quotient, ones.collect()))
    }

    /// `expr`, in base units, with each of `locals` for its name.
    pub(super) fn eval_with(&self, expr: &Expr, locals: HashMap<String, Expr>) -> Expr {
        let mut ctx = Ctx {
            locals,
            expand_units: true,
            ..Ctx::default()
        };
        simplify(&self.eval_in(expr, &mut ctx))
    }

    /// What a marker stands for, for a value and its sigma as written.
    fn pm_source(&self, centre: Expr, sigma: Expr) -> PmSource {
        let source = |centre, sigma, stands| PmSource {
            centre,
            sigma,
            stands,
            implied: false,
        };
        let sides = match uncertainty_sides(&sigma) {
            Some(Ok((over, under))) => vec![over, under],
            Some(Err(_)) => return source(centre, sigma, Stands::Whole),
            None => vec![sigma.clone()],
        };
        let (number, own) = split_coefficient(&centre);
        let unit = sides
            .iter()
            .map(split_coefficient)
            .find(|(size, _)| !size.is_zero())
            .map_or_else(|| own.clone(), |(_, unit)| unit);
        if unit.is_one() {
            return source(centre, sigma, Stands::Whole);
        }
        let measured = |part: &Expr| -> Option<Expr> {
            let (number, own) = split_coefficient(part);
            if own == unit || number.is_zero() {
                return Some(Expr::Num(number, Radix::Dec));
            }
            let number = self.eval_expanded(&Expr::div(part.clone(), unit.clone()));
            number.as_num().is_some().then_some(number)
        };
        let sides: Option<Vec<Expr>> = sides.iter().map(measured).collect();
        let size = match sides.as_deref() {
            Some([size]) => size.clone(),
            Some([over, under]) => uncertainty_of(over.clone(), under.clone()),
            _ => return source(centre, sigma, Stands::Whole),
        };
        if own == unit || number.is_zero() {
            source(Expr::Num(number, Radix::Dec), size, Stands::Of(unit))
        } else if measured(&centre).is_some() {
            source(Expr::num(0), size, Stands::Off(unit))
        } else {
            source(centre, sigma, Stands::Whole)
        }
    }
}
