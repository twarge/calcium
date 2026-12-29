//! The environment and the evaluator.
//!
//! Two design decisions shape everything here.
//!
//! **Definitions are stored unevaluated.** A definition written near the top of
//! a document must pick up a redefinition of its inputs made further down — see
//! the redefinition section of `corpus/reference.calcium`. So a definition is a
//! closure over names resolved at use site, never a value captured at
//! definition site.
//!
//! **Units are ordinary definitions that happen to be opaque.** A prelude
//! definition stays symbolic in normal expressions — which is why
//! `4 days + 3 weeks` keeps two unlike terms instead of collapsing to seconds —
//! and expands only when an `in` conversion forces it. There is no separate
//! dimensional-analysis engine.

mod cache;
mod context;
mod conversion;
mod environment;
mod uncertainty;

use crate::ast::*;
pub(crate) use cache::reset_taints;
use cache::{
    ACTIVE_HITS, CACHE_OFF, CacheOffGuard, FRAME_TAINT, HARD_TAINT, ValueCache, enter_frame,
    exit_frame, record_active_hit,
};
pub use context::{Ctx, refuel};
pub(crate) use context::{DEPTH_ERROR, FUEL_ERROR, fuel_is_dry, spend_fuel};
use context::{MAX_CALLS, MAX_DEPTH};
pub(crate) use uncertainty::is_bare;
pub use uncertainty::{PmSource, PmState};
use uncertainty::{Stands, marker_name, own_entry, strip_sig};

use crate::builtins;
use crate::format::{render, render_with};
use crate::lexer::Radix;
use crate::num::{Num, NumFormat};
use crate::parser::parse_line;
use crate::simplify::{simplify, split_coefficient, uncertainty_of, uncertainty_sides};
use std::collections::HashMap;

#[derive(Clone, Debug)]
pub struct Def {
    /// `None` means the parameter list is implied by the body's free
    /// variables, in order of first appearance.
    pub params: Option<Vec<String>>,
    pub body: Expr,
    /// Prelude definitions are opaque outside of `in` conversions.
    pub is_unit: bool,
    /// Whether this came from the prelude. A prelude body resolves its own
    /// references against the prelude, so a document defining `T` for
    /// temperature cannot reach inside `gauss = T/10000` and turn the tesla
    /// into 125 °C.
    pub from_prelude: bool,
}

impl Def {
    /// The effective parameter list.
    ///
    /// When a definition declares no parameters, they are derived from the
    /// variables on the right-hand side, in order of appearance. Standard
    /// library names are excluded: `color = round(f*0xFF)` takes `f` alone, or
    /// calling `color(1/3)` would bind `round`.
    pub fn params(&self) -> Vec<String> {
        self.params.clone().unwrap_or_else(|| {
            self.body
                .free_vars()
                .into_iter()
                .filter(|name| !crate::builtins::is_builtin(name))
                .collect()
        })
    }
}

#[derive(Clone, Debug, Default)]
pub struct Env {
    defs: HashMap<String, Def>,
    /// The prelude as itself, untouched by document redefinitions. Bodies of
    /// prelude definitions resolve here first — lexical scoping for the unit
    /// table, dynamic for everything the document writes.
    prelude: std::sync::Arc<HashMap<String, Def>>,
    /// Definition order, so the solver can search backwards through history.
    order: Vec<String>,
    /// Names the document declared as units with `@unit`. Redefining one of
    /// these keeps it a unit — even a prelude name, which the declaration
    /// reclaims for the document.
    declared_units: std::collections::HashSet<String>,
    /// Relations whose left side was not a plain name, e.g. `12x + 13y = 163`.
    pub equations: Vec<(Expr, Expr)>,
    pub fmt: NumFormat,
    /// `@sigfigs`: decimal literals carry an implied half-ULP uncertainty —
    /// `2.0` means 2.00 ± 0.05 — propagated exactly like an explicit `±`,
    /// with results rounded where the uncertainty says the digits end.
    pub sigfigs: bool,
    /// Context-free values of definitions already derived this generation.
    cache: ValueCache,
}

