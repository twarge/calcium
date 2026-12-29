//! Recursive-descent parser.
//!
//! Two rules here are load-bearing and worth reading before changing anything:
//!
//! 1. **Implicit multiplication binds tighter than explicit.** `2x/3y` is
//!    `(2x)/(3y)` but `2*x/3*y` is `((2*x)/3)*y`. That is a real precedence
//!    level (`factor`), not a hack.
//!
//! 2. **`in` is overloaded.** It is the conversion keyword in `100 ft in m`,
//!    and it is the unit *inches* in `5 ft + 4 in`. We resolve it by
//!    lookahead: `in` converts only when followed by something that can begin
//!    an expression.

mod statements;

use crate::ast::*;

use crate::lexer::{Radix, Tok, Token, lex};
use crate::num::Num;

/// Words that never merge into a multi-word identifier.
const KEYWORDS: &[&str] = &["if", "then", "else", "let", "in", "mod", "true", "false"];

/// Expression nesting budget. A parenthesis level burns two units (one in
/// `expr`, one in `unary`), so this allows ~64 levels of `(` — far beyond
/// anything hand-written, but comfortably inside a 512 KiB stack, the macOS
/// default for secondary threads, where ~150 levels of a release build
/// overflow. Past the cap the parser answers with an error instead of
/// overflowing the stack, which `catch_unwind` at the FFI cannot catch.
const MAX_DEPTH: usize = 128;

/// The longest run of one left-associative operator that nests — `a mod b
/// mod c …`, `a | b | …`, `x[0][0]…`, `a in b in …`. These loop rather than
/// recurse, so [`MAX_DEPTH`] never sees them, yet each link is one more
/// level of a tree that evaluation, simplification and printing all walk
/// recursively — on a 512 KiB background thread in the apps.
const MAX_CHAIN: usize = 100;

const TOO_DEEP: &str = "nested too deeply";
const UNEXPECTED: &str = "unexpected input";

pub fn is_keyword(word: &str) -> bool {
    KEYWORDS.contains(&word)
}

pub struct Parser {
    tokens: Vec<Token>,
    pos: usize,
    /// Inside `|...|`, a bare `|` closes the group instead of meaning
    /// bitwise-or.
    in_abs: usize,
    /// Inside the value part of `let name = value in body`, `in` terminates
    /// the value rather than introducing a conversion.
    in_let_value: usize,
    /// Current expression nesting, checked against [`MAX_DEPTH`].
    depth: usize,
    /// Set when a chain was cut off at [`MAX_CHAIN`], so the statement
    /// loop can tell that from ordinary unparsable input.
    chain_cut: bool,
}

/// Parses one logical line, which may hold several `;`-separated statements.
pub fn parse_line(src: &str) -> Vec<Statement> {
    parse_statements(src, false)
}

pub(crate) fn parse_statements(src: &str, explicit_code: bool) -> Vec<Statement> {
    Parser {
        tokens: lex(src),
        pos: 0,
        in_abs: 0,
        in_let_value: 0,
        depth: 0,
        chain_cut: false,
    }
    .statements(explicit_code)
}

/// Parses a single expression. Convenience for tests and for the solver.
pub fn parse_expr(src: &str) -> Expr {
    let mut parser = Parser {
        tokens: lex(src),
        pos: 0,
        in_abs: 0,
        in_let_value: 0,
        depth: 0,
        chain_cut: false,
    };
    let expr = parser.expr();
    if !parser.at_end() {
        return Expr::Error(format!("unexpected trailing input in {src:?}"));
    }
    expr
}

impl Parser {
    // -- token helpers ------------------------------------------------------

    fn peek(&self) -> &Tok {
        &self.tokens[self.pos.min(self.tokens.len() - 1)].tok
    }

    fn peek_at(&self, n: usize) -> &Tok {
        &self.tokens[(self.pos + n).min(self.tokens.len() - 1)].tok
    }

