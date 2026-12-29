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

use std::collections::{HashMap, HashSet};

use crate::ast::{Expr, Stmt};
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
            let Some(name) = asked
                .names
                .iter()
                .find(|name| is_name(name) && !is_builtin(&prelude, name) && !names.contains(*name))
            else {
                continue;
            };
            names.insert(name.clone());
            match &asked.value {
                Ok(text) => {
                    source.push_str(&format!("    {name} = {text}\n"));
                    known.insert(name.clone());
                    reports.push(SuppliedReport { name: name.clone(), value: Ok(String::new()) });
                }
                Err(why) => {
                    missing.insert(name.clone(), why.clone());
                    reports.push(SuppliedReport { name: name.clone(), value: Err(why.clone()) });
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
        let outer: HashSet<String> = parent.map_or_else(|| self.supplied_known.clone(), |p| p.known.clone());
        let mut defs = parent.map(|p| p.defs.clone()).unwrap_or_default();
        let mut supplied = parent.map_or_else(|| self.supplied_names.clone(), |p| p.supplied.clone());
        let mut missing = parent.map_or_else(|| self.missing.clone(), |p| p.missing.clone());
        let mut order: Vec<String> = parent.map(|p| p.order.clone()).unwrap_or_default();
        let mut report = ScopeReport::default();

        // What it defines, and where.
        let mut defined: Vec<(String, usize, Expr)> = Vec::new();
        for block in doc::split_blocks(text) {
            if block.kind != BlockKind::Code {
                continue;
            }
            let joined = block.lines.iter().map(|l| l.trim()).collect::<Vec<_>>().join(" ");
            let statements = match table::read(&block) {
                Some(table) => vec![table.definition()],
                None => parse_line(&joined),
            };
            for statement in &statements {
                match &statement.stmt {
                    Stmt::Define { name, params: None, body } => {
                        defined.retain(|(known, _, _)| known != name);
                        defined.push((name.clone(), block.line, body.clone()));
                    }
                    Stmt::Expr(Expr::Error(message)) if !statement.arrow => {
                        report.problems.push(Problem { line: block.line, message: message.clone() });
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
            let equals = tokens[..arrow].iter().find(|t| t.tok == Tok::Eq).map(|t| t.start);
            let before = equals.map_or("", |at| &joined[..at]);
            if equals.is_some() && before.split_whitespace().skip(1).any(|word| word == "in") {
                let is_defined = statements.iter().any(|s| matches!(s.stmt, Stmt::Define { .. }));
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
        let says_supplied: HashSet<String> =
            defined.iter().filter(|(name, _, _)| supplied.contains(name)).map(|(name, _, _)| name.clone()).collect();
        for name in &says_supplied {
            supplied.remove(name);
            missing.remove(name);
        }
        let scope = Scope { text: text.to_string(), env, known, order, defs, supplied, missing };
        for name in scope.order.iter().filter(|name| !defined.iter().any(|(own, _, _)| own == *name)) {
            let value = match scope.table(name) {
                Some(rows) => table::summary(rows.len()),
                None => shown(&scope.value_of(name), &scope.env),
            };
            report.inherited.push(Inherited { name: name.clone(), value });
        }
        for (name, line, body) in &defined {
            let (value, wrong) = match scope.table(name) {
                Some(rows) => (table::summary(rows.len()), scope.wrong_cell(rows, &self.prelude)),
                None => {
                    let answer = scope.value_of(name);
                    (shown(&answer, &scope.env), scope.leftover(&answer, &self.prelude))
                }
            };
            let uses = body.free_vars().into_iter().filter(|used| scope.known.contains(used)).collect();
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
                Err(why) => out.push(Calculation { value: Err(why), uncertainty: None, uses: Vec::new(), supplied: None }),
                Ok((line, expr)) => {
                    let uses = expr.free_vars().into_iter().filter(|used| scope.known.contains(used)).collect();
                    let supplied = scope.reaches(&expr, |name| scope.supplied.contains(name));
                    let value = match scope.leftover(&scope.env.eval(&expr), &self.prelude) {
                        Some(why) => Err(why),
                        None => {
                            numbered.push((line, expr, unit.to_string()));
                            places.push(place);
                            Err(String::new())
                        }
                    };
                    out.push(Calculation { value, uncertainty: None, uses, supplied });
                }
            }
        }
        for (place, number) in places.into_iter().zip(numbers(&scope.env, &numbered)) {
            match number {
                Ok((value, uncertainty)) => (out[place].value, out[place].uncertainty) = (Ok(value), uncertainty),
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
        if let Some(why) = scope.reaches_missing(&expr).or_else(|| scope.leftover(&scope.env.eval(&expr), &self.prelude))
        {
            return Err(why);
        }
        let mut env = scope.env.clone();
        let document = doc::evaluate_in(&format!("    {line} =>\n"), &mut env);
        let answer = document.answers.first().ok_or("that is not something to work out")?;
        let text = answer.text.trim().replace('\u{2212}', "-");
        if answer.is_error {
            return Err(text);
        }
        Ok(if !text.is_empty() && env.is_unit_name(&text) { format!("1 {text}") } else { text })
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
            let Some(line) = lines.get_mut(answer.line) else { continue };
            let (start, end) = answer.span;
            if start <= end && end <= line.len() && line.is_char_boundary(start) && line.is_char_boundary(end) {
                let written = if answer.text.is_empty() { String::new() } else { format!(" {}", answer.text) };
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
                    value: if value == name { String::new() } else { value.to_string() },
                    from_document: true,
                });
            }
        };
        for name in report.names.iter().filter(|name| name.line < line && name.error.is_none()) {
            offer(&name.name, &name.value, &mut out);
        }
        for value in &report.inherited {
            offer(&value.name, &value.value, &mut out);
        }
        for supplied in &self.supplied {
            offer(&supplied.name, supplied.value.as_deref().unwrap_or(""), &mut out);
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
            Completion { name: name.clone(), value, from_document: false }
        }));
        out
    }
}

impl Scope {
    /// What a name comes to here.
    fn value_of(&self, name: &str) -> Expr {
        self.env.eval_uncertain(&Expr::var(name)).unwrap_or_else(|| self.env.eval(&Expr::var(name)))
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
            .find_map(|(_, cell)| self.leftover(&self.env.eval(cell), prelude))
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
        self.reaches(expr, |name| self.missing.contains_key(name)).and_then(|name| self.missing.get(&name).cloned())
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
        names.retain(|name| self.known.contains(name) || !(is_builtin(prelude, name) || self.env.is_unit_name(name)));
        if let Some(name) = names.iter().find(|name| self.known.contains(*name)) {
            return Some(format!("{name} is worked out from itself."));
        }
        names.first().map(|name| format!("There is no value named {name}."))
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
        Expr::Add(items) | Expr::Mul(items) => items.iter().for_each(|item| symbols(item, found)),
        Expr::Matrix(rows) => rows.iter().flatten().for_each(|cell| symbols(cell, found)),
        Expr::Dict(entries) => entries.iter().for_each(|(_, value)| symbols(value, found)),
        Expr::Call(_, args) => args.iter().for_each(|arg| symbols(&arg.value, found)),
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
        Expr::Pow(a, b)
        | Expr::Range(a, b)
        | Expr::PlusMinus(a, b)
        | Expr::Cmp(_, a, b)
        | Expr::Logic(_, a, b)
        | Expr::Bit(_, a, b)
        | Expr::Mod(a, b)
        | Expr::Convert(a, b)
        | Expr::Relation(a, b) => {
            symbols(a, found);
            symbols(b, found);
        }
        Expr::Abs(a) | Expr::Not(a) | Expr::Transpose(a) => symbols(a, found),
        Expr::Norm(a, p) => {
            symbols(a, found);
            if let Some(p) = p {
                symbols(p, found);
            }
        }
        Expr::If(c, t, f) => {
            symbols(c, found);
            symbols(t, found);
            symbols(f, found);
        }
        Expr::Let(name, value, body) => {
            symbols(value, found);
            let mut inner = Vec::new();
            symbols(body, &mut inner);
            inner.iter().filter(|n| *n != name).for_each(|n| note(n, found));
        }
    }
}

/// Whether `name` is Calcium's own: a unit, with or without a prefix, or a
/// constant.
fn is_builtin(prelude: &Env, name: &str) -> bool {
    prelude.is_unit_name(name) || prelude.prelude_defines(name) || prelude.is_defined(name)
}

/// Whether `text` can be the name of a value: `peg diameter`, not `2 wide`,
/// `plug in depth` or `mm2(x)`.
pub fn is_name(text: &str) -> bool {
    let defines = parse_line(&format!("{text} = 1"));
    defines.len() == 1 && matches!(&defines[0].stmt, Stmt::Define { name, params: None, .. } if name == text)
}

/// An answer as text. Exactly one of a unit Calcium writes as the unit
/// alone; as a value that reads as nothing, so the one is put back. A table
/// is told by how many rows it has: a value is shown beside its name.
fn shown(answer: &Expr, env: &Env) -> String {
    if let Some(rows) = table::row_count(answer) {
        return table::summary(rows);
    }
    let text = crate::format::render_with(answer, &env.fmt);
    if !text.is_empty() && env.is_unit_name(&text) { format!("1 {text}") } else { text }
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

/// The numbers `asks` — each a calculation, as written and as read, and the
/// unit it is wanted in — come to in `env`, worked out together; and how far
/// over and under each may be, where it comes to a measured value.
fn numbers(env: &Env, asks: &[(String, Expr, String)]) -> Vec<Result<(f64, Option<(f64, f64)>), String>> {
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
        by_line.insert(answer.line, (answer.text.trim().replace('\u{2212}', "-"), answer.is_error));
    }
    let finite =
        |value: f64, shown: &str| if value.is_finite() { Ok(value) } else { Err(format!("{shown} is not a number")) };
    let number = |index: usize| -> Result<f64, String> {
        let unit = lines[index].1;
        let (plain, failed) =
            by_line.get(&(2 * index)).cloned().ok_or_else(|| "that is not something to work out".to_string())?;
        if failed {
            return Err(plain);
        }
        if let Ok(value) = plain.parse::<f64>() {
            return finite(value, &plain);
        }
        if unit.is_empty() {
            return Err(format!("{plain} is not a number"));
        }
        let (converted, failed) =
            by_line.get(&(2 * index + 1)).cloned().ok_or_else(|| format!("{plain} is not a number of {unit}"))?;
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
        Stmt::Define { name, .. } | Stmt::SumDefine { name } => {
            Err(format!("that would define {name}; values are defined with the document's values"))
        }
        _ => Err("that is not a calculation".into()),
    }
}

/// Whether a word is one the parser would join to a name beside it.
fn joins(tok: &Tok) -> bool {
    match tok {
        Tok::Word(word) => !is_keyword(word) && word.chars().next().is_some_and(|c| c.is_alphabetic() || c == '_'),
        _ => false,
    }
}

/// The name at `offset` — UTF-16, as a text view counts — of `line`: the
/// whole run of words the parser would read as one name, `peg diameter`
/// from anywhere in either word. None in a number, an operator, a string,
/// a comment, the answer after a `=>`, or the name of a function called.
pub fn name_at(line: &str, offset: usize) -> Option<String> {
    let mut units = 0;
    let mut byte = line.len();
    for (at, c) in line.char_indices() {
        if units >= offset {
            byte = at;
            break;
        }
        units += c.len_utf16();
    }
    let tokens = lex(line);
    let end = tokens
        .iter()
        .position(|t| matches!(t.tok, Tok::Arrow | Tok::Eof | Tok::HashQuestion))
        .unwrap_or(tokens.len());
    let tokens = &tokens[..end];
    let at = tokens.iter().position(|t| joins(&t.tok) && t.start <= byte && byte <= t.end)?;
    let mut first = at;
    while first > 0 && tokens[first].space_before && joins(&tokens[first - 1].tok) {
        first -= 1;
    }
    let mut last = at;
    while last + 1 < tokens.len() && tokens[last + 1].space_before && joins(&tokens[last + 1].tok) {
        last += 1;
    }
    if tokens.get(last + 1).is_some_and(|next| next.tok == Tok::LParen) {
        return None;
    }
    let words: Vec<&str> = tokens[first..=last].iter().map(|t| &line[t.start..t.end]).collect();
    Some(words.join(" "))
}

/// One line with `from`, wherever it is a name of its own, made `to`. Only
/// what Calcium reads is touched: not an answer after `=>`, not a comment,
/// not the inside of a string, not a longer name that has it within it.
fn renamed_line(line: &str, from: &[&str], to: &str) -> String {
    let tokens = lex(line);
    let end = tokens
        .iter()
        .position(|t| matches!(t.tok, Tok::Arrow | Tok::Eof | Tok::HashQuestion))
        .unwrap_or(tokens.len());
    let tokens = &tokens[..end];
    let is = |index: usize, word: &str| match &tokens[index].tok {
        Tok::Word(w) => w == word,
        Tok::Num(..) => &line[tokens[index].start..tokens[index].end] == word,
        _ => false,
    };
    let mut places = Vec::new();
    let mut at = 0;
    while at + from.len() <= tokens.len() {
        let matches = (0..from.len()).all(|k| is(at + k, from[k]))
            && (1..from.len()).all(|k| tokens[at + k].space_before)
            && !(at > 0 && tokens[at].space_before && joins(&tokens[at - 1].tok))
            && !tokens.get(at + from.len()).is_some_and(|next| next.space_before && joins(&next.tok));
        if matches {
            let end = tokens[at + from.len() - 1].end;
            // A name set out in a column with others, two spaces or more
            // before its `=`: the `=` stays in the column if it can.
            let gap = match tokens.get(at + from.len()) {
                Some(next) if next.tok == Tok::Eq && next.start >= end + 2 => Some(next.start),
                _ => None,
            };
            places.push((tokens[at].start, end, gap));
            at += from.len();
        } else {
            at += 1;
        }
    }
    let mut out = line.to_string();
    for (start, end, gap) in places.into_iter().rev() {
        match gap {
            Some(equals) => {
                let width = line[start..equals].chars().count();
                let spaces = width.saturating_sub(to.chars().count()).max(1);
                out.replace_range(start..equals, &format!("{to}{}", " ".repeat(spaces)));
            }
            None => out.replace_range(start..end, to),
        }
    }
    out
}

/// What a text defines and mentions, statement by statement, with `from`
/// read as `to`: what a renaming has to leave as it was.
fn mentions(text: &str, from: &str, to: &str) -> Vec<Vec<String>> {
    let read = |name: &String| if name == from { to.to_string() } else { name.clone() };
    let mut found = Vec::new();
    for block in doc::split_blocks(text) {
        if block.kind != BlockKind::Code {
            continue;
        }
        let joined = block.lines.iter().map(|l| l.trim()).collect::<Vec<_>>().join(" ");
        let statements = match table::read(&block) {
            Some(table) => vec![table.definition()],
            None => parse_line(&joined),
        };
        for statement in statements {
            let mut names = match &statement.stmt {
                Stmt::Define { name, body, .. } => {
                    let mut names = vec![format!("= {}", read(name))];
                    names.extend(body.free_vars().iter().map(read));
                    names
                }
                Stmt::SumDefine { name } => vec![format!("+= {}", read(name))],
                Stmt::Expr(expr) => expr.free_vars().iter().map(read).collect(),
                Stmt::Equation { lhs, rhs } => lhs.free_vars().iter().chain(rhs.free_vars().iter()).map(read).collect(),
                Stmt::Directive { .. } => Vec::new(),
            };
            names.sort();
            names.dedup();
            found.push(names);
        }
    }
    found
}

/// Documents and calculations with a name changed in them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Renamed {
    pub texts: Vec<String>,
    pub expressions: Vec<String>,
}

