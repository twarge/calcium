use super::{Arg, Expr};

impl Expr {
    /// Search immediate children in source order, short-circuiting on a match.
    fn find_child<'a, T>(&'a self, mut f: impl FnMut(&'a Expr) -> Option<T>) -> Option<T> {
        match self {
            Expr::Num(..)
            | Expr::Str(_)
            | Expr::Bool(_)
            | Expr::Var(_)
            | Expr::AiQuery
            | Expr::Error(_) => None,
            Expr::Add(items) | Expr::Mul(items) => items.iter().find_map(f),
            Expr::Matrix(rows) => rows.iter().flatten().find_map(f),
            Expr::Dict(entries) => entries.iter().find_map(|(_, v)| f(v)),
            Expr::Call(_, args) => args.iter().find_map(|a| f(&a.value)),
            Expr::Index(base, indices) => f(base).or_else(|| indices.iter().find_map(f)),
            Expr::Pow(a, b)
            | Expr::Range(a, b)
            | Expr::PlusMinus(a, b)
            | Expr::Cmp(_, a, b)
            | Expr::Logic(_, a, b)
            | Expr::Bit(_, a, b)
            | Expr::Mod(a, b)
            | Expr::Convert(a, b)
            | Expr::Relation(a, b)
            | Expr::Let(_, a, b) => f(a).or_else(|| f(b)),
            Expr::Abs(a) | Expr::Not(a) | Expr::Transpose(a) => f(a),
            Expr::Norm(a, p) => f(a).or_else(|| p.as_deref().and_then(f)),
            Expr::If(c, t, e) => f(c).or_else(|| f(t)).or_else(|| f(e)),
        }
    }

    pub(crate) fn for_each_child(&self, mut f: impl FnMut(&Expr)) {
        self.find_child(|child| {
            f(child);
            None::<()>
        });
    }

    pub(crate) fn find(&self, predicate: &impl Fn(&Expr) -> bool) -> Option<&Expr> {
        if predicate(self) {
            Some(self)
        } else {
            self.find_child(|child| child.find(predicate))
        }
    }

    pub fn first_error(&self) -> Option<&str> {
        match self.find(&|node| matches!(node, Expr::Error(_)))? {
            Expr::Error(message) => Some(message),
            _ => unreachable!(),
        }
    }

    pub fn has_error(&self) -> bool {
        self.first_error().is_some()
    }

    pub(crate) fn map_children(&self, f: impl Fn(&Expr) -> Expr + Copy) -> Expr {
        let boxed = |e: &Expr| Box::new(f(e));
        match self {
            Expr::Num(..)
            | Expr::Str(_)
            | Expr::Bool(_)
            | Expr::Var(_)
            | Expr::AiQuery
            | Expr::Error(_) => self.clone(),
            Expr::Add(items) => Expr::Add(items.iter().map(f).collect()),
            Expr::Mul(items) => Expr::Mul(items.iter().map(f).collect()),
            Expr::Pow(a, b) => Expr::Pow(boxed(a), boxed(b)),
            Expr::Range(a, b) => Expr::Range(boxed(a), boxed(b)),
            Expr::PlusMinus(a, b) => Expr::PlusMinus(boxed(a), boxed(b)),
            Expr::Convert(a, b) => Expr::Convert(boxed(a), boxed(b)),
            Expr::Relation(a, b) => Expr::Relation(boxed(a), boxed(b)),
            Expr::Mod(a, b) => Expr::Mod(boxed(a), boxed(b)),
            Expr::Cmp(op, a, b) => Expr::Cmp(*op, boxed(a), boxed(b)),
            Expr::Logic(op, a, b) => Expr::Logic(*op, boxed(a), boxed(b)),
            Expr::Bit(op, a, b) => Expr::Bit(*op, boxed(a), boxed(b)),
            Expr::Abs(a) => Expr::Abs(boxed(a)),
            Expr::Not(a) => Expr::Not(boxed(a)),
            Expr::Transpose(a) => Expr::Transpose(boxed(a)),
            Expr::Norm(a, p) => Expr::Norm(boxed(a), p.as_ref().map(|p| boxed(p))),
            Expr::If(c, t, f) => Expr::If(boxed(c), boxed(t), boxed(f)),
            Expr::Let(name, value, body) => Expr::Let(name.clone(), boxed(value), boxed(body)),
            Expr::Call(name, args) => Expr::Call(
                name.clone(),
                args.iter()
                    .map(|a| Arg {
                        name: a.name.clone(),
                        value: f(&a.value),
                    })
                    .collect(),
            ),
            Expr::Index(base, indices) => Expr::Index(boxed(base), indices.iter().map(f).collect()),
            Expr::Matrix(rows) => {
                Expr::Matrix(rows.iter().map(|row| row.iter().map(f).collect()).collect())
            }
            Expr::Dict(entries) => {
                Expr::Dict(entries.iter().map(|(k, v)| (k.clone(), f(v))).collect())
            }
        }
    }
}