    fn space_before(&self) -> bool {
        self.tokens[self.pos.min(self.tokens.len() - 1)].space_before
    }

    fn at_end(&self) -> bool {
        matches!(self.peek(), Tok::Eof)
    }

    fn bump(&mut self) -> Tok {
        let tok = self.tokens[self.pos.min(self.tokens.len() - 1)].tok.clone();
        if self.pos < self.tokens.len() - 1 {
            self.pos += 1;
        }
        tok
    }

    fn eat(&mut self, want: &Tok) -> bool {
        if self.peek() == want {
            self.bump();
            true
        } else {
            false
        }
    }

    fn peek_word(&self) -> Option<&str> {
        match self.peek() {
            Tok::Word(w) => Some(w.as_str()),
            _ => None,
        }
    }

    /// True when the token at `n` could start a primary expression.
    fn starts_primary_at(&self, n: usize) -> bool {
        match self.peek_at(n) {
            Tok::Word(w) => !is_keyword(w) || matches!(w.as_str(), "if" | "let" | "true" | "false"),
            other => other.starts_primary(),
        }
    }

    /// Decides whether the `in` at the cursor is the conversion keyword.
    fn in_is_conversion(&self) -> bool {
        if self.in_let_value > 0 {
            return false;
        }
        self.peek_word() == Some("in") && self.starts_primary_at(1)
    }

    // -- expressions --------------------------------------------------------

    /// Every bracketing construct re-enters here, so this is where nesting
    /// depth is charged. At the cap it consumes nothing and returns an error;
    /// each caller either sees its closing delimiter missing or resynchronizes
    /// at the statement level.
    fn expr(&mut self) -> Expr {
        if self.depth >= MAX_DEPTH {
            return Expr::Error(TOO_DEEP.to_string());
        }
        self.depth += 1;
        let expr = self.conversion();
        self.depth -= 1;
        expr
    }

    fn conversion(&mut self) -> Expr {
        let mut lhs = self.logic_or();
        let mut links = 0;
        while self.in_is_conversion() {
            links += 1;
            if links > MAX_CHAIN {
                return self.cut_off();
            }
            self.bump();
            let unit = self.logic_or();
            lhs = Expr::Convert(Box::new(lhs), Box::new(unit));
        }
        lhs
    }

    fn logic_or(&mut self) -> Expr {
        let mut lhs = self.logic_and();
        let mut links = 0;
        while self.in_abs == 0 && matches!(self.peek(), Tok::PipePipe) {
            links += 1;
            if links > MAX_CHAIN {
                return self.cut_off();
            }
            self.bump();
            let rhs = self.logic_and();
            lhs = Expr::Logic(LogicOp::Or, Box::new(lhs), Box::new(rhs));
        }
        lhs
    }

    fn logic_and(&mut self) -> Expr {
        let mut lhs = self.bit_or();
        let mut links = 0;
        while self.eat(&Tok::AmpAmp) {
            links += 1;
            if links > MAX_CHAIN {
                return self.cut_off();
            }
            let rhs = self.bit_or();
            lhs = Expr::Logic(LogicOp::And, Box::new(lhs), Box::new(rhs));
        }
        lhs
    }

    fn bit_or(&mut self) -> Expr {
        let mut lhs = self.bit_and();
        let mut links = 0;
        while self.in_abs == 0 && matches!(self.peek(), Tok::Pipe) {
            links += 1;
            if links > MAX_CHAIN {
                return self.cut_off();
            }
            self.bump();
            let rhs = self.bit_and();
            lhs = Expr::Bit(BitOp::Or, Box::new(lhs), Box::new(rhs));
        }
        lhs
    }

    fn bit_and(&mut self) -> Expr {
        let mut lhs = self.comparison();
        let mut links = 0;
        while self.eat(&Tok::Amp) {
            links += 1;
            if links > MAX_CHAIN {
                return self.cut_off();
            }
            let rhs = self.comparison();
            lhs = Expr::Bit(BitOp::And, Box::new(lhs), Box::new(rhs));
        }
        lhs
    }