/// `from` made `to` wherever it is a name: in the documents `texts` and in
/// the calculations `expressions` an application keeps — every number
/// field that follows a value, say — so that a refactoring reaches all that
/// uses the name and nothing else. A longer name with it inside, a comment,
/// a string and an answer are left alone, and a column of names keeps its
/// column. An expression that is not a calculation at all is left as it is.
///
/// Refused, changing nothing, when `to` cannot be a name or is one of
/// Calcium's own, or when what comes of it is not the same text with the
/// one name changed — the old name could not be told from those around it.
/// Whether `to` is already taken is the application's to say: only it knows
/// which documents see which.
pub fn rename(from: &str, to: &str, texts: &[String], expressions: &[String]) -> Result<Renamed, String> {
    let prelude = Env::with_prelude();
    let to = to.split_whitespace().collect::<Vec<_>>().join(" ");
    let words: Vec<&str> = from.split_whitespace().collect();
    if words.is_empty() {
        return Err("There is no name to change.".into());
    }
    if !is_name(&to) {
        return Err(format!("{} cannot be the name of a value.", if to.is_empty() { "Nothing" } else { &to }));
    }
    if is_builtin(&prelude, &to) {
        return Err(format!("{to} is a unit or a constant of Calcium's."));
    }
    let apart = || format!("{from} could not be told from the names around it; change it in the text.");
    let mut renamed = Renamed { texts: Vec::new(), expressions: Vec::new() };
    for text in texts {
        let mut lines: Vec<String> = text.split('\n').map(str::to_string).collect();
        for block in doc::split_blocks(text).iter().filter(|block| block.kind == BlockKind::Code) {
            let table = table::parts(block);
            for (offset, line) in lines[block.line..block.line + block.lines.len()].iter_mut().enumerate() {
                match &table {
                    // The names of rows and columns are texts, and stay.
                    Some(parts) if offset > 0 => {
                        for (_, at) in parts[offset].iter().rev().filter(|(part, _)| *part == Part::Code) {
                            let cell = renamed_line(&line[at.clone()], &words, &to);
                            line.replace_range(at.clone(), &cell);
                        }
                    }
                    _ => *line = renamed_line(line, &words, &to),
                }
            }
        }
        let after = lines.join("\n");
        if mentions(text, from, &to) != mentions(&after, "", "") {
            return Err(apart());
        }
        renamed.texts.push(after);
    }
    for formula in expressions {
        let after = renamed_line(formula, &words, &to);
        let names = |text: &str, from: &str| -> Option<Vec<String>> {
            let (_, expr) = expression(text).ok()?;
            let mut names: Vec<String> =
                expr.free_vars().into_iter().map(|name| if name == from { to.clone() } else { name }).collect();
            names.sort();
            names.dedup();
            Some(names)
        };
        match (names(formula, from), names(&after, "")) {
            (None, _) => renamed.expressions.push(formula.clone()),
            (Some(before), Some(now)) if before == now => renamed.expressions.push(after),
            _ => return Err(apart()),
        }
    }
    Ok(renamed)
}

