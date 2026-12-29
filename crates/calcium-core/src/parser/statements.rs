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
            out.push(self.statement());
            if !matches!(self.peek(), Tok::Semi | Tok::Eof) {
                // Unconsumed junk: record it and resynchronize at the next `;`.
                // Explicitly indented code must report an invalid expression
                // at its arrow. Keep ambiguous prose silent unless a parser
                // limit interrupted a calculation.
                let start = self.pos;
                let mut depth = 0i32;
                let mut answer = None;
                loop {
                    match self.peek() {
                        Tok::Eof => break,
                        Tok::Arrow => {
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
                        last.stmt = Stmt::Expr(Expr::Error("unexpected input".to_string()));
                    }
                    if (truncated || explicit_code) && answer.is_some() {
                        last.arrow = true;
                        last.answer = answer;
                    }
                }
            }
        }
        out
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
