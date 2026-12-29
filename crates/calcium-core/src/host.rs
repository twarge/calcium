//! Calcium inside another application.
//!
//! An application that keeps Calcium documents of its own — a CAD program
//! whose dimensions follow named values, say — needs more of the engine than
//! a document worked out on its own:
//!
//! * **Documents read inside one another.** A [`Workspace`] holds scopes, each
//!   read inside the one before it or inside none: a drawing's values inside a
//!   part's inside the document's. A scope sees the definitions around it and
//!   may define a name again, and because a definition is kept unevaluated,
//!   whatever the outer scope worked out from that name follows the inner one
//!   there.
//! * **Names the application supplies** ([`Supplied`]): read by the documents
//!   and never defined by them — what a model measures of itself, `volume of
//!   Peg`. One the application cannot give yet is known, with why.
//! * **Calculations the application keeps** outside any document — the text of
//!   a number field — worked out in a scope as a number of a unit, with how
//!   far over and under it may be where its values say what they may be
//!   ([`Workspace::calculations`]), or written out as an answer would be
//!   ([`Workspace::written_out`]).
//! * **The mistakes a symbolic calculator lets pass** and an application
//!   cannot: a name nothing defines, which Calcium leaves a symbol, and a value
//!   defined in terms of itself ([`NameReport::error`]); a name that takes a
//!   unit's place, or has the word `in` in it.
//! * **Editor services in a scope**: answers written in as the scope has them
//!   ([`Workspace::rewrite`]) and completions that know the names around it
//!   ([`Workspace::completions`]), and the name at a place in a line
//!   ([`name_at`]).
//! * **Refactoring across all of it**: a name changed in every document and in
//!   every calculation the application keeps ([`rename`]), and a number written
//!   back into a definition in the definition's own unit ([`set_number`]).

mod editing;

use std::collections::{HashMap, HashSet};

use crate::ast::{Expr, Stmt};
pub use editing::{Renamed, name_at, rename, set_number};

use crate::doc::{self, Answer, BlockKind, Completion};
use crate::eval::Env;
use crate::lexer::{Tok, lex};
use crate::parser::{is_keyword, parse_line};
use crate::table::{self, Part};

/// A name the application supplies to every scope of a [`Workspace`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Supplied {
    /// What to call it: the first of these that can be a name, is not one of
    /// Calcium's own, and is not taken by a name supplied before it. The
    /// later ones are for a label that cannot be a name as it stands.
    pub names: Vec<String>,
    /// What it is, as Calcium would be told (`1963.5 mm^3`), or why it is
    /// not known.
    pub value: Result<String, String>,
}

/// A supplied name, as the workspace took it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SuppliedReport {
    pub name: String,
    /// What it comes to, as Calcium writes an answer, or why it is not known.
    pub value: Result<String, String>,
}

/// What a definition takes the place of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shadow {
    /// A unit or a constant of Calcium's, which no longer means what it did
    /// in that text: `m = 3` is the end of the metre.
    Builtin,
    /// A value of a scope around this one.
    Outer,
    /// A name the application supplies, which this scope says for itself.
    Supplied,
}

/// A value a scope defines.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NameReport {
    pub name: String,
    /// The line it is defined on, from 0: the last, when there are several.
    pub line: usize,
    /// What it comes to, as Calcium writes an answer.
    pub value: String,
    /// The values of this scope and those around it, and the supplied names,
    /// that it is worked out from directly.
    pub uses: Vec<String>,
    pub shadows: Option<Shadow>,
    /// Whether it is a number, alone or of a unit, and not a calculation:
    /// what [`set_number`] can write to.
    pub plain: bool,
    /// Why it comes to nothing, when it does.
    pub error: Option<String>,
}

/// A value of a scope around this one, as it comes out in this one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Inherited {
    pub name: String,
    pub value: String,
}

/// Something wrong with a line that is not a value's to say.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    pub line: usize,
    pub message: String,
}

/// What a scope's text comes to.
#[derive(Clone, Debug, Default)]
pub struct ScopeReport {
    /// What it defines, in the order first defined.
    pub names: Vec<NameReport>,
    /// The values of the scopes around it that it has not defined again,
    /// outermost and earliest first, each as it comes out here.
    pub inherited: Vec<Inherited>,
    /// The answers of its `=>` lines, worked out in the scope.
    pub answers: Vec<Answer>,
    pub problems: Vec<Problem>,
}

