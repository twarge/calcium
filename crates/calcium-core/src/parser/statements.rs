use super::*;

impl Parser {
    // -- statements ---------------------------------------------------------

    pub(super) fn statements(&mut self, explicit_code: bool) -> Vec<Statement> {
        let mut out = Vec::new();
        loop {
            while self.eat(&Tok::Semi) {}
            if self.at_end() {
                break;
            }
            let first = self.pos;
            out.push(self.statement());
            if !matches!(self.peek(), Tok::Semi | Tok::Eof) {
                // Unconsumed junk: record it and resynchronize at the next `;`.
                // Explicitly indented code reports an invalid expression at
                // its arrow, but only where that writes over nothing the
                // author wrote: indented prose mentions `=>` too. Ambiguous
                // prose stays silent unless a parser limit interrupted a
                // calculation.
                let start = self.pos;
                let mut depth = 0i32;
                let mut answer = None;
                let mut arrow = start;
                loop {
                    match self.peek() {
                        Tok::Eof => break,
                        Tok::Arrow => {
                            arrow = self.pos;
                            answer = self.take_arrow();
                            break;
                        }
                        Tok::LParen | Tok::LBracket | Tok::LBrace => depth += 1,
                        Tok::RParen | Tok::RBracket | Tok::RBrace => depth -= 1,
                        Tok::Semi if depth <= 0 => break,
                        _ => {}
                    }
                    self.bump();
                }
                if self.pos == start {
                    self.bump();
                }
                if let Some(last) = out.last_mut() {
                    let truncated = std::mem::take(&mut self.chain_cut);
                    if truncated {
                        last.stmt = Stmt::Expr(Expr::Error(TOO_DEEP.to_string()));
                    } else if !matches!(last.stmt, Stmt::Expr(Expr::Error(_))) {
                        last.stmt = Stmt::Expr(Expr::Error(UNEXPECTED.to_string()));
                    }
                    let claimed =
                        truncated || explicit_code && self.may_report(first, arrow, &last.stmt);
                    if claimed && answer.is_some() {
                        last.arrow = true;
                        last.answer = answer;
                    }
                }
            }
        }
        out
    }

    /// Whether an invalid statement, from token `first` to here, may have its
    /// error written after its `arrow`: over nothing, over that same error,
    /// or in a line without a word in it, which no prose is.
    fn may_report(&self, first: usize, arrow: usize, stmt: &Stmt) -> bool {
        let after = &self.tokens[arrow + 1..self.pos];
        let written = |message: &str| {
            let words = lex(message);
            let words = words.iter().filter(|token| token.tok != Tok::Eof);
            words
                .map(|token| &token.tok)
                .eq(after.iter().map(|token| &token.tok))
        };
        after.is_empty()
            || matches!(stmt, Stmt::Expr(Expr::Error(message)) if written(message))
            || written(UNEXPECTED)
            || !self.tokens[first..self.pos].iter().any(|token| {
                matches!(
                    token.tok,
                    Tok::Word(_)
                        | Tok::Str(_)
                        | Tok::Directive(_)
                        | Tok::HashQuestion
                        | Tok::Invalid(_)
                )
            })
    }

    fn statement(&mut self) -> Statement {
        if let Tok::Directive(name) = self.peek().clone() {
            self.bump();
            let value = if self.eat(&Tok::Eq) {
                Some(self.expr())
            } else {
                None
            };
            let answer = self.take_arrow();
            return Statement {
                stmt: Stmt::Directive { name, value },
                arrow: answer.is_some(),
                answer,
            };
        }

        // `name +=` — a summing definition.
        let checkpoint = self.pos;
        if self.peek_word().is_some() {
            let name = self.identifier();
            if self.eat(&Tok::PlusEq) {
                let answer = self.take_arrow();
                return Statement {
                    stmt: Stmt::SumDefine { name },
                    arrow: answer.is_some(),
                    answer,
                };
            }
            self.pos = checkpoint;
        }

        // `name = body` / `name(params) = body`, versus a bare expression or a
        // general equation.
        if let Some(stmt) = self.try_definition() {
            let answer = self.take_arrow();
            return Statement {
                stmt,
                arrow: answer.is_some(),
                answer,
            };
        }

        let lhs = self.expr();
        if self.eat(&Tok::Eq) {
            let rhs = self.expr();
            let answer = self.take_arrow();
            return Statement {
                stmt: Stmt::Equation { lhs, rhs },
                arrow: answer.is_some(),
                answer,
            };
        }
        let answer = self.take_arrow();
        Statement {
            stmt: Stmt::Expr(lhs),
            arrow: answer.is_some(),
            answer,
        }
    }

    /// Recognizes `name = ...` and `name(a, b) = ...`, rewinding if the line
    /// turns out to be something else (`12x + 13y = 163`).
    fn try_definition(&mut self) -> Option<Stmt> {
        let checkpoint = self.pos;
        self.peek_word()?;
        let name = self.identifier();
        // `in` is the one keyword that is also a real unit name (inches), and
        // the prelude has to be able to define it.
        if is_keyword(&name) && name != "in" {
            self.pos = checkpoint;
            return None;
        }

        let mut params = None;
        if matches!(self.peek(), Tok::LParen) {
            let save = self.pos;
            self.bump();
            let mut names = Vec::new();
            let mut ok = true;
            if !matches!(self.peek(), Tok::RParen) {
                loop {
                    if self.peek_word().is_none() {
                        ok = false;
                        break;
                    }
                    names.push(self.identifier());
                    if self.eat(&Tok::Comma) {
                        continue;
                    }
                    break;
                }
            }
            if ok && self.eat(&Tok::RParen) && matches!(self.peek(), Tok::Eq) {
                params = Some(names);
            } else {
                self.pos = save;
                self.pos = checkpoint;
                return None;
            }
        }

        if !matches!(self.peek(), Tok::Eq) {
            self.pos = checkpoint;
            return None;
        }
        self.bump(); // '='
        let body = self.expr();
        Some(Stmt::Define { name, params, body })
    }

    /// Consumes a trailing `=>` plus whatever stale result text follows it.
    /// The result is always regenerated, never trusted.
    /// The error for a chain past [`MAX_CHAIN`], noted for `statements`.
    pub(super) fn cut_off(&mut self) -> Expr {
        self.chain_cut = true;
        Expr::Error(TOO_DEEP.to_string())
    }

    fn take_arrow(&mut self) -> Option<(usize, usize, usize)> {
        if !matches!(self.peek(), Tok::Arrow) {
            return None;
        }
        let (start, end) = (self.tokens[self.pos].start, self.tokens[self.pos].end);
        self.bump();
        self.skip_to_statement_end();
        // The `;` that ends the statement, or where the line's code ends.
        Some((start, end, self.tokens[self.pos].start))
    }

    /// Skips to the next top-level `;`, tracking bracket depth so the `;`
    /// inside a matrix result like `[1, 3; 2, 4]` does not fool us.
    fn skip_to_statement_end(&mut self) {
        let mut depth = 0i32;
        loop {
            match self.peek() {
                Tok::Eof => break,
                Tok::LParen | Tok::LBracket | Tok::LBrace => depth += 1,
                Tok::RParen | Tok::RBracket | Tok::RBrace => depth -= 1,
                Tok::Semi if depth <= 0 => break,
                _ => {}
            }
            self.bump();
        }
    }
}
