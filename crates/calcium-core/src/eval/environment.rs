use super::*;

const PRELUDE: &str = include_str!("../prelude.calcium");

/// SI magnitude prefixes, applied programmatically so the prelude does not
/// have to enumerate `PW`, `nW`, `µW` and friends.
///
/// Both the symbols and the spelled-out forms, so `nanosecond`, `kilogram` and
/// `microcentury` resolve as readily as `ns`, `kg` and `µW`. Symbols are tried
/// first because they are far commoner; a name that matches neither falls
/// through to being an ordinary free symbol.
const SI_PREFIXES: &[(&str, i32)] = &[
    ("Y", 24),
    ("Z", 21),
    ("E", 18),
    ("P", 15),
    ("T", 12),
    ("G", 9),
    ("M", 6),
    ("k", 3),
    ("h", 2),
    ("da", 1),
    ("d", -1),
    ("c", -2),
    ("m", -3),
    ("u", -6),
    ("μ", -6),
    ("µ", -6),
    ("n", -9),
    ("p", -12),
    ("f", -15),
    ("a", -18),
    ("z", -21),
    ("y", -24),
    // Spelled-out forms.
    ("yotta", 24),
    ("zetta", 21),
    ("exa", 18),
    ("peta", 15),
    ("tera", 12),
    ("giga", 9),
    ("mega", 6),
    ("kilo", 3),
    ("hecto", 2),
    ("deka", 1),
    ("deca", 1),
    ("deci", -1),
    ("centi", -2),
    ("milli", -3),
    ("micro", -6),
    ("nano", -9),
    ("pico", -12),
    ("femto", -15),
    ("atto", -18),
    ("zepto", -21),
    ("yocto", -24),
];

/// The prelude, parsed once.
///
/// It is four hundred definitions and it does not change, but a document is
/// re-evaluated on every pause in typing — so parsing it each time was a
/// sixth of the cost of every keystroke, and grew with every unit added.
static PRELUDE_ENV: std::sync::OnceLock<Env> = std::sync::OnceLock::new();

impl Env {
    /// An environment preloaded with the unit and currency prelude.
    ///
    /// A clone of the shared one: the caller goes on to add the document's own
    /// definitions, so it needs a copy it can write to.
    pub fn with_prelude() -> Env {
        PRELUDE_ENV.get_or_init(Env::build_prelude).clone()
    }

    fn build_prelude() -> Env {
        let mut env = Env::default();
        // Populated below, then snapshotted into `prelude`.
        // Most of the prelude is units, which stay opaque outside an `in`
        // conversion. Constants are different — `pi` and the Boltzmann constant
        // have to fold into arithmetic wherever they appear — so the file
        // switches modes with a marker comment rather than the engine keeping a
        // list of exceptions.
        let mut defining_units = true;
        for line in PRELUDE.lines() {
            let trimmed = line.trim();
            match trimmed {
                "#!constants" => {
                    defining_units = false;
                    continue;
                }
                "#!units" => {
                    defining_units = true;
                    continue;
                }
                _ => {}
            }
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            for statement in parse_line(trimmed) {
                if let Stmt::Define { name, params, body } = statement.stmt {
                    // Prelude decimals are exact by definition — CODATA
                    // values, statute pounds — so the sig-figs tags their
                    // decimal points would otherwise carry are stripped.
                    let body = strip_sig(&body);
                    env.insert(
                        name,
                        Def {
                            params,
                            body,
                            is_unit: defining_units,
                            from_prelude: true,
                        },
                    );
                }
            }
        }
        // Hand the formatter the unit vocabulary so it can keep a meaningful
        // coefficient of 1.
        let units: std::collections::HashSet<String> = env
            .defs
            .iter()
            .filter(|(_, def)| def.is_unit)
            .map(|(name, _)| name.clone())
            .collect();
        env.fmt.units = std::sync::Arc::new(units);
        env.prelude = std::sync::Arc::new(env.defs.clone());
        env
    }

    pub fn insert(&mut self, name: String, def: Def) {
        // Any value in the cache may have folded in the old definition.
        self.cache.clear();
        if !self.defs.contains_key(&name) {
            self.order.push(name.clone());
        }
        self.defs.insert(name, def);
    }

    pub fn define(&mut self, name: &str, params: Option<Vec<String>>, body: Expr) {
        // Redefining a document-declared unit keeps it a unit: after `@unit`
        // says firkin is one, `firkin = 90 lb` is a derived unit — the
        // document reclaiming the prelude's firkin — not a shadowing
        // variable. An undeclared prelude name shadows as ever: a document
        // that defines `T` means its T, not the tesla.
        let is_unit = self.declared_units.contains(name);
        self.insert(
            name.to_string(),
            Def {
                params,
                body,
                is_unit,
                from_prelude: false,
            },
        );
    }

    /// Marks a name as a unit, per the document's `@unit` directive. An
    /// already-defined name keeps its body and becomes a derived unit; an
    /// undefined one becomes a base unit in the prelude's own image:
    /// `burrito = burrito`. Declared units get no SI prefixes — prefix
    /// resolution consults the prelude alone.
    pub fn declare_unit(&mut self, name: &str) {
        self.cache.clear();
        self.declared_units.insert(name.to_string());
        match self.defs.get_mut(name) {
            Some(def) => def.is_unit = true,
            None => self.insert(
                name.to_string(),
                Def {
                    params: None,
                    body: Expr::var(name),
                    is_unit: true,
                    from_prelude: false,
                },
            ),
        }
        // The formatter's unit vocabulary keeps a meaningful coefficient of
        // one: a bare `burrito` answer prints as `1 burrito`.
        std::sync::Arc::make_mut(&mut self.fmt.units).insert(name.to_string());
    }