/// A calculation the application keeps, worked out in a scope.
#[derive(Clone, Debug, PartialEq)]
pub struct Calculation {
    /// The number it comes to in the unit asked for, or why it comes to none.
    pub value: Result<f64, String>,
    /// How far over and under that it may be, in the same unit, when it
    /// comes to a measured value: `(0.1, 0.1)` for `5 ± 0.1`, `(0.1, 0)`
    /// for `5 ±[+0.1, -0]`, as carried through from whatever it was worked
    /// out from. None for a number that is exact.
    pub uncertainty: Option<(f64, f64)>,
    /// The values it mentions that the scope knows.
    pub uses: Vec<String>,
    /// The first supplied name it reaches, itself or through the values it
    /// is worked out from: an application may refuse to set from it what
    /// the name was measured from.
    pub supplied: Option<String>,
}

/// One scope, read.
#[derive(Clone)]
struct Scope {
    text: String,
    env: Env,
    /// Every value defined in it or around it, and every supplied name known.
    known: HashSet<String>,
    /// The values defined in it or around it, outermost and earliest first.
    order: Vec<String>,
    /// How each of those is defined, as this scope has it.
    defs: HashMap<String, Expr>,
    /// The supplied names it has not said for itself.
    supplied: HashSet<String>,
    /// Those of them that are not known, with why.
    missing: HashMap<String, String>,
}

/// Documents read inside one another, with the names an application
/// supplies. See the module's comment.
#[derive(Clone)]
pub struct Workspace {
    prelude: Env,
    base: Env,
    supplied: Vec<SuppliedReport>,
    supplied_names: HashSet<String>,
    supplied_known: HashSet<String>,
    missing: HashMap<String, String>,
    scopes: Vec<Scope>,
    reports: Vec<ScopeReport>,
}

impl Workspace {
    /// A workspace with no scopes yet, in which every scope will see
    /// `supplied`. A supplied name that cannot be had is left out.
    pub fn new(supplied: &[Supplied]) -> Workspace {
        let prelude = Env::with_prelude();
        let mut base = prelude.clone();
        let mut reports = Vec::new();
        let mut names = HashSet::new();
        let mut known = HashSet::new();
        let mut missing = HashMap::new();
        let mut source = String::new();
        for asked in supplied {
            let Some(name) = asked.names.iter().find(|name| {
                is_name(name) && !is_builtin(&prelude, name) && !names.contains(*name)
            }) else {
                continue;
            };
            names.insert(name.clone());
            match &asked.value {
                Ok(text) => {
                    source.push_str(&format!("    {name} = {text}\n"));
                    known.insert(name.clone());
                    reports.push(SuppliedReport {
                        name: name.clone(),
                        value: Ok(String::new()),
                    });
                }
                Err(why) => {
                    missing.insert(name.clone(), why.clone());
                    reports.push(SuppliedReport {
                        name: name.clone(),
                        value: Err(why.clone()),
                    });
                }
            }
        }
        // All of them read at once: a model of many bodies has many.
        if !source.is_empty() {
            doc::evaluate_in(&source, &mut base);
            for report in reports.iter_mut().filter(|report| report.value.is_ok()) {
                report.value = Ok(shown(&base.eval(&Expr::var(&report.name)), &base));
            }
        }
        Workspace {
            prelude,
            base,
            supplied: reports,
            supplied_names: names,
            supplied_known: known,
            missing,
            scopes: Vec::new(),
            reports: Vec::new(),
        }
    }

    /// The supplied names, as they were taken.
    pub fn supplied(&self) -> &[SuppliedReport] {
        &self.supplied
    }

    /// How many scopes have been read.
    pub fn len(&self) -> usize {
        self.scopes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.scopes.is_empty()
    }