impl Env {
    /// Evaluates an expression in ordinary (non-expanding) mode.
    pub fn eval(&self, expr: &Expr) -> Expr {
        let mut ctx = Ctx::default();
        simplify(&self.eval_in(expr, &mut ctx))
    }

    /// Evaluates while holding some names symbolic.
    ///
    /// The solver needs this: to turn the definition `f = (9/5)c + 32` into an
    /// equation it must evaluate the body without `f` itself unfolding, or the
    /// difference `f - body` collapses to zero.
    pub fn eval_suppressing(&self, expr: &Expr, suppressed: &[String]) -> Expr {
        let mut ctx = Ctx {
            active: suppressed.to_vec(),
            ..Ctx::default()
        };
        // A cached value may hold a suppressed name already folded in, which
        // is exactly what suppression exists to prevent.
        let _held = CacheOffGuard::hold();
        let mark = ACTIVE_HITS.with(|hits| hits.borrow().len());
        let result = simplify(&self.eval_in(expr, &mut ctx));
        // Hits on the suppressed names have no frame to absorb them; they
        // still count against any evaluation enclosing this one.
        ACTIVE_HITS.with(|hits| {
            let mut hits = hits.borrow_mut();
            let mut tail = hits.split_off(mark);
            tail.retain(|(hit, _)| !suppressed.contains(hit));
            hits.append(&mut tail);
        });
        result
    }

    /// Evaluates with unit definitions expanded to base units.
    pub fn eval_expanded(&self, expr: &Expr) -> Expr {
        let mut ctx = Ctx {
            expand_units: true,
            ..Ctx::default()
        };
        simplify(&self.eval_in(expr, &mut ctx))
    }

    pub fn eval_in(&self, expr: &Expr, ctx: &mut Ctx) -> Expr {
        if ctx.depth > MAX_DEPTH {
            // Truncated, not the value the expression denotes: uncacheable.
            // And an error, not the half-evaluated tree: `b300 => b43 +
            // 44,204` reads as an answer and is not one.
            HARD_TAINT.with(|taint| taint.set(true));
            return Expr::Error(DEPTH_ERROR.to_string());
        }
        if !spend_fuel() {
            HARD_TAINT.with(|taint| taint.set(true));
            return Expr::Error(FUEL_ERROR.to_string());
        }
        ctx.depth += 1;
        let result = self.eval_inner(expr, ctx);
        ctx.depth -= 1;
        result
    }