    /// Records a relation for the solver. The solution to any name can turn
    /// on it, so derived values are dropped along with it.
    pub fn push_equation(&mut self, lhs: Expr, rhs: Expr) {
        self.cache.clear();
        self.equations.push((lhs, rhs));
    }

    /// Forgets every derived value. Directives change how bodies evaluate —
    /// `@sigfigs`, number formats — without touching a definition, so the
    /// document loop calls this when it applies one.
    pub fn clear_value_cache(&self) {
        self.cache.clear();
    }

    pub fn get(&self, name: &str) -> Option<&Def> {
        self.defs.get(name)
    }

    pub fn is_defined(&self, name: &str) -> bool {
        self.defs.contains_key(name)
    }

    /// Definition names, most recent first. The solver walks this looking for
    /// an equation that mentions the unknown.
    pub fn recent_names(&self) -> impl Iterator<Item = &String> {
        self.order.iter().rev()
    }

    /// Every name the prelude defines, for completion menus.
    pub fn prelude_names(&self) -> impl Iterator<Item = &String> {
        self.prelude.keys()
    }

    /// A prelude name's definition, for completion menus: `pi` reads better
    /// beside its value, a unit beside its meaning.
    pub fn prelude_def(&self, name: &str) -> Option<&Def> {
        self.prelude.get(name)
    }

    /// Resolves a name that is not explicitly defined but is a prefixed SI
    /// unit, e.g. `nW` as `1e-9 * W`.
    pub(super) fn resolve_si_prefix(&self, name: &str) -> Option<Expr> {
        for (prefix, power) in SI_PREFIXES {
            let Some(base) = name.strip_prefix(prefix) else {
                continue;
            };
            if base.is_empty() {
                continue;
            }
            let Some(def) = self.prelude.get(base) else {
                continue;
            };
            if !def.is_unit {
                continue;
            }
            let scale = Num::from_i64(10).pow(&Num::from_i64(*power as i64));
            return Some(Expr::mul(vec![
                Expr::Num(scale, Radix::Dec),
                Expr::var(base),
            ]));
        }
        None
    }

    /// Whether the document itself declared this name a unit with `@unit`.
    pub fn is_declared_unit(&self, name: &str) -> bool {
        self.declared_units.contains(name)
    }

    /// Whether a name refers to a unit, directly or via an SI prefix.
    pub fn is_unit_name(&self, name: &str) -> bool {
        if let Some(def) = self.defs.get(name) {
            return def.is_unit;
        }
        self.resolve_si_prefix(name).is_some()
    }

    /// Unit scales are positive. A fractional power can be distributed
    /// over them even though arbitrary symbolic factors may be complex.
    pub(crate) fn quantity_power(&self, base: &Expr, exp: &Expr) -> Option<Expr> {
        crate::simplify::split_root(base, exp.as_num()?, |factor| self.is_pure_units(factor))
    }

    pub(crate) fn is_pure_units(&self, expr: &Expr) -> bool {
        match expr {
            Expr::Var(name) => self.is_unit_name(name),
            Expr::Pow(base, exp) => self.is_pure_units(base) && exp.as_num().is_some(),
            Expr::Mul(items) => {
                !items.is_empty() && items.iter().all(|item| self.is_pure_units(item))
            }
            _ => false,
        }
    }

    /// The word for a prelude name that is not one already: `meter` for `m`,
    /// `kilopascal` for `kPa`, `planck constant` for `h`.
    ///
    /// The prelude says it itself. A symbol and its word are definitions of
    /// one another, `meter = m` or `min = minute`, whichever comes first.
    pub fn spelled_out(&self, name: &str) -> Option<String> {
        self.word_for(name)
            .filter(|word| word.to_lowercase() != name.to_lowercase())
    }

    fn word_for(&self, name: &str) -> Option<String> {
        let alias = |def: &Def| match &def.body {
            Expr::Var(of) if def.params.is_none() => Some(of.clone()),
            _ => None,
        };
        let Some(def) = self.prelude.get(name) else {
            // Prefixed: the prefix's own word, then the unit's.
            let (power, unit) = SI_PREFIXES.iter().find_map(|(prefix, power)| {
                let unit = name.strip_prefix(prefix)?;
                self.prelude.get(unit)?.is_unit.then_some((power, unit))
            })?;
            let (prefix, _) = SI_PREFIXES
                .iter()
                .find(|(prefix, other)| other == power && prefix.chars().count() > 2)?;
            let unit = self.word_for(unit).unwrap_or_else(|| unit.to_string());
            return Some(format!("{prefix}{}", unit.to_lowercase()));
        };
        // Only a symbol needs a word, and its plural is not one.
        let length = name.chars().count();
        if length <= 4 {
            let word = self.order.iter().find(|word| {
                word.chars().count() > length
                    && !matches!(word.strip_prefix(name), Some("s" | "es"))
                    && self.prelude.get(*word).and_then(alias).as_deref() == Some(name)
            });
            if word.is_some() {
                return word.cloned();
            }
        }
        let of = alias(def).filter(|of| of != name)?;
        self.word_for(&of)
            .or_else(|| (of.chars().count() > length).then_some(of))
    }

    /// Whether the prelude defines `name`, regardless of document shadowing.
    pub fn prelude_defines(&self, name: &str) -> bool {
        self.prelude.contains_key(name)
    }
}