    /// Reads `text` as a scope inside `parent` — one read before it — or
    /// inside none, and gives its place.
    pub fn read(&mut self, text: &str, parent: Option<usize>) -> Result<usize, String> {
        let parent = match parent {
            Some(parent) if parent < self.scopes.len() => Some(&self.scopes[parent]),
            Some(_) => return Err("A scope's parent comes before it.".into()),
            None => None,
        };
        let mut env = parent.map_or_else(|| self.base.clone(), |p| p.env.clone());
        let outer: HashSet<String> =
            parent.map_or_else(|| self.supplied_known.clone(), |p| p.known.clone());
        let mut defs = parent.map(|p| p.defs.clone()).unwrap_or_default();
        let mut supplied =
            parent.map_or_else(|| self.supplied_names.clone(), |p| p.supplied.clone());
        let mut missing = parent.map_or_else(|| self.missing.clone(), |p| p.missing.clone());
        let mut order: Vec<String> = parent.map(|p| p.order.clone()).unwrap_or_default();
        let mut report = ScopeReport::default();

        // What it defines, and where.
        let mut defined: Vec<(String, usize, Expr)> = Vec::new();
        for block in doc::split_blocks(text) {
            if block.kind != BlockKind::Code {
                continue;
            }
            let joined = block
                .lines
                .iter()
                .map(|l| l.trim())
                .collect::<Vec<_>>()
                .join(" ");
            let statements = match table::read(&block) {
                Some(table) => vec![table.definition()],
                None => parse_line(&joined),
            };
            for statement in &statements {
                match &statement.stmt {
                    Stmt::Define {
                        name,
                        params: None,
                        body,
                    } => {
                        defined.retain(|(known, _, _)| known != name);
                        defined.push((name.clone(), block.line, body.clone()));
                    }
                    Stmt::Expr(Expr::Error(message)) if !statement.arrow => {
                        report.problems.push(Problem {
                            line: block.line,
                            message: message.clone(),
                        });
                    }
                    _ => {}
                }
            }
            // `plug in depth = 4 mm` is to Calcium a conversion of `plug`.
            // Only an `=` says a name is meant: `hole in inch =>` is a
            // conversion asked for, and its arrow is no `=`.
            let tokens = lex(&joined);
            let arrow = tokens
                .iter()
                .position(|t| matches!(t.tok, Tok::Arrow | Tok::Eof | Tok::HashQuestion))
                .unwrap_or(tokens.len());
            let equals = tokens[..arrow]
                .iter()
                .find(|t| t.tok == Tok::Eq)
                .map(|t| t.start);
            let before = equals.map_or("", |at| &joined[..at]);
            if equals.is_some() && before.split_whitespace().skip(1).any(|word| word == "in") {
                let is_defined = statements
                    .iter()
                    .any(|s| matches!(s.stmt, Stmt::Define { .. }));
                if !is_defined {
                    report.problems.push(Problem {
                        line: block.line,
                        message: "A name cannot have the word in in it: Calcium reads it as a conversion.".into(),
                    });
                }
            }
        }

        let document = doc::evaluate_in(text, &mut env);
        report.answers = document.answers;

        let mut known = outer.clone();
        known.extend(defined.iter().map(|(name, _, _)| name.clone()));
        for (name, _, _) in &defined {
            if !order.contains(name) {
                order.push(name.clone());
            }
        }
        for (name, _, body) in &defined {
            defs.insert(name.clone(), body.clone());
        }
        let says_supplied: HashSet<String> = defined
            .iter()
            .filter(|(name, _, _)| supplied.contains(name))
            .map(|(name, _, _)| name.clone())
            .collect();
        for name in &says_supplied {
            supplied.remove(name);
            missing.remove(name);
        }
        let scope = Scope {
            text: text.to_string(),
            env,
            known,
            order,
            defs,
            supplied,
            missing,
        };
        for name in scope
            .order
            .iter()
            .filter(|name| !defined.iter().any(|(own, _, _)| own == *name))
        {
            let value = match scope.table(name) {
                Some(rows) => table::summary(rows.len()),
                None => shown(&scope.value(&Expr::var(name)), &scope.env),
            };
            report.inherited.push(Inherited {
                name: name.clone(),
                value,
            });
        }
        for (name, line, body) in &defined {
            let (value, wrong) = match scope.table(name) {
                Some(rows) => (
                    table::summary(rows.len()),
                    scope.wrong_cell(rows, &self.prelude),
                ),
                None => {
                    let answer = scope.value(&Expr::var(name));
                    (
                        shown(&answer, &scope.env),
                        scope.leftover(&answer, &self.prelude),
                    )
                }
            };
            let uses = body
                .free_vars()
                .into_iter()
                .filter(|used| scope.known.contains(used))
                .collect();
            report.names.push(NameReport {
                name: name.clone(),
                line: *line,
                value,
                uses,
                shadows: if is_builtin(&self.prelude, name) {
                    Some(Shadow::Builtin)
                } else if says_supplied.contains(name) {
                    Some(Shadow::Supplied)
                } else if outer.contains(name) {
                    Some(Shadow::Outer)
                } else {
                    None
                },
                plain: is_plain(body, &self.prelude),
                error: scope.reaches_missing(body).or(wrong),
            });
        }
        self.scopes.push(scope);
        self.reports.push(report);
        Ok(self.scopes.len() - 1)
    }