    fn eval_inner(&self, expr: &Expr, ctx: &mut Ctx) -> Expr {
        match expr {
            // Under `@sigfigs`, a decimal-pointed literal met while
            // collecting carries an implied half-ULP uncertainty. Prelude
            // bodies are exempt: `lb = 0.45359237 kg` is exact by statute.
            Expr::Num(value, Radix::Sig(decimals))
                if self.sigfigs && !ctx.in_prelude && ctx.pm.is_some() =>
            {
                let pm = ctx.pm.clone().unwrap();
                let owner = ctx.active.last().cloned().unwrap_or_default();
                let key = (owner, expr.clone());
                let sigma = Num::ratio(1, 2)
                    .mul(&Num::from_i64(10).pow(&Num::from_i64(-(*decimals as i64))));
                let index = pm.borrow_mut().intern(
                    key,
                    PmSource {
                        centre: Expr::Num(value.clone(), Radix::Dec),
                        sigma: Expr::Num(sigma, Radix::Dec),
                        stands: Stands::Whole,
                        implied: true,
                    },
                );
                Expr::var(marker_name(index))
            }
            Expr::Num(..) | Expr::Str(_) | Expr::Bool(_) | Expr::Error(_) | Expr::AiQuery => {
                expr.clone()
            }

            Expr::Var(name) => self.eval_var(name, ctx),
            Expr::Call(name, args) => self.eval_call(name, args, ctx),

            Expr::Add(terms) => {
                let evaluated: Vec<Expr> = terms.iter().map(|t| self.eval_in(t, ctx)).collect();
                simplify(&Expr::add(evaluated))
            }
            Expr::Mul(factors) => {
                let evaluated: Vec<Expr> = factors.iter().map(|f| self.eval_in(f, ctx)).collect();
                simplify(&Expr::mul(evaluated))
            }
            Expr::Pow(base, exp) => {
                let base = self.eval_in(base, ctx);
                let exp = self.eval_in(exp, ctx);
                // A matrix raised to -1 is its inverse.
                if let (Expr::Matrix(rows), Some(e)) = (&base, exp.as_num()) {
                    if e.eq_num(&Num::from_i64(-1)) {
                        return builtins::matrix_inverse(rows);
                    }
                }
                self.quantity_power(&base, &exp)
                    .unwrap_or_else(|| simplify(&Expr::Pow(Box::new(base), Box::new(exp))))
            }

            Expr::Convert(value, unit) => self.eval_convert(value, unit, ctx),

            Expr::Index(base, indices) => self.eval_index(base, indices, ctx),

            Expr::Matrix(rows) => Expr::Matrix(
                rows.iter()
                    .map(|row| row.iter().map(|c| self.eval_in(c, ctx)).collect())
                    .collect(),
            ),
            Expr::Range(lo, hi) => Expr::Range(
                Box::new(self.eval_in(lo, ctx)),
                Box::new(self.eval_in(hi, ctx)),
            ),
            Expr::PlusMinus(value, sigma) => self.eval_plus_minus(expr, value, sigma, ctx),
            Expr::Dict(entries) => self.eval_dict(entries, ctx),

            Expr::Abs(inner) => {
                let inner = self.eval_in(inner, ctx);
                builtins::abs(&inner)
            }
            Expr::Norm(inner, p) => {
                let inner = self.eval_in(inner, ctx);
                let p = p.as_ref().map(|p| self.eval_in(p, ctx));
                builtins::norm(&inner, p.as_ref())
            }
            Expr::Transpose(inner) => {
                let inner = self.eval_in(inner, ctx);
                simplify(&Expr::Transpose(Box::new(inner)))
            }

            Expr::Cmp(op, a, b) => {
                let a = self.eval_in(a, ctx);
                let b = self.eval_in(b, ctx);
                simplify(&Expr::Cmp(*op, Box::new(a), Box::new(b)))
            }
            Expr::Logic(op, a, b) => {
                let a = self.eval_in(a, ctx);
                let b = self.eval_in(b, ctx);
                simplify(&Expr::Logic(*op, Box::new(a), Box::new(b)))
            }
            Expr::Bit(op, a, b) => {
                let a = self.eval_in(a, ctx);
                let b = self.eval_in(b, ctx);
                simplify(&Expr::Bit(*op, Box::new(a), Box::new(b)))
            }
            Expr::Not(inner) => {
                let inner = self.eval_in(inner, ctx);
                simplify(&Expr::Not(Box::new(inner)))
            }
            Expr::Mod(a, b) => {
                let a = self.eval_in(a, ctx);
                let b = self.eval_in(b, ctx);
                simplify(&Expr::Mod(Box::new(a), Box::new(b)))
            }

            Expr::If(cond, then_branch, else_branch) => {
                let cond = self.eval_in(cond, ctx);
                // Only evaluate the branch we take, so a recursive base case
                // can actually stop the recursion.
                match crate::simplify::truth_of(&cond) {
                    Some(true) => self.eval_in(then_branch, ctx),
                    Some(false) => self.eval_in(else_branch, ctx),
                    None => simplify(&Expr::If(
                        Box::new(cond),
                        Box::new(self.eval_in(then_branch, ctx)),
                        Box::new(self.eval_in(else_branch, ctx)),
                    )),
                }
            }

            Expr::Let(name, value, body) => {
                let value = self.eval_in(value, ctx);
                let shadowed = ctx.locals.insert(name.clone(), value);
                let result = self.eval_in(body, ctx);
                match shadowed {
                    Some(previous) => ctx.locals.insert(name.clone(), previous),
                    None => ctx.locals.remove(name),
                };
                result
            }

            Expr::Relation(a, b) => Expr::Relation(
                Box::new(self.eval_in(a, ctx)),
                Box::new(self.eval_in(b, ctx)),
            ),
        }
    }