    fn comparison(&mut self) -> Expr {
        let lhs = self.range();
        let op = match self.peek() {
            Tok::Lt => CmpOp::Lt,
            Tok::Gt => CmpOp::Gt,
            Tok::LtEq => CmpOp::Le,
            Tok::GtEq => CmpOp::Ge,
            Tok::EqEq => CmpOp::Eq,
            Tok::NotEq => CmpOp::Ne,
            _ => return lhs,
        };
        self.bump();
        let rhs = self.range();
        Expr::Cmp(op, Box::new(lhs), Box::new(rhs))
    }

    fn range(&mut self) -> Expr {
        let lhs = self.additive();
        if self.eat(&Tok::DotDot) {
            let rhs = self.additive();
            return Expr::Range(Box::new(lhs), Box::new(rhs));
        }
        lhs
    }

    fn additive(&mut self) -> Expr {
        let mut terms = vec![self.term()];
        loop {
            if self.eat(&Tok::Plus) {
                terms.push(self.term());
            } else if self.eat(&Tok::Minus) {
                terms.push(Expr::neg(self.term()));
            } else if self.eat(&Tok::PlusMinus) {
                // A `±` not fused with a literal (see `primary`) reads like
                // `+` and `-`: everything summed so far is the centre, and
                // the next term is the sigma — `2*x ± dx` is (2x) ± dx.
                let sigma = self.term();
                let centre = Expr::add(std::mem::take(&mut terms));
                terms.push(Expr::PlusMinus(Box::new(centre), Box::new(sigma)));
            } else {
                break;
            }
        }
        Expr::add(terms)
    }

    /// Explicit `*`, `/` and `mod`, left-associative.
    fn term(&mut self) -> Expr {
        let mut lhs = self.factor();
        let mut mods = 0;
        loop {
            if self.eat(&Tok::Star) {
                let rhs = self.factor();
                lhs = Expr::mul(vec![lhs, rhs]);
            } else if self.eat(&Tok::Slash) {
                let rhs = self.factor();
                lhs = Expr::div(lhs, rhs);
            } else if self.peek_word() == Some("mod") {
                mods += 1;
                if mods > MAX_CHAIN {
                    return self.cut_off();
                }
                self.bump();
                let rhs = self.factor();
                lhs = Expr::Mod(Box::new(lhs), Box::new(rhs));
            } else {
                break;
            }
        }
        lhs
    }

    /// Juxtaposition: `2x`, `100 ft`, `6.25 height`. Binds tighter than `*`
    /// and `/`, which is what makes `2x/3y` mean `(2x)/(3y)`.
    fn factor(&mut self) -> Expr {
        let mut parts = vec![self.unary()];
        loop {
            // `in` here is either the conversion keyword (stop) or the unit
            // "inches" (keep going).
            if self.peek_word() == Some("in") {
                if self.in_is_conversion() || self.in_let_value > 0 {
                    break;
                }
                self.bump();
                parts.push(Expr::var("in"));
                continue;
            }
            if !self.starts_primary_now() {
                break;
            }
            // A depth-capped `unary` errors without consuming; pushing on
            // regardless would loop here forever.
            let before = self.pos;
            let part = self.unary();
            if self.pos == before {
                break;
            }
            parts.push(part);
        }
        Expr::mul(parts)
    }

    /// Whether the cursor sits on something that continues a juxtaposition.
    /// A leading `-` does not: `2 - 3` is subtraction, never `2 * (-3)`.
    fn starts_primary_now(&self) -> bool {
        match self.peek() {
            Tok::Word(w) => !is_keyword(w) || matches!(w.as_str(), "if" | "let" | "true" | "false"),
            Tok::Num(..) | Tok::Str(_) | Tok::LParen | Tok::LBracket | Tok::LBrace => true,
            _ => false,
        }
    }