    /// What a scope's text comes to.
    pub fn report(&self, scope: usize) -> Option<&ScopeReport> {
        self.reports.get(scope)
    }

    /// Calculations the application keeps — each an expression and the unit
    /// it is wanted in, empty for a plain number — worked out together in a
    /// scope. A bare number is of no unit: one wanted in `mm` has to come to
    /// millimetres, so `2 in` is 50.8 and `2` is not a length.
    pub fn calculations(&self, scope: usize, asks: &[(&str, &str)]) -> Vec<Calculation> {
        let Some(scope) = self.scopes.get(scope) else {
            return asks
                .iter()
                .map(|_| Calculation {
                    value: Err("It is in no scope.".into()),
                    uncertainty: None,
                    uses: Vec::new(),
                    supplied: None,
                })
                .collect();
        };
        let mut out = Vec::with_capacity(asks.len());
        let mut numbered = Vec::new();
        let mut places = Vec::new();
        for (place, (text, unit)) in asks.iter().enumerate() {
            match expression(text) {
                Err(why) => out.push(Calculation {
                    value: Err(why),
                    uncertainty: None,
                    uses: Vec::new(),
                    supplied: None,
                }),
                Ok((line, expr)) => {
                    let uses = expr
                        .free_vars()
                        .into_iter()
                        .filter(|used| scope.known.contains(used))
                        .collect();
                    let supplied = scope.reaches(&expr, |name| scope.supplied.contains(name));
                    let value = match scope.leftover(&scope.value(&expr), &self.prelude) {
                        Some(why) => Err(why),
                        None => {
                            numbered.push((line, expr, unit.to_string()));
                            places.push(place);
                            Err(String::new())
                        }
                    };
                    out.push(Calculation {
                        value,
                        uncertainty: None,
                        uses,
                        supplied,
                    });
                }
            }
        }
        for (place, number) in places.into_iter().zip(numbers(&scope.env, &numbered)) {
            match number {
                Ok((value, uncertainty)) => {
                    (out[place].value, out[place].uncertainty) = (Ok(value), uncertainty)
                }
                Err(why) => out[place].value = Err(why),
            }
        }
        out
    }

    /// A calculation as the text of its answer in a scope: `peg diameter` is
    /// `5 mm`, `peg diameter in inch` is `0.1969 inch`, by the precision the
    /// scope's text asks for.
    pub fn written_out(&self, scope: usize, text: &str) -> Result<String, String> {
        let scope = self.scopes.get(scope).ok_or("It is in no scope.")?;
        let (line, expr) = expression(text)?;
        if let Some(why) = scope
            .reaches_missing(&expr)
            .or_else(|| scope.leftover(&scope.value(&expr), &self.prelude))
        {
            return Err(why);
        }
        let mut env = scope.env.clone();
        let document = doc::evaluate_in(&format!("    {line} =>\n"), &mut env);
        let answer = document
            .answers
            .first()
            .ok_or("that is not something to work out")?;
        let text = answer.text.trim().replace('\u{2212}', "-");
        if answer.is_error {
            return Err(text);
        }
        Ok(if !text.is_empty() && env.is_unit_name(&text) {
            format!("1 {text}")
        } else {
            text
        })
    }

    /// The scope's text with every `=>` followed by its answer as the scope
    /// has it — the answers [`doc::rewrite`] would write for a document on
    /// its own, but with the scopes around it and the supplied names. What
    /// an application saves, as Calcium saves a document. Lines and their
    /// endings are kept as they were.
    pub fn rewrite(&self, scope: usize) -> Option<String> {
        let text = &self.scopes.get(scope)?.text;
        let report = &self.reports[scope];
        let mut lines: Vec<String> = text.split('\n').map(str::to_string).collect();
        for answer in report.answers.iter().rev() {
            let Some(line) = lines.get_mut(answer.line) else {
                continue;
            };
            let (start, end) = answer.span;
            if start <= end
                && end <= line.len()
                && line.is_char_boundary(start)
                && line.is_char_boundary(end)
            {
                let written = if answer.text.is_empty() {
                    String::new()
                } else {
                    format!(" {}", answer.text)
                };
                line.replace_range(start..end, &written);
            }
        }
        Some(lines.join("\n"))
    }