    #[inline(never)]
    fn eval_dict(&self, entries: &[(String, Expr)], ctx: &mut Ctx) -> Expr {
        let evaluated = entries.iter().map(|(key, value)| {
            let owned = own_entry(key, ctx);
            let value = self.eval_in(value, ctx);
            if owned {
                ctx.active.pop();
            }
            (key.clone(), value)
        });
        Expr::Dict(evaluated.collect())
    }

    /// `base[index]` and `base[row, column]`: a matrix by numbers from zero, a
    /// dictionary — a table is one of dictionaries — by the names in it. Of a
    /// dictionary that has a name only the entry asked for is worked out, so
    /// a cell of a long table costs no more than one of a short one, and a
    /// mistake in another cell is not this one's.
    #[inline(never)]
    fn eval_index(&self, base: &Expr, indices: &[Expr], ctx: &mut Ctx) -> Expr {
        // An index names a place, exactly: `wire[1.5]` under `@sigfigs` is
        // not a measurement.
        let collecting = ctx.pm.take();
        let keys: Vec<Expr> = indices.iter().map(|i| self.eval_in(i, ctx)).collect();
        ctx.pm = collecting;

        let named = match base {
            Expr::Var(name) if !ctx.locals.contains_key(name) => Some(name),
            _ => None,
        };
        if let Some(name) = named.filter(|name| !ctx.active.contains(name)) {
            let def = if ctx.in_prelude {
                None
            } else {
                self.defs.get(name)
            };
            if let Some(Def {
                params: None,
                body: Expr::Dict(entries),
                ..
            }) = def
            {
                ctx.active.push(name.clone());
                let expansion = enter_frame();
                let found = self.look_up(name, entries, &keys, false, ctx);
                exit_frame(expansion, name);
                ctx.active.pop();
                return found.unwrap_or_else(|| Expr::Index(Box::new(base.clone()), keys));
            }
        }

        let evaluated = self.eval_in(base, ctx);
        let entries = match &evaluated {
            Expr::Dict(entries) => entries,
            Expr::Error(_) => return evaluated,
            _ => return builtins::index(&evaluated, &keys),
        };
        let name = named.map_or("the dictionary", |name| name);
        self.look_up(name, entries, &keys, true, ctx)
            .unwrap_or_else(|| {
                // Left standing under its name, not as all that is in it.
                let standing = if named.is_some() {
                    base.clone()
                } else {
                    evaluated.clone()
                };
                Expr::Index(Box::new(standing), keys)
            })
    }

    /// What `keys`, one after another, find in a dictionary called `name`,
    /// whose entries are worked out already or not. None when a key is not
    /// known yet: a symbol, which may stand for anything.
    fn look_up(
        &self,
        name: &str,
        entries: &[(String, Expr)],
        keys: &[Expr],
        evaluated: bool,
        ctx: &mut Ctx,
    ) -> Option<Expr> {
        let (key, rest) = keys.split_first()?;
        let (found, value) = match self.entry(name, entries, key)? {
            Ok(entry) => entry,
            Err(why) => return Some(Expr::Error(why)),
        };
        let place = format!("{name}[{found}]");
        let owned = !evaluated && own_entry(found, ctx);
        let result = match value {
            Expr::Dict(inner) if !rest.is_empty() => {
                self.look_up(&place, inner, rest, evaluated, ctx)
            }
            _ => {
                let value = if evaluated {
                    value.clone()
                } else {
                    self.eval_in(value, ctx)
                };
                match &value {
                    _ if rest.is_empty() => Some(value),
                    Expr::Dict(inner) => self.look_up(&place, inner, rest, true, ctx),
                    _ => Some(builtins::index(&value, rest)),
                }
            }
        };
        if owned {
            ctx.active.pop();
        }
        result
    }