    /// Also charged against [`MAX_DEPTH`]: `-` chains and `^` towers recurse
    /// through here without ever passing `expr`.
    fn unary(&mut self) -> Expr {
        if self.depth >= MAX_DEPTH {
            return Expr::Error(TOO_DEEP.to_string());
        }
        self.depth += 1;
        let expr = if self.eat(&Tok::Minus) {
            Expr::neg(self.unary())
        } else if self.eat(&Tok::Plus) {
            self.unary()
        } else if self.eat(&Tok::Bang) {
            Expr::Not(Box::new(self.unary()))
        } else {
            self.power()
        };
        self.depth -= 1;
        expr
    }

    fn power(&mut self) -> Expr {
        let base = self.postfix();
        if self.eat(&Tok::Caret) {
            // `m^T` is transposition, not exponentiation by a variable T.
            if self.peek_word() == Some("T") && !self.starts_primary_at(1) {
                self.bump();
                return Expr::Transpose(Box::new(base));
            }
            let exp = self.unary();
            return Expr::Pow(Box::new(base), Box::new(exp));
        }
        base
    }

    fn postfix(&mut self) -> Expr {
        let mut base = self.primary();
        // Indexing must be tight: `mat[0]` indexes, `2 [1,2]` scales a matrix.
        let mut links = 0;
        while matches!(self.peek(), Tok::LBracket) && !self.space_before() {
            links += 1;
            if links > MAX_CHAIN {
                return self.cut_off();
            }
            self.bump();
            let mut indices = Vec::new();
            if !matches!(self.peek(), Tok::RBracket) {
                loop {
                    indices.push(self.expr());
                    if self.eat(&Tok::Comma) {
                        continue;
                    }
                    break;
                }
            }
            if !self.eat(&Tok::RBracket) {
                return Expr::Error("expected ']'".to_string());
            }
            base = Expr::Index(Box::new(base), indices);
        }
        base
    }

    /// Merges consecutive non-keyword words into one name: `mass of earth`.
    ///
    /// A run that has already started may also absorb numbers, so `item 1` and
    /// `Sep 3 2013` are single names. To keep `10 m` multiplication intact, a
    /// number is only absorbed when another name-ish token or an `=` follows
    /// it — `a 5 + b` stays a product.
    fn identifier(&mut self) -> String {
        let mut parts = Vec::new();
        loop {
            if !parts.is_empty() {
                if let Tok::Num(value, Radix::Dec) = self.peek().clone() {
                    let followed_by_name = matches!(
                        self.peek_at(1),
                        Tok::Word(_) | Tok::Num(..) | Tok::Eq | Tok::PlusEq
                    );
                    if followed_by_name && value.is_integer() && !value.is_negative() {
                        self.bump();
                        parts.push(value.to_string().replace(',', ""));
                        continue;
                    }
                }
            }
            let Tok::Word(w) = self.peek().clone() else {
                break;
            };
            if !parts.is_empty() && is_keyword(&w) {
                break;
            }
            // A symbol like `$` or `°` stands alone rather than gluing to a
            // following word, so `$ price` is not one identifier.
            let symbolic = !w
                .chars()
                .next()
                .map(|c| c.is_alphabetic() || c == '_')
                .unwrap_or(false);
            if symbolic && !parts.is_empty() {
                break;
            }
            self.bump();
            parts.push(w.clone());
            if symbolic {
                break;
            }
        }
        parts.join(" ")
    }