    /// Names usable on `line` of a scope's text that match `prefix`, each
    /// with what it comes to there: the scope's own defined above the line,
    /// then those around it, then the supplied, then Calcium's own. A name
    /// matches if it, or any word of it, begins with the prefix.
    pub fn completions(&self, scope: usize, line: usize, prefix: &str) -> Vec<Completion> {
        let (Some(_), Some(report)) = (self.scopes.get(scope), self.reports.get(scope)) else {
            return Vec::new();
        };
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        let mut offer = |name: &str, value: &str, out: &mut Vec<Completion>| {
            if doc::completion_match(name, prefix) && seen.insert(name.to_string()) {
                out.push(Completion {
                    name: name.to_string(),
                    value: if value == name {
                        String::new()
                    } else {
                        value.to_string()
                    },
                    from_document: true,
                });
            }
        };
        for name in report
            .names
            .iter()
            .filter(|name| name.line < line && name.error.is_none())
        {
            offer(&name.name, &name.value, &mut out);
        }
        for value in &report.inherited {
            offer(&value.name, &value.value, &mut out);
        }
        for supplied in &self.supplied {
            offer(
                &supplied.name,
                supplied.value.as_deref().unwrap_or(""),
                &mut out,
            );
        }
        let mut builtins: Vec<&String> = self
            .prelude
            .prelude_names()
            .filter(|name| !seen.contains(*name) && doc::completion_match(name, prefix))
            .collect();
        builtins.sort();
        out.extend(builtins.into_iter().map(|name| {
            let value = self
                .prelude
                .prelude_def(name)
                .filter(|def| def.params.is_none())
                .map(|def| crate::format::render(&def.body))
                .filter(|body| body != name && body.len() <= 40)
                .unwrap_or_default();
            Completion {
                name: name.clone(),
                value,
                from_document: false,
            }
        }));
        out
    }
}

impl Scope {
    /// What a calculation comes to here, with what it may be out by.
    fn value(&self, expr: &Expr) -> Expr {
        self.env
            .eval_uncertain(expr)
            .unwrap_or_else(|| self.env.eval(expr))
    }

    /// The rows of a name that is a table.
    fn table(&self, name: &str) -> Option<&[(String, Expr)]> {
        match self.defs.get(name) {
            Some(body @ Expr::Dict(rows)) if table::row_count(body).is_some() => Some(rows),
            _ => None,
        }
    }

    /// What is wrong with the first cell of a table that has something wrong.
    /// Only calculations are worked out: a long table is mostly numbers, and
    /// is read again in every scope inside the one it is in.
    fn wrong_cell(&self, rows: &[(String, Expr)], prelude: &Env) -> Option<String> {
        let cells = rows.iter().flat_map(|(_, row)| match row {
            Expr::Dict(cells) => cells.as_slice(),
            _ => &[],
        });
        cells
            .filter(|(_, cell)| !is_plain(cell, prelude) && !matches!(cell, Expr::Str(_)))
            .find_map(|(_, cell)| self.leftover(&self.value(cell), prelude))
    }

    /// The first name `expr` reaches, itself or through the values it is
    /// worked out from, that `is` says yes to.
    fn reaches(&self, expr: &Expr, is: impl Fn(&String) -> bool) -> Option<String> {
        let mut seen = HashSet::new();
        let mut waiting = expr.free_vars();
        while let Some(name) = waiting.pop() {
            if !seen.insert(name.clone()) {
                continue;
            }
            if is(&name) {
                return Some(name);
            }
            if let Some(body) = self.defs.get(&name) {
                waiting.extend(body.free_vars());
            }
        }
        None
    }

    /// Why a calculation cannot be worked out yet, when it reaches a supplied
    /// name that is not known: said before whatever Calcium makes of the
    /// symbol that leaves.
    fn reaches_missing(&self, expr: &Expr) -> Option<String> {
        self.reaches(expr, |name| self.missing.contains_key(name))
            .and_then(|name| self.missing.get(&name).cloned())
    }