/// A number as it is written into a text: no more places than tell.
fn written_number(value: f64) -> String {
    let text = format!("{value:.6}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" || text.is_empty() { "0".into() } else { text.to_string() }
}

/// `text` with the value defined on `line` (from 0) given a new number, in
/// the unit its definition is written in. `value` is a number of `unit` —
/// the unit of whatever the number came from — so `peg diameter = 5 mm` set
/// to 7.5 of `mm` is `peg diameter = 7.5 mm`, and `thick = 0.2 in` set to
/// 7.62 of `mm` is `thick = 0.3 in`. Refused unless the definition is a
/// plain number, alone or of a unit. What a number may be out by, written
/// after it, stays as it is: `wall = 5 ± 0.1 mm` set to 6 is `wall = 6 ±
/// 0.1 mm`.
pub fn set_number(text: &str, line: usize, value: f64, unit: &str) -> Result<String, String> {
    let mut lines: Vec<String> = text.split('\n').map(str::to_string).collect();
    let source = lines.get(line).cloned().ok_or("The value's line is not in the text.")?;
    let tokens = lex(&source);
    let end = tokens
        .iter()
        .position(|t| matches!(t.tok, Tok::Arrow | Tok::Eof | Tok::HashQuestion))
        .unwrap_or(tokens.len());
    let tokens = &tokens[..end];
    let equals = tokens.iter().position(|t| t.tok == Tok::Eq).ok_or("The line defines nothing.")?;
    let mut at = equals + 1;
    let start = tokens.get(at).map(|t| t.start).ok_or("The line defines nothing.")?;
    if tokens[at].tok == Tok::Minus {
        at += 1;
    }
    let number =
        tokens.get(at).filter(|t| matches!(t.tok, Tok::Num(..))).ok_or("The value is not a plain number.")?;
    let rest = tokens.last().map_or(number.end, |t| t.end);
    // Past what it may be out by, `± 0.1` or `±[+0.1, -0.05]`, to its unit.
    let mut unit_from = number.end;
    if tokens.get(at + 1).is_some_and(|t| t.tok == Tok::PlusMinus) {
        let after = match tokens.get(at + 2).map(|t| &t.tok) {
            Some(Tok::Num(..)) => Some(at + 2),
            Some(Tok::LBracket) => (at + 3..tokens.len()).find(|&i| tokens[i].tok == Tok::RBracket),
            _ => None,
        };
        unit_from = tokens[after.ok_or("The value is not a plain number.")?].end;
    }
    let written_unit = source[unit_from..rest].trim();
    let value = if written_unit.is_empty() {
        value
    } else {
        // How much of `unit` one of the definition's is: asked that way
        // round because `in`, after a number, is the inch.
        let (one, read) = expression(&format!("(1 {written_unit})"))?;
        let (one, _) = numbers(&Env::with_prelude(), &[(one, read, unit.to_string())]).remove(0)?;
        if one == 0.0 || !one.is_finite() {
            return Err(format!("{written_unit} is not a unit to write {unit} in."));
        }
        value / one
    };
    let mut changed = source.clone();
    changed.replace_range(start..number.end, &written_number(value));
    lines[line] = changed;
    Ok(lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fit() -> Workspace {
        let mut workspace = Workspace::new(&[]);
        workspace
            .read("peg diameter = 5 mm\nclearance = 0.1 mm\nhole diameter = peg diameter + 2 clearance =>\n", None)
            .unwrap();
        workspace
    }

    #[test]
    fn a_scope_inside_another_overrides_it_and_what_follows_from_it() {
        let mut workspace = fit();
        let part = workspace.read("peg diameter = 8 mm\nhole diameter =>\n", Some(0)).unwrap();
        let report = workspace.report(part).unwrap();
        assert_eq!(report.names[0].shadows, Some(Shadow::Outer));
        assert_eq!(report.answers[0].text, "8.2 mm");
        assert_eq!(
            report.inherited,
            vec![
                Inherited { name: "clearance".into(), value: "0.1 mm".into() },
                Inherited { name: "hole diameter".into(), value: "8.2 mm".into() },
            ]
        );
        let numbers: Vec<_> = [0, part]
            .iter()
            .map(|&scope| workspace.calculations(scope, &[("hole diameter", "mm")])[0].value.clone())
            .collect();
        assert_eq!(numbers, vec![Ok(5.2), Ok(8.2)]);
        assert_eq!(workspace.read("x = 1", Some(7)).unwrap_err(), "A scope's parent comes before it.");
    }

    #[test]
    fn a_calculation_carries_what_its_values_may_be_out_by() {
        let mut workspace = Workspace::new(&[]);
        workspace.read("wall = 5 ± 0.1 mm\nbore = 0.25 ±[+0.001, -0.0] in\ngap = 2 mm\n", None).unwrap();
        let asks = [
            ("wall", "mm"),
            ("2 wall + gap", "mm"),
            ("bore", "mm"),
            ("20 mm - bore", "mm"),
            ("gap", "mm"),
            ("wall - wall", "mm"),
            ("3 ±[+0.5, -0.25]", ""),
            ("3 ±[+0.5, +0.25]", ""),
        ];
        let said = workspace.calculations(0, &asks);
        let near = |place: usize, value: f64, uncertainty: Option<(f64, f64)>| {
            let close = |a: f64, b: f64| (a - b).abs() < 1e-9;
            assert!(close(*said[place].value.as_ref().unwrap(), value), "{}: {:?}", asks[place].0, said[place].value);
            match (said[place].uncertainty, uncertainty) {
                (Some(is), Some(wanted)) => assert!(close(is.0, wanted.0) && close(is.1, wanted.1), "{}: {is:?}", asks[place].0),
                (is, wanted) => assert_eq!(is, wanted, "{}", asks[place].0),
            }
        };
        near(0, 5.0, Some((0.1, 0.1)));
        near(1, 12.0, Some((0.2, 0.2)));
        // In the unit asked for, each side its own; and the centre is the
        // number, not the answer rounded to what it may be out by.
        near(2, 6.35, Some((0.0254, 0.0)));
        near(3, 13.65, Some((0.0, 0.0254)));
        near(4, 2.0, None);
        near(5, 0.0, None);
        near(6, 3.0, Some((0.5, 0.25)));
        assert!(said[7].value.as_ref().unwrap_err().starts_with("an uncertainty is one size"));
    }

    #[test]
    fn what_a_symbolic_calculator_lets_pass_is_caught() {
        let mut workspace = Workspace::new(&[]);
        let text = "a = b + 1 mm\nb = a + 1 mm\nwide = peg diamter * 2\nm = 3\nplug in depth = 4 mm\nhole in inch =>\n";
        workspace.read(text, None).unwrap();
        let report = workspace.report(0).unwrap();
        let named = |name: &str| report.names.iter().find(|n| n.name == name).unwrap();
        assert!(named("a").error.as_deref().unwrap().ends_with("is worked out from itself."));
        assert_eq!(named("wide").error.as_deref(), Some("There is no value named peg diamter."));
        assert_eq!(named("m").shadows, Some(Shadow::Builtin));
        // `plug in depth` defines nothing; `hole in inch =>` asks for a conversion.
        assert_eq!(report.problems.iter().map(|p| p.line).collect::<Vec<_>>(), vec![4]);
        let asked = workspace.calculations(0, &[("peg diamter", "mm"), ("peg diameter = 6 mm", "mm"), ("1/0", "")]);
        assert_eq!(asked[0].value, Err("There is no value named peg diamter.".into()));
        assert!(asked[1].value.as_ref().unwrap_err().starts_with("that would define peg diameter"));
        assert!(asked[2].value.is_err());
    }

    #[test]
    fn supplied_names_are_read_and_said_where_they_are_reached() {
        let supplied = [
            Supplied { names: vec!["volume of Peg".into()], value: Ok("1963.5 mm^3".into()) },
            Supplied { names: vec!["height of Plug in".into(), "height of PlugIn".into()], value: Ok("25 mm".into()) },
            Supplied { names: vec!["mass of Plate".into()], value: Err("Plate has no material.".into()) },
            Supplied { names: vec!["mm".into()], value: Ok("1 mm".into()) },
        ];
        let mut workspace = Workspace::new(&supplied);
        let names: Vec<&str> = workspace.supplied().iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["volume of Peg", "height of PlugIn", "mass of Plate"]);
        assert_eq!(workspace.supplied()[0].value, Ok("1,963.5 mm^3".into()));
        workspace.read("tall = 2 height of PlugIn\nheavy = mass of Plate + 1 g\nwall = 2 mm\n", None).unwrap();
        workspace.read("volume of Peg = 7 mm^3\n", Some(0)).unwrap();
        let report = workspace.report(0).unwrap();
        assert_eq!(report.names[0].value, "50 mm");
        assert_eq!(report.names[0].uses, vec!["height of PlugIn".to_string()]);
        assert_eq!(report.names[1].error.as_deref(), Some("Plate has no material."));
        assert!(report.inherited.is_empty());
        let asked = workspace.calculations(0, &[("tall + wall", "mm"), ("wall", "mm")]);
        assert_eq!(asked[0].value, Ok(52.0));
        assert_eq!(asked[0].supplied.as_deref(), Some("height of PlugIn"));
        assert_eq!(asked[1].supplied, None);
        // A scope that says the name for itself has a value of its own.
        assert_eq!(workspace.report(1).unwrap().names[0].shadows, Some(Shadow::Supplied));
        assert_eq!(workspace.calculations(1, &[("volume of Peg / 1 mm^2", "mm")])[0].supplied, None);
        assert_eq!(workspace.written_out(0, "volume of Peg in cm^3"), Ok("1.9635 cm^3".into()));
        assert_eq!(workspace.written_out(0, "mass of Plate"), Err("Plate has no material.".into()));
    }

    #[test]
    fn a_scope_is_rewritten_with_its_own_answers() {
        let mut workspace = fit();
        workspace.read("peg diameter = 8 mm\nhole diameter => 5.2 mm\r\npeg diameter * 2 =>\n", Some(0)).unwrap();
        assert_eq!(
            workspace.rewrite(1).unwrap(),
            "peg diameter = 8 mm\nhole diameter => 8.2 mm\r\npeg diameter * 2 => 16 mm\n"
        );
        assert_eq!(
            workspace.rewrite(0).unwrap(),
            "peg diameter = 5 mm\nclearance = 0.1 mm\nhole diameter = peg diameter + 2 clearance => 5.2 mm\n"
        );
    }

    #[test]
    fn completions_know_the_names_around_a_scope() {
        let mut workspace = Workspace::new(&[Supplied { names: vec!["volume of Peg".into()], value: Ok("2 mm^3".into()) }]);
        workspace.read("peg diameter = 5 mm\nclearance = 0.1 mm\n", None).unwrap();
        workspace.read("pin = 2 mm\npeg length = 3 pin\n", Some(0)).unwrap();
        let offered = |line: usize, prefix: &str| -> Vec<(String, String)> {
            workspace.completions(1, line, prefix).into_iter().filter(|c| c.from_document).map(|c| (c.name, c.value)).collect()
        };
        assert_eq!(
            offered(1, "p"),
            vec![("pin".into(), "2 mm".into()), ("peg diameter".into(), "5 mm".into()), ("volume of Peg".into(), "2 mm^3".into())]
        );
        assert_eq!(offered(2, "len"), vec![("peg length".into(), "6 mm".into())]);
        assert!(workspace.completions(1, 2, "inc").iter().any(|c| c.name == "inch" && !c.from_document));
    }

    #[test]
    fn the_name_at_a_place_is_the_whole_name() {
        let line = "hole diameter = 2 peg diameter + sqrt(clearance) => 5.2 mm # of the hole";
        assert_eq!(name_at(line, 0).as_deref(), Some("hole diameter"));
        assert_eq!(name_at(line, 7).as_deref(), Some("hole diameter"));
        assert_eq!(name_at(line, 13).as_deref(), Some("hole diameter"));
        assert_eq!(name_at(line, 22).as_deref(), Some("peg diameter"));
        assert_eq!(name_at(line, 16), None);
        assert_eq!(name_at(line, 34), None, "sqrt is a function");
        assert_eq!(name_at(line, 40).as_deref(), Some("clearance"));
        assert_eq!(name_at(line, 55), None, "the answer");
        assert_eq!(name_at(line, 66), None, "the comment");
        assert_eq!(name_at("⌀ size = 2 mm", 3).as_deref(), Some("size"));
        assert_eq!(name_at("hole in inch =>", 2).as_deref(), Some("hole"));
    }

    #[test]
    fn a_name_is_changed_in_documents_and_calculations_alike() {
        let text = "# The peg diameter is what it is\npeg diameter = 5 mm\nbig peg diameter = 9 mm\nhole = peg diameter + 2 clearance => 5.2 mm\nnote = \"peg diameter\"\ntwice = 2 peg diameter # of the peg diameter\n";
        let expressions = ["peg diameter / 2", "2 peg diameter + big peg diameter", "sqrt(peg diameter/1 mm)", "clearance", "{not a calculation"]
            .map(String::from);
        let renamed = rename("peg diameter", "pin size", &[text.to_string()], &expressions).unwrap();
        assert_eq!(
            renamed.texts[0],
            "# The peg diameter is what it is\npin size = 5 mm\nbig peg diameter = 9 mm\nhole = pin size + 2 clearance => 5.2 mm\nnote = \"peg diameter\"\ntwice = 2 pin size # of the peg diameter\n"
        );
        assert_eq!(
            renamed.expressions,
            ["pin size / 2", "2 pin size + big peg diameter", "sqrt(pin size/1 mm)", "clearance", "{not a calculation"]
        );
        let column = rename("peg diameter", "stud", &["peg diameter  = 5 mm\nclearance     = 1 mm\n".into()], &[]).unwrap();
        assert_eq!(column.texts[0], "stud          = 5 mm\nclearance     = 1 mm\n");
        let refused = |to: &str| rename("peg diameter", to, &[text.to_string()], &[]).unwrap_err();
        assert_eq!(refused("mm"), "mm is a unit or a constant of Calcium's.");
        assert_eq!(refused("plug in depth"), "plug in depth cannot be the name of a value.");
        assert_eq!(refused(""), "Nothing cannot be the name of a value.");
    }

    #[test]
    fn a_number_is_set_in_its_definitions_own_unit() {
        let text = "peg diameter   = 5 mm   # across\nthick = 0.2 in\nturn = -30 deg\ncount = 4\nhole = peg diameter + 1 mm\n";
        let line = |set: Result<String, String>, at: usize| set.unwrap().split('\n').nth(at).unwrap().to_string();
        assert_eq!(line(set_number(text, 0, 7.5, "mm"), 0), "peg diameter   = 7.5 mm   # across");
        assert_eq!(line(set_number(text, 1, 7.62, "mm"), 1), "thick = 0.3 in");
        assert_eq!(line(set_number(text, 2, -15.0, "deg"), 2), "turn = -15 deg");
        assert_eq!(line(set_number(text, 3, 6.0, ""), 3), "count = 6");
        // What it may be out by stays, and its unit is still the unit.
        let measured = "wall = 5 ± 0.1 mm\nbore = 0.25 ±[+0.001, -0.0] in  # reamed\n";
        assert_eq!(line(set_number(measured, 0, 6.0, "mm"), 0), "wall = 6 ± 0.1 mm");
        assert_eq!(line(set_number(measured, 1, 12.7, "mm"), 1), "bore = 0.5 ±[+0.001, -0.0] in  # reamed");
        assert_eq!(set_number(text, 4, 6.0, "mm").unwrap_err(), "The value is not a plain number.");
    }

    /// A long table is read again in every scope inside its own, so it is told
    /// by its length, and only what it says of names is worked out.
    #[test]
    fn a_table_is_a_value_like_another() {
        let sizes = "wall = 2 mm\nsizes =\n  | kind | wall (mm) | of (wall) |\n  | - | - | - |\n  | wall | 2 wall | 3 |\n";
        let mut workspace = Workspace::new(&[]);
        let outer = workspace.read(sizes, None).unwrap();
        let inner = workspace
            .read("wall = 5 mm\na = sizes[\"wall\", \"wall\"]\nb = sizes[M3, \"wall\"] + sizes[M3, \"of\"]", Some(outer))
            .unwrap();
        let table = &workspace.report(outer).unwrap().names[1];
        assert_eq!((table.value.as_str(), &table.error), ("1 row", &None));
        assert_eq!(table.uses, ["wall"]);
        let names = &workspace.report(inner).unwrap().names;
        assert_eq!((names[1].value.as_str(), &names[1].error), ("10 mm", &None));
        assert_eq!(names[2].error.as_deref(), Some("There is no value named M3."));

        let wrong = workspace.read("t =\n  | a | b |\n  | - | - |\n  | 1 | 2 waal |", None).unwrap();
        let wrong = &workspace.report(wrong).unwrap().names[0];
        assert_eq!(wrong.error.as_deref(), Some("There is no value named waal."));

        // The names of its rows and columns are texts, and stay.
        let renamed = rename("wall", "side", &[sizes.to_string()], &[]).unwrap();
        assert_eq!(
            renamed.texts[0],
            "side = 2 mm\nsizes =\n  | kind | wall (mm) | of (side) |\n  | - | - | - |\n  | wall | 2 side | 3 |\n"
        );
    }
}