    fn primary(&mut self) -> Expr {
        match self.peek().clone() {
            Tok::Num(value, radix) => {
                self.bump();
                // `number ± number` is a single measured quantity, fused at
                // the highest precedence: `2 ± 0.1 mm` takes the unit whole,
                // `4 * 2 ± 0.1` scales the whole measurement, and
                // `2 ± 0.1 ^ 2` squares it.
                if self.peek() == &Tok::PlusMinus {
                    if let Tok::Num(sigma, sigma_radix) = self.peek_at(1).clone() {
                        self.bump();
                        self.bump();
                        return Expr::PlusMinus(
                            Box::new(Expr::Num(value, radix)),
                            Box::new(Expr::Num(sigma, sigma_radix)),
                        );
                    }
                    // `number ±[+over, -under]` fuses the same way: out by
                    // more one way than the other, and still one quantity.
                    if self.peek_at(1) == &Tok::LBracket {
                        self.bump();
                        let sides = self.matrix();
                        return Expr::PlusMinus(Box::new(Expr::Num(value, radix)), Box::new(sides));
                    }
                }
                Expr::Num(value, radix)
            }
            Tok::Str(s) => {
                self.bump();
                Expr::Str(s)
            }
            Tok::HashQuestion => {
                self.bump();
                Expr::AiQuery
            }
            Tok::LParen => {
                self.bump();
                let saved_abs = std::mem::replace(&mut self.in_abs, 0);
                let saved_let = std::mem::replace(&mut self.in_let_value, 0);
                let inner = self.expr();
                self.in_abs = saved_abs;
                self.in_let_value = saved_let;
                if !self.eat(&Tok::RParen) {
                    return Expr::Error("expected ')'".to_string());
                }
                inner
            }
            Tok::LBracket => self.matrix(),
            Tok::LBrace => self.dict(),
            Tok::Pipe => {
                self.bump();
                self.in_abs += 1;
                let inner = self.expr();
                self.in_abs -= 1;
                if !self.eat(&Tok::Pipe) {
                    return Expr::Error("expected '|'".to_string());
                }
                Expr::Abs(Box::new(inner))
            }
            Tok::PipePipe => {
                self.bump();
                self.in_abs += 1;
                let inner = self.expr();
                self.in_abs -= 1;
                if !self.eat(&Tok::PipePipe) {
                    return Expr::Error("expected '||'".to_string());
                }
                // An immediately adjacent number is the norm's order.
                let p = match (self.peek().clone(), self.space_before()) {
                    (Tok::Num(v, radix), false) => {
                        self.bump();
                        Some(Box::new(Expr::Num(v, radix)))
                    }
                    _ => None,
                };
                Expr::Norm(Box::new(inner), p)
            }
            Tok::Word(w) => match w.as_str() {
                "true" => {
                    self.bump();
                    Expr::Bool(true)
                }
                "false" => {
                    self.bump();
                    Expr::Bool(false)
                }
                "if" => self.if_expr(),
                "let" => self.let_expr(),
                _ => self.name_or_call(),
            },
            // A statement terminator here means the expression simply ran
            // out. Do *not* consume it: the caller still has to see the `=>`,
            // or a line the author asked for an answer on gets none at all.
            Tok::Arrow | Tok::Semi | Tok::Eof => Expr::Error("expected a value".to_string()),
            Tok::Invalid(message) => {
                self.bump();
                Expr::Error(message)
            }
            other => {
                self.bump();
                Expr::Error(format!("unexpected {other:?}"))
            }
        }
    }

    fn if_expr(&mut self) -> Expr {
        self.bump(); // if
        let cond = self.expr();
        if self.peek_word() != Some("then") {
            return Expr::Error("expected 'then'".to_string());
        }
        self.bump();
        let then_branch = self.expr();
        if self.peek_word() != Some("else") {
            return Expr::Error("expected 'else'".to_string());
        }
        self.bump();
        let else_branch = self.expr();
        Expr::If(Box::new(cond), Box::new(then_branch), Box::new(else_branch))
    }

    fn let_expr(&mut self) -> Expr {
        self.bump(); // let
        let name = self.identifier();
        if !self.eat(&Tok::Eq) {
            return Expr::Error("expected '=' in let".to_string());
        }
        self.in_let_value += 1;
        let value = self.expr();
        self.in_let_value -= 1;
        if self.peek_word() != Some("in") {
            return Expr::Error("expected 'in' after let value".to_string());
        }
        self.bump();
        let body = self.expr();
        Expr::Let(name, Box::new(value), Box::new(body))
    }