    /// What is wrong with an answer that still has names in it: a value that
    /// leads back to itself, or a name nothing defines.
    fn leftover(&self, answer: &Expr, prelude: &Env) -> Option<String> {
        if let Expr::Error(message) = answer {
            return Some(message.clone());
        }
        let mut names = Vec::new();
        symbols(answer, &mut names);
        // `4 mm +` comes to a mistake and 4 mm: a mistake all the same.
        if let Some(message) = names.iter().find_map(|name| name.strip_prefix(MISTAKE)) {
            return Some(message.to_string());
        }
        if let Some(why) = names.iter().find_map(|name| self.missing.get(name)) {
            return Some(why.clone());
        }
        names.retain(|name| {
            self.known.contains(name) || !(is_builtin(prelude, name) || self.env.is_unit_name(name))
        });
        if let Some(name) = names.iter().find(|name| self.known.contains(*name)) {
            return Some(format!("{name} is worked out from itself."));
        }
        names
            .first()
            .map(|name| format!("There is no value named {name}."))
    }
}

/// Marks a mistake among the names [`symbols`] finds, so it cannot be taken
/// for one.
const MISTAKE: char = '\u{1}';

/// The names in `expr` that stand for something, leaving out the functions
/// called, and any mistake in it marked by [`MISTAKE`].
fn symbols(expr: &Expr, found: &mut Vec<String>) {
    fn note(name: &String, found: &mut Vec<String>) {
        if !found.contains(name) {
            found.push(name.clone());
        }
    }
    match expr {
        Expr::Var(name) => note(name, found),
        Expr::Num(..) | Expr::Str(_) | Expr::Bool(_) | Expr::AiQuery => {}
        Expr::Error(message) => note(&format!("{MISTAKE}{message}"), found),
        Expr::Index(base, indices) => {
            // `sizes[M3]` stands because nothing is named `M3`; that it has
            // `sizes` in it still is not what is wrong.
            let mut asked = Vec::new();
            indices.iter().for_each(|index| symbols(index, &mut asked));
            if asked.is_empty() || !matches!(**base, Expr::Var(_)) {
                symbols(base, found);
            }
            asked.iter().for_each(|name| note(name, found));
        }
        Expr::Let(name, value, body) => {
            symbols(value, found);
            let mut inner = Vec::new();
            symbols(body, &mut inner);
            inner
                .iter()
                .filter(|n| *n != name)
                .for_each(|n| note(n, found));
        }
        _ => expr.for_each_child(|child| symbols(child, found)),
    }
}

/// Whether `name` is Calcium's own: a unit, with or without a prefix, or a
/// constant.
pub(crate) fn is_builtin(prelude: &Env, name: &str) -> bool {
    prelude.is_unit_name(name) || prelude.prelude_defines(name) || prelude.is_defined(name)
}

/// Whether `text` can be the name of a value: `peg diameter`, not `2 wide`,
/// `plug in depth` or `mm2(x)`.
pub fn is_name(text: &str) -> bool {
    let defines = parse_line(&format!("{text} = 1"));
    defines.len() == 1
        && matches!(&defines[0].stmt, Stmt::Define { name, params: None, .. } if name == text)
}

/// An answer as text. Exactly one of a unit Calcium writes as the unit
/// alone; as a value that reads as nothing, so the one is put back. A table
/// is told by how many rows it has: a value is shown beside its name.
fn shown(answer: &Expr, env: &Env) -> String {
    if let Some(rows) = table::row_count(answer) {
        return table::summary(rows);
    }
    let text = crate::format::render_with(answer, &env.fmt);
    if !text.is_empty() && env.is_unit_name(&text) {
        format!("1 {text}")
    } else {
        text
    }
}

/// Whether a definition's body is a number, alone or of a unit; or such a
/// number with what it may be out by written after it, `5 ± 0.1 mm`.
fn is_plain(body: &Expr, prelude: &Env) -> bool {
    match body {
        Expr::Num(..) => true,
        Expr::PlusMinus(value, sigma) => {
            let number = |side: &Expr| matches!(side, Expr::Num(..));
            number(value)
                && match &**sigma {
                    Expr::Matrix(rows) => rows.iter().flatten().all(number),
                    one => number(one),
                }
        }
        Expr::Var(name) => prelude.is_unit_name(name),
        Expr::Mul(items) => items.iter().all(|item| is_plain(item, prelude)),
        Expr::Pow(base, power) => is_plain(base, prelude) && matches!(**power, Expr::Num(..)),
        _ => false,
    }
}

type MeasuredNumber = (f64, Option<(f64, f64)>);

