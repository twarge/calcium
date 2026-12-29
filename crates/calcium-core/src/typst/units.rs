use super::*;

impl Renderer {
    /// Whether a name reads as a unit here: the prelude says so and the
    /// document has not shadowed it — a document that defines `T` means its
    /// T, not the tesla — or the document declared it with `@unit`, in which
    /// case even its own definition reads as a derived unit. A declared
    /// symbol wins over both.
    pub(super) fn is_unit(&self, name: &str) -> bool {
        if self.symbols.contains_key(name) {
            return false;
        }
        self.declared.contains(name)
            || (!self.defined.contains(name) && self.env.is_unit_name(name))
    }

    /// A unit possibly under a power: `mA`, `Hz^2`, `sqrt(Hz)`, and any of
    /// those inverted. Returns the unit's name and its net exponent.
    pub(super) fn unit_atom(&self, expr: &Expr) -> Option<(String, Num)> {
        match expr {
            Expr::Var(name) if self.is_unit(name) => Some((name.clone(), Num::one())),
            Expr::Pow(base, exp) => {
                let outer = exp.as_num()?.clone();
                let (name, inner) = self.unit_atom(base)?;
                Some((name, inner.mul(&outer)))
            }
            Expr::Call(f, args) if f == "sqrt" && args.len() == 1 && args[0].name.is_none() => {
                let (name, inner) = self.unit_atom(&args[0].value)?;
                Some((name, inner.mul(&Num::ratio(1, 2))))
            }
            _ => None,
        }
    }

    /// A product that is nothing but a coefficient and units — a quantity —
    /// typesets as a single `#qty[...][...]` call.
    pub(super) fn try_quantity(&self, factors: &[Expr]) -> Option<String> {
        let mut coefficient: Option<&Expr> = None;
        let mut atoms: Vec<(String, Num)> = Vec::new();
        for (index, factor) in factors.iter().enumerate() {
            if let Some((name, exp)) = self.unit_atom(factor) {
                if !unit_word_like(&name) {
                    return None;
                }
                atoms.push((name, exp));
            } else if index == 0 && matches!(factor, Expr::Num(..)) {
                coefficient = Some(factor);
            } else {
                return None;
            }
        }
        if atoms.is_empty() {
            return None;
        }
        let unit = self.unit_markup(&atoms);
        let Some(coefficient) = coefficient else {
            return Some(unit);
        };
        // `1/sqrt(Hz)` already leads with a 1 inside the unit body; a
        // coefficient of exactly one would print the digit twice.
        if atoms.iter().all(|(_, exp)| exp.is_negative())
            && coefficient.as_num().is_some_and(|n| n.is_one())
        {
            return Some(unit);
        }
        // Degree and percent sit against their number, closer than the
        // quantity separator would put them.
        if atoms.len() == 1 && atoms[0].1.is_one() && tight_unit(&unit) {
            return Some(format!("{}{unit}", self.bare(coefficient)));
        }
        match self.qty_number(coefficient) {
            Some(number) => Some(format!("#qty[{number}][{}]", self.unit_body(&atoms))),
            None => Some(format!("{} thin {unit}", self.bare(coefficient))),
        }
    }

    /// A coefficient as a `#qty` number body, for numbers the fancy-units
    /// grammar can read: plain decimals and `e`-notation, where Typst's own
    /// shorthand turns `-` before a digit into the minus sign the grammar
    /// expects. Group separators and radix literals have no place in it.
    pub(super) fn qty_number(&self, coefficient: &Expr) -> Option<String> {
        match coefficient {
            Expr::Num(value, Radix::Dec | Radix::Sig(_)) => {
                let text = value.format(&self.fmt);
                text.chars()
                    .all(|c| c.is_ascii_digit() || matches!(c, '.' | 'e' | 'E' | '+' | '-'))
                    .then_some(text)
            }
            _ => None,
        }
    }

    /// One `#unit[...]` call for a set of unit atoms.
    pub(super) fn unit_markup(&self, atoms: &[(String, Num)]) -> String {
        format!("#unit[{}]", self.unit_body(atoms))
    }

    /// The body of a unit call. Division is written with a slash so the
    /// configured `per-mode` decides its face, and exponents are decimal
    /// because fancy-units panics on fraction forms like `^(1/2)`.
    pub(super) fn unit_body(&self, atoms: &[(String, Num)]) -> String {
        let piece = |(name, exp): &(String, Num)| {
            let magnitude = exp.abs();
            if magnitude.is_one() {
                name.clone()
            } else {
                format!("{name}^{}", magnitude.format(&self.fmt))
            }
        };
        let numerator: Vec<String> = atoms
            .iter()
            .filter(|(_, exp)| !exp.is_negative())
            .map(piece)
            .collect();
        let denominator: Vec<String> = atoms
            .iter()
            .filter(|(_, exp)| exp.is_negative())
            .map(piece)
            .collect();
        let mut body = if numerator.is_empty() {
            "1".to_string()
        } else {
            numerator.join(" ")
        };
        if !denominator.is_empty() {
            body.push_str(" / ");
            body.push_str(&denominator.join(" "));
        }
        body
    }
}