    fn name_or_call(&mut self) -> Expr {
        let name = self.identifier();
        if matches!(self.peek(), Tok::LParen) {
            self.bump();
            let mut args = Vec::new();
            if !matches!(self.peek(), Tok::RParen) {
                loop {
                    args.push(self.argument());
                    if self.eat(&Tok::Comma) {
                        continue;
                    }
                    break;
                }
            }
            if !self.eat(&Tok::RParen) {
                return Expr::Error(format!("expected ')' closing call to {name}"));
            }
            return Expr::Call(name, args);
        }
        Expr::Var(name)
    }

    /// `f(x)` positionally, or `f(y=5)` by name.
    fn argument(&mut self) -> Arg {
        let checkpoint = self.pos;
        if self.peek_word().is_some() {
            let name = self.identifier();
            if matches!(self.peek(), Tok::Eq) {
                self.bump();
                let saved_abs = std::mem::replace(&mut self.in_abs, 0);
                let saved_let = std::mem::replace(&mut self.in_let_value, 0);
                let value = self.expr();
                self.in_abs = saved_abs;
                self.in_let_value = saved_let;
                return Arg::named(name, value);
            }
            self.pos = checkpoint;
        }
        let saved_abs = std::mem::replace(&mut self.in_abs, 0);
        let saved_let = std::mem::replace(&mut self.in_let_value, 0);
        let value = self.expr();
        self.in_abs = saved_abs;
        self.in_let_value = saved_let;
        Arg::positional(value)
    }

    /// `[a, b; c, d]` — `,` separates columns, `;` separates rows.
    fn matrix(&mut self) -> Expr {
        self.bump(); // '['
        let saved_abs = std::mem::replace(&mut self.in_abs, 0);
        let saved_let = std::mem::replace(&mut self.in_let_value, 0);
        let mut rows = Vec::new();
        let mut row = Vec::new();
        if !matches!(self.peek(), Tok::RBracket) {
            loop {
                row.push(self.expr());
                if self.eat(&Tok::Comma) {
                    continue;
                }
                if self.eat(&Tok::Semi) {
                    rows.push(std::mem::take(&mut row));
                    continue;
                }
                break;
            }
        }
        self.in_abs = saved_abs;
        self.in_let_value = saved_let;
        if !row.is_empty() {
            rows.push(row);
        }
        if !self.eat(&Tok::RBracket) {
            return Expr::Error("expected ']'".to_string());
        }
        // Every row the same width. `[1, 2; 3` is the ordinary half-typed
        // state of a matrix, and everything downstream indexes by row 0.
        if rows.iter().any(|row| row.len() != rows[0].len()) {
            return Expr::Error("matrix rows differ in length".to_string());
        }
        Expr::Matrix(rows)
    }

    fn dict(&mut self) -> Expr {
        self.bump(); // '{'
        let mut entries = Vec::new();
        if !matches!(self.peek(), Tok::RBrace) {
            loop {
                let key = match self.peek().clone() {
                    Tok::Word(_) => self.identifier(),
                    Tok::Str(s) => {
                        self.bump();
                        s
                    }
                    _ => return Expr::Error("expected dictionary key".to_string()),
                };
                if !self.eat(&Tok::Colon) {
                    return Expr::Error("expected ':' in dictionary".to_string());
                }
                entries.push((key, self.expr()));
                if self.eat(&Tok::Comma) {
                    continue;
                }
                break;
            }
        }
        if !self.eat(&Tok::RBrace) {
            return Expr::Error("expected '}'".to_string());
        }
        Expr::Dict(entries)
    }
}

/// Convenience for building a numeric literal in tests.
pub fn n(v: i64) -> Expr {
    Expr::Num(Num::from_i64(v), Radix::Dec)
}

#[cfg(test)]
mod tests;