/// The numbers `asks` — each a calculation, as written and as read, and the
/// unit it is wanted in — come to in `env`, worked out together; and how far
/// over and under each may be, where it comes to a measured value.
fn numbers(env: &Env, asks: &[(String, Expr, String)]) -> Vec<Result<MeasuredNumber, String>> {
    let mut env = env.clone();
    // Whatever the text asked of its own answers, these are read back as
    // numbers: every place, no grouping, a point for the decimal.
    env.fmt.precision = 12;
    env.fmt.grouping = false;
    env.fmt.decimal_sep = '.';
    env.sigfigs = false;
    // A measured value is asked for a part at a time — its centre, and how
    // far it is out each way — since each is a number and the whole is not.
    let mut lines: Vec<(String, &str)> = Vec::new();
    let mut firsts = Vec::with_capacity(asks.len());
    for (formula, expr, unit) in asks {
        firsts.push((lines.len(), false));
        if let Some(Expr::PlusMinus(centre, sigma)) = env.eval_uncertain(expr) {
            let sides = match crate::simplify::uncertainty_sides(&sigma) {
                Some(sides) => sides.ok(),
                None => Some((*sigma.clone(), *sigma)),
            };
            if let Some((over, under)) = sides {
                firsts.last_mut().expect("just pushed").1 = true;
                for part in [&*centre, &over, &under] {
                    lines.push((crate::format::render_with(part, &env.fmt), unit));
                }
                continue;
            }
        }
        lines.push((formula.clone(), unit));
    }
    let mut source = String::new();
    for (formula, unit) in &lines {
        source.push_str(&format!("    {formula} =>\n"));
        if unit.is_empty() {
            source.push('\n');
        } else {
            source.push_str(&format!("    ({formula}) in {unit} =>\n"));
        }
    }
    let document = doc::evaluate_in(&source, &mut env);
    let mut by_line: HashMap<usize, (String, bool)> = HashMap::new();
    for answer in &document.answers {
        by_line.insert(
            answer.line,
            (answer.text.trim().replace('\u{2212}', "-"), answer.is_error),
        );
    }
    let finite = |value: f64, shown: &str| {
        if value.is_finite() {
            Ok(value)
        } else {
            Err(format!("{shown} is not a number"))
        }
    };
    let number = |index: usize| -> Result<f64, String> {
        let unit = lines[index].1;
        let (plain, failed) = by_line
            .get(&(2 * index))
            .cloned()
            .ok_or_else(|| "that is not something to work out".to_string())?;
        if failed {
            return Err(plain);
        }
        if let Ok(value) = plain.parse::<f64>() {
            return finite(value, &plain);
        }
        if unit.is_empty() {
            return Err(format!("{plain} is not a number"));
        }
        let (converted, failed) = by_line
            .get(&(2 * index + 1))
            .cloned()
            .ok_or_else(|| format!("{plain} is not a number of {unit}"))?;
        if failed {
            return Err(converted);
        }
        let number = converted.strip_suffix(unit).map(str::trim).unwrap_or("");
        match number.parse::<f64>() {
            Ok(value) => finite(value, &plain),
            // Exactly one of the unit is written as the unit alone.
            Err(_) if converted == unit => Ok(1.0),
            Err(_) => Err(format!("{plain} is not a number of {unit}")),
        }
    };
    firsts
        .into_iter()
        .map(|(first, measured)| {
            let value = number(first)?;
            if !measured {
                return Ok((value, None));
            }
            let (over, under) = (number(first + 1)?.abs(), number(first + 2)?.abs());
            Ok((value, (over > 0.0 || under > 0.0).then_some((over, under))))
        })
        .collect()
}

/// What an application's calculation is, as one line for Calcium: an
/// expression and nothing else.
fn expression(text: &str) -> Result<(String, Expr), String> {
    let line = text.replace(['\n', '\r'], " ").replace("=>", " ");
    let line = line.trim().to_string();
    if line.is_empty() {
        return Err("there is nothing to work out".into());
    }
    let mut statements = parse_line(&line);
    if statements.len() != 1 {
        return Err("a field takes one calculation".into());
    }
    match statements.remove(0).stmt {
        Stmt::Expr(Expr::Error(message)) => Err(message),
        Stmt::Expr(expr) => Ok((line, expr)),
        Stmt::Define { name, .. } | Stmt::SumDefine { name } => Err(format!(
            "that would define {name}; values are defined with the document's values"
        )),
        _ => Err("that is not a calculation".into()),
    }
}

#[cfg(test)]
mod tests;
