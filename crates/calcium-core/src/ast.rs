//! Expression and statement trees.
//!
//! Subtraction and division are *not* represented. `a - b` is stored as
//! `Add[a, Mul[-1, b]]` and `a / b` as `Mul[a, Pow[b, -1]]`. That makes
//! `Add` and `Mul` flat, associative, commutative bags, which is what the
//! simplifier needs to collect like terms. The formatter reconstructs `-`
//! and `/` on the way out.

mod visit;

use crate::lexer::Radix;
use crate::num::Num;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Expr {
    Num(Num, Radix),
    Str(String),
    Bool(bool),
    /// A name. Undefined names are legal and simply stay symbolic — that is
    /// how units, chemical elements and free algebraic variables all work.
    Var(String),

    Add(Vec<Expr>),
    Mul(Vec<Expr>),
    Pow(Box<Expr>, Box<Expr>),

    Call(String, Vec<Arg>),
    /// `f[i]` / `m[r, c]` — indexing, always 0-based.
    Index(Box<Expr>, Vec<Expr>),

    /// Rows of columns. A vector is a matrix with one row or one column.
    Matrix(Vec<Vec<Expr>>),
    /// `lo..hi`, inclusive. Doubles as an interval for interval arithmetic.
    Range(Box<Expr>, Box<Expr>),
    /// `value ± sigma` — a measured value with a one-sigma uncertainty,
    /// propagated through calculations by first-order error analysis. One
    /// out by more one way than the other is `value ±[+over, -under]`: the
    /// sigma is then a row of two, the side over first and the side under
    /// second, with its sign (see `simplify::uncertainty_sides`).
    PlusMinus(Box<Expr>, Box<Expr>),
    Dict(Vec<(String, Expr)>),

    /// `|x|` — absolute value, vector length, or determinant depending on
    /// what `x` turns out to be.
    Abs(Box<Expr>),
    /// `||v||p` — the p-norm, defaulting to 2.
    Norm(Box<Expr>, Option<Box<Expr>>),
    /// `m^T`
    Transpose(Box<Expr>),

    Cmp(CmpOp, Box<Expr>, Box<Expr>),
    Logic(LogicOp, Box<Expr>, Box<Expr>),
    Not(Box<Expr>),
    Bit(BitOp, Box<Expr>, Box<Expr>),
    Mod(Box<Expr>, Box<Expr>),

    If(Box<Expr>, Box<Expr>, Box<Expr>),
    Let(String, Box<Expr>, Box<Expr>),

    /// `value in unit` — re-express `value` in terms of `unit`.
    Convert(Box<Expr>, Box<Expr>),
    /// An unsolved relation, `lhs == rhs`, kept as a value so a failed solve
    /// can report how far it got.
    Relation(Box<Expr>, Box<Expr>),

    /// `#?` — an unresolved AI autocomplete request.
    AiQuery,
    /// A parse or evaluation failure, carried inline so one bad line does not
    /// stop the document.
    Error(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Arg {
    /// `f(y=5)` passes `y` by name rather than position.
    pub name: Option<String>,
    pub value: Expr,
}

impl Arg {
    pub fn positional(value: Expr) -> Arg {
        Arg { name: None, value }
    }
    pub fn named(name: impl Into<String>, value: Expr) -> Arg {
        Arg {
            name: Some(name.into()),
            value,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CmpOp {
    Lt,
    Gt,
    Le,
    Ge,
    Eq,
    Ne,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LogicOp {
    And,
    Or,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BitOp {
    And,
    Or,
}

impl Expr {
    pub fn num(v: i64) -> Expr {
        Expr::Num(Num::from_i64(v), Radix::Dec)
    }

    pub fn var(name: impl Into<String>) -> Expr {
        Expr::Var(name.into())
    }

    /// Builds a product, flattening nested `Mul`s so the bag stays flat.
    /// Everything downstream — the simplifier, the formatter — assumes this.
    pub fn mul(factors: Vec<Expr>) -> Expr {
        let mut flat = Vec::with_capacity(factors.len());
        for factor in factors {
            match factor {
                Expr::Mul(inner) => flat.extend(inner),
                other => flat.push(other),
            }
        }
        match flat.len() {
            0 => Expr::num(1),
            1 => flat.pop().unwrap(),
            _ => Expr::Mul(flat),
        }
    }

    /// Builds a sum, flattening nested `Add`s.
    pub fn add(terms: Vec<Expr>) -> Expr {
        let mut flat = Vec::with_capacity(terms.len());
        for term in terms {
            match term {
                Expr::Add(inner) => flat.extend(inner),
                other => flat.push(other),
            }
        }
        match flat.len() {
            0 => Expr::num(0),
            1 => flat.pop().unwrap(),
            _ => Expr::Add(flat),
        }
    }

    pub fn as_num(&self) -> Option<&Num> {
        match self {
            Expr::Num(n, _) => Some(n),
            _ => None,
        }
    }

    pub fn is_zero(&self) -> bool {
        matches!(self, Expr::Num(n, _) if n.is_zero())
    }

    pub fn is_one(&self) -> bool {
        matches!(self, Expr::Num(n, _) if n.is_one())
    }

    /// Every distinct free name in the tree, in order of first appearance.
    /// Calca uses exactly this order to build the implicit parameter list of a
    /// definition that does not declare one.
    pub fn free_vars(&self) -> Vec<String> {
        let mut found = Vec::new();
        self.collect_vars(&mut found, &mut Vec::new());
        found
    }

    fn collect_vars(&self, found: &mut Vec<String>, bound: &mut Vec<String>) {
        let note = |name: &String, found: &mut Vec<String>| {
            if !bound.contains(name) && !found.contains(name) {
                found.push(name.clone());
            }
        };
        match self {
            Expr::Var(name) => note(name, found),
            Expr::Let(name, value, body) => {
                value.collect_vars(found, bound);
                bound.push(name.clone());
                body.collect_vars(found, bound);
                bound.pop();
            }
            _ => {
                if let Expr::Call(name, _) = self {
                    note(name, found);
                }
                self.for_each_child(|child| child.collect_vars(found, bound));
            }
        }
    }

    /// Whether `name` occurs free anywhere. Drives the solver's search for a
    /// definition that mentions the unknown.
    pub fn mentions(&self, name: &str) -> bool {
        self.free_vars().iter().any(|v| v == name)
    }
}

// ---------------------------------------------------------------------------
// Statements
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub enum Stmt {
    /// `name = body`, or `name(params) = body`.
    ///
    /// A definition is stored *unevaluated*. This is essential: redefining an
    /// input further down the document has to change the answer of a definition
    /// written above it. Definitions are closures over names resolved at use
    /// site, not values captured at definition site.
    Define {
        name: String,
        params: Option<Vec<String>>,
        body: Expr,
    },
    /// `name +=` — sums the indented definitions that follow it.
    SumDefine { name: String },
    /// A relation whose left side is not a plain name, e.g. `12x + 13y = 163`.
    /// Stored so a later `x =>` can solve it.
    Equation { lhs: Expr, rhs: Expr },
    /// A bare expression.
    Expr(Expr),
    /// `@precision = 8`, `@group = false`, `@fr-FR`.
    Directive { name: String, value: Option<Expr> },
}

/// One statement plus whether the author asked for an answer.
#[derive(Clone, Debug, PartialEq)]
pub struct Statement {
    pub stmt: Stmt,
    /// True when the source had `=>`. Only these produce output.
    pub arrow: bool,
    /// Where the arrow and its answer sit, as byte offsets into the parsed
    /// line: `(arrow start, arrow end, answer end)`. The answer runs from
    /// the arrow to the statement's `;`, a trailing comment, or the end.
    pub answer: Option<(usize, usize, usize)>,
}

impl std::ops::Neg for Expr {
    type Output = Self;
    fn neg(self) -> Self {
        // Keep a^-3 a simple literal exponent.
        match self {
            Self::Num(value, radix) => Self::Num(value.neg(), radix),
            other => Self::mul(vec![Self::num(-1), other]),
        }
    }
}

impl std::ops::Sub for Expr {
    type Output = Self;
    fn sub(self, rhs: Self) -> Self {
        Self::add(vec![self, -rhs])
    }
}

impl std::ops::Div for Expr {
    type Output = Self;
    fn div(self, rhs: Self) -> Self {
        Self::mul(vec![
            self,
            Self::Pow(Box::new(rhs), Box::new(Self::num(-1))),
        ])
    }
}

// Preserve the original constructor API for downstream callers that do not
// import the operator traits. The traits above implement the actual operations.
#[expect(
    clippy::should_implement_trait,
    reason = "compatibility aliases for implemented operators"
)]
impl Expr {
    pub fn neg(value: Self) -> Self {
        -value
    }
    pub fn sub(lhs: Self, rhs: Self) -> Self {
        lhs - rhs
    }
    pub fn div(lhs: Self, rhs: Self) -> Self {
        lhs / rhs
    }
}