    /// The entry a key names: a text exactly, a number by any entry that
    /// reads as it, `10` finding `010`. None for a key that is still a symbol.
    fn entry<'a>(
        &self,
        name: &str,
        entries: &'a [(String, Expr)],
        key: &Expr,
    ) -> Option<Result<(&'a String, &'a Expr), String>> {
        let mut matching: Vec<&(String, Expr)> = Vec::new();
        let said = match key {
            Expr::Str(text) => {
                matching.extend(entries.iter().find(|(known, _)| known == text));
                text.clone()
            }
            Expr::Num(number, _) => {
                let number = number.to_f64();
                matching.extend(
                    entries
                        .iter()
                        .filter(|(known, _)| crate::table::reads_as(known, number)),
                );
                render_with(
                    key,
                    &NumFormat {
                        grouping: false,
                        ..NumFormat::default()
                    },
                )
            }
            Expr::Error(why) => return Some(Err(why.clone())),
            _ if key.free_vars().iter().any(|name| !self.is_unit_name(name)) => return None,
            _ => {
                let key = render(key);
                return Some(Err(format!(
                    "{name} is looked up by a text or a number, not by {key}"
                )));
            }
        };
        Some(match matching.as_slice() {
            [(known, value)] => Ok((known, value)),
            [] if entries.is_empty() => Err(format!("there is no {said} in {name}: it is empty")),
            [] => {
                let few: Vec<&str> = entries
                    .iter()
                    .take(4)
                    .map(|(known, _)| known.as_str())
                    .collect();
                let more = match entries.len() - few.len() {
                    0 => String::new(),
                    more => format!(" and {more} more"),
                };
                Err(format!(
                    "there is no {said} in {name}: it has {}{more}",
                    few.join(", ")
                ))
            }
            several => {
                let known: Vec<String> = several
                    .iter()
                    .map(|(known, _)| format!("\"{known}\""))
                    .collect();
                Err(format!(
                    "{said} could be {} in {name}: ask for it in quotes",
                    known.join(" or ")
                ))
            }
        })
    }

    fn eval_var(&self, name: &str, ctx: &mut Ctx) -> Expr {
        if let Some(value) = ctx.locals.get(name) {
            // The result now depends on the frame, which varies between
            // references to whatever definition is being expanded above.
            FRAME_TAINT.with(|taint| taint.set(true));
            let value = value.clone();
            // Arguments were evaluated at the call site, where units stay
            // symbolic. Inside a conversion they have to come apart, so
            // re-evaluate rather than hand back the stored form.
            if ctx.expand_units && !ctx.active.iter().any(|n| n == name) {
                ctx.active.push(name.to_string());
                let expanded = self.eval_in(&value, ctx);
                ctx.active.pop();
                return expanded;
            }
            return value;
        }
        // Already substituting this name: leave it symbolic. This is what
        // makes `r = r` and `A => A` declare a free symbol rather than hang.
        if ctx.active.iter().any(|n| n == name) {
            record_active_hit(name);
            return Expr::var(name);
        }
        if name == "NaN" {
            return Expr::Num(Num::Flt(f64::NAN), Radix::Dec);
        }
        if matches!(name, "Infinity" | "∞") {
            return Expr::Num(Num::infinity(), Radix::Dec);
        }
        // Inside a prelude body the prelude resolves first, so a document's
        // `T = 125 degC` cannot reach inside `gauss = T/10000`.
        let def = if ctx.in_prelude {
            self.prelude.get(name).or_else(|| self.defs.get(name))
        } else {
            self.defs.get(name)
        };
        if let Some(def) = def {
            if def.is_unit && !ctx.expand_units {
                return Expr::var(name);
            }
            // Under `±` collection a body has to be walked for markers, and
            // under suppression a cached value could smuggle a suppressed
            // name back in — both stand the cache down.
            let cacheable = ctx.pm.is_none() && CACHE_OFF.with(|off| off.get()) == 0;
            if cacheable {
                if let Some(value) = self.cache.get(ctx, name) {
                    // A free variable of the value that is locally bound
                    // right now would have been substituted by a fresh
                    // evaluation; hand those back to the slow path.
                    if ctx.locals.is_empty()
                        || value
                            .free_vars()
                            .iter()
                            .all(|free| !ctx.locals.contains_key(free))
                    {
                        return value;
                    }
                }
            }
            let body = def.body.clone();
            let was_in_prelude = ctx.in_prelude;
            ctx.in_prelude = def.from_prelude;
            ctx.active.push(name.to_string());
            let expansion = enter_frame();
            let frame_before = FRAME_TAINT.with(|taint| taint.replace(false));
            let hard_before = HARD_TAINT.with(|taint| taint.replace(false));
            let result = self.eval_in(&body, ctx);
            let frame = FRAME_TAINT.with(|taint| taint.get());
            let hard = HARD_TAINT.with(|taint| taint.get());
            let cycle_free = exit_frame(expansion, name);
            ctx.active.pop();
            ctx.in_prelude = was_in_prelude;
            // Context-free and complete: every later reference may reuse it.
            if cacheable && !frame && !hard && cycle_free && !result.has_error() {
                self.cache.put(ctx, name, result.clone());
            }
            FRAME_TAINT.with(|taint| taint.set(frame_before || frame));
            HARD_TAINT.with(|taint| taint.set(hard_before || hard));
            return result;
        }
        if ctx.expand_units {
            if let Some(expansion) = self.resolve_si_prefix(name) {
                // A prefixed unit is a prelude expression: `fT` must reach the
                // tesla even when the document has its own `T`.
                let was_in_prelude = ctx.in_prelude;
                ctx.in_prelude = true;
                let result = self.eval_in(&expansion, ctx);
                ctx.in_prelude = was_in_prelude;
                return result;
            }
        }
        Expr::var(name)
    }

    fn eval_call(&self, name: &str, args: &[Arg], ctx: &mut Ctx) -> Expr {
        // A function passed by name: `H(data, p = pmax)` binds `p` to the
        // symbol `pmax`, and `p(ex)` inside the body must dispatch to it.
        if let Some(Expr::Var(target)) = ctx.locals.get(name).cloned() {
            if target != name && ctx.active.iter().any(|n| n == &target) {
                // The dispatch this would have made depends on what is
                // being substituted above.
                record_active_hit(&target);
            }
            if target != name && !ctx.active.iter().any(|n| n == &target) {
                let shadowed = ctx.locals.remove(name);
                let result = self.eval_call(&target, args, ctx);
                if let Some(previous) = shadowed {
                    ctx.locals.insert(name.to_string(), previous);
                }
                return result;
            }
        }

        // Higher-order builtins receive their arguments unevaluated, because
        // `sum(x*x, x=1..5)` binds `x` rather than reading an outer `x`.
        if builtins::is_lazy(name) {
            return builtins::call_lazy(self, name, args, ctx);
        }

        // Trigonometry and friends need base units, so `cos(60°)` can reduce
        // the degree symbol to radians before computing.
        let mut expanding;
        let arg_ctx: &mut Ctx = if builtins::expands_args(name) && !ctx.expand_units {
            expanding = ctx.clone();
            expanding.expand_units = true;
            &mut expanding
        } else {
            ctx
        };
        let evaluated: Vec<Arg> = args
            .iter()
            .map(|arg| Arg {
                name: arg.name.clone(),
                value: self.eval_in(&arg.value, arg_ctx),
            })
            .collect();
        let ctx = arg_ctx;

        // A user definition shadows a builtin of the same name — but a unit
        // does not: `min` is the minute where a quantity is wanted and the
        // function where it is called, as `45 min` and `min(3, 4)` both read.
        let unit_beside_builtin =
            |def: &Def| def.is_unit && def.from_prelude && builtins::is_builtin(name);
        if let Some(def) = self.defs.get(name).filter(|def| !unit_beside_builtin(def)) {
            // A *call* may re-enter its own definition: that is recursion, and
            // the base case in an `if` is what stops it. Only a bare variable
            // reference is blocked by `active`, which is what makes `r = r`
            // declare a free symbol instead of hanging.
            let recursing = ctx.active.iter().any(|n| n == name);
            if recursing {
                // Whether the definition re-enters turns on what is active;
                // the frame that pushed the name absorbs this.
                record_active_hit(name);
            }
            if !recursing || (!evaluated.is_empty() && ctx.calls < MAX_CALLS) {
                let applied = self.apply(name, def, &evaluated, ctx);
                // A self-definition (`r = r`, which just declares a symbol)
                // applies to nothing. Fall through so the solver can find a
                // relation that actually determines it.
                let inert = matches!(&applied, Expr::Var(other) if other == name);
                if !inert {
                    return applied;
                }
            }
        }
        if let Some(result) = builtins::call(self, name, &evaluated, ctx) {
            return result;
        }

        // Calling an unknown name solves for it and applies the solution:
        // after `v = i * r`, `i(v = 200V, r = 100Ω)` answers `2 A`.
        if ctx.active.iter().any(|n| n == name) {
            record_active_hit(name);
        }
        // Never a builtin's name: `min(3, 2 m)` that could not be compared
        // is a call left standing, not an unknown for `t = 5 min` to solve.
        if !builtins::is_builtin(name) && !ctx.active.iter().any(|n| n == name) {
            ctx.active.push(name.to_string());
            let solution = crate::solve::solve_for(self, name);
            ctx.active.pop();
            if let Some(body) = solution {
                if !matches!(body, Expr::Relation(..) | Expr::Error(_)) {
                    let def = Def {
                        params: None,
                        body,
                        is_unit: false,
                        from_prelude: false,
                    };
                    return self.apply(name, &def, &evaluated, ctx);
                }
            }
        }
        simplify(&Expr::Call(name.to_string(), evaluated))
    }

    /// Applies a definition to arguments.
    ///
    /// Named arguments may bind *any* free variable of the body, not only
    /// declared parameters: `f(90, mean=100, stddev=10)` works even though `f`
    /// declares only `x`.
    pub fn apply(&self, name: &str, def: &Def, args: &[Arg], ctx: &mut Ctx) -> Expr {
        let mut body = &def.body;
        let mut params = def.params();
        let evaluated_value;
        if def.params.is_none() {
            // Implicit parameters are the *undefined* names, in written
            // order: a name the document already defines is a value the
            // body uses, not a slot an argument may fill.
            params.retain(|param| !self.is_defined(param));
            // When nothing written is bindable, the call applies the
            // definition's result: `t5 = taylor(f, x=0.5, 5)` stores the
            // taylor call, and `t5(0.7)` binds the polynomial's leftover
            // variable, which only exists after evaluation.
            if params.is_empty() && args.iter().any(|a| a.name.is_none()) {
                let saved = std::mem::take(&mut ctx.locals);
                ctx.active.push(name.to_string());
                // A fresh, empty frame: reads of locals installed within it
                // are determined by the body, not by the caller's context.
                let expansion = enter_frame();
                let frame_before = FRAME_TAINT.with(|taint| taint.replace(false));
                evaluated_value = self.eval_in(&def.body, ctx);
                FRAME_TAINT.with(|taint| taint.set(frame_before));
                exit_frame(expansion, name);
                ctx.active.pop();
                ctx.locals = saved;
                params = evaluated_value
                    .free_vars()
                    .into_iter()
                    .filter(|n| !self.is_defined(n) && !crate::builtins::is_builtin(n))
                    .collect();
                body = &evaluated_value;
            }
        }
        let mut bindings: HashMap<String, Expr> = HashMap::new();
        let mut position = 0usize;
        for arg in args {
            match &arg.name {
                Some(label) => {
                    bindings.insert(label.clone(), arg.value.clone());
                }
                None => {
                    if let Some(param) = params.get(position) {
                        bindings.insert(param.clone(), arg.value.clone());
                    }
                    position += 1;
                }
            }
        }

        let saved = std::mem::take(&mut ctx.locals);
        ctx.locals = bindings;
        ctx.active.push(name.to_string());
        ctx.calls += 1;
        // The bindings replace the frame wholesale, so the body's reads of
        // them say nothing about the caller's context: the arguments were
        // evaluated at the call site, where their reads already counted.
        let expansion = enter_frame();
        let frame_before = FRAME_TAINT.with(|taint| taint.replace(false));
        let result = if ctx.calls > MAX_CALLS {
            HARD_TAINT.with(|taint| taint.set(true));
            Expr::Error(format!("{name} recursed too deeply"))
        } else {
            self.eval_in(body, ctx)
        };
        FRAME_TAINT.with(|taint| taint.set(frame_before));
        exit_frame(expansion, name);
        ctx.calls -= 1;
        ctx.active.pop();
        ctx.locals = saved;
        simplify(&result)
    }
}
#[cfg(test)]
mod tests;
