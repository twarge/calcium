//! Rendering a document to Typst markup.
//!
//! Prose passes through with Typst's specials escaped, headings map to
//! Typst headings, and every calculation becomes a display equation with
//! its computed answer folded in: `x = body = answer`.
//!
//! Long names become symbols through a *symbols section*: a section headed
//! `Symbols` (or `Notation`), conventionally at the bottom of the document,
//! whose calculation lines pair a name with a Typst math expression in a
//! trailing comment:
//!
//! ```text
//! ## Symbols
//!
//!     operating current  # I
//!     threshold current  # I_"th"
//!     tank resistance    # R_2
//! ```
//!
//! Each line is a bare expression with a comment, so the engine evaluates
//! nothing and `calcium check` is oblivious to the section; the mapping is
//! read back through the engine's own lexer and parser rather than a second
//! grammar. The section applies to the whole document regardless of where it
//! sits, and typesets as a notation table.
//!
//! Names with no symbol fall back gracefully: units typeset through the
//! `fancy-units` package (`#unit[mA]`), single letters and Greek names stay
//! italic (`h`, `eta`), and anything else becomes quoted upright text, which
//! is the nudge to add it to the symbols section.
//!
//! A quantity — a number against nothing but units — becomes one
//! `#qty[...][...]` call, exponents and all: `31.6144 pW/sqrt(Hz)` typesets
//! as `#qty[31.6144][pW / Hz^0.5]`. Fractional exponents print as decimals
//! because fancy-units has no radical form and rejects `^(1/2)`. A number
//! fancy-units cannot read — group separators, a radix literal — stays in
//! math beside a plain `#unit[...]` call.
//!
//! Fenced code blocks are the document speaking other languages. A fence
//! tagged `typst` splices its body into the output verbatim — a diagram, a
//! table, anything Typst can say. Any other fence passes through whole,
//! which in Typst markup reads as the code listing it is. A document with a
//! `typst` fence also gets a preamble dictionary named `calcium`, mapping
//! every defined name to its computed value as typeset math, so raw markup
//! can quote results that stay live under recalculation:
//! `#calcium.at("trap capacitor")`.

mod expression;
mod plot;
mod units;

use std::collections::{HashMap, HashSet, VecDeque};

use crate::ast::*;
use expression::{is_greek, tight_unit, unit_word_like};

use crate::doc::{self, Block, BlockKind};
use crate::eval::Env;
use crate::lexer::Radix;
use crate::num::{Num, NumFormat};
use crate::parser::{parse_expr, parse_line};

/// One converted block, remembering where it came from so hard-wrapped
/// prose can reassemble into paragraphs and adjacent equations can align.
enum Piece {
    Prose { line: usize, text: String },
    Equation { line: usize, row: EquationRow },
    Raw(String),
}

/// Converts a whole document to Typst markup.
pub fn to_typst(source: &str) -> String {
    let mut env = Env::with_prelude();
    let (document, syntax) = doc::ParsedDocument::parse(source).evaluate_with_syntax(&mut env);

    // Answers by source line, in order, for folding into equations.
    let mut answers: HashMap<usize, VecDeque<&doc::Answer>> = HashMap::new();
    for answer in &document.answers {
        answers.entry(answer.line).or_default().push_back(answer);
    }

    // Sampled plots by source line, for typesetting as lilaq diagrams.
    let has_plots = !document.plots.is_empty();
    let mut plots: HashMap<usize, VecDeque<&crate::plot::Plot>> = HashMap::new();
    for plot in &document.plots {
        plots.entry(plot.line).or_default().push_back(plot);
    }

    let renderer = Renderer::new(&document.blocks, &syntax);

    let mut pieces: Vec<Piece> = Vec::new();
    // Rows collected for the notation table of the current symbols section.
    let mut notation: Vec<(String, String)> = Vec::new();
    let mut in_symbols = false;

    let flush_notation = |pieces: &mut Vec<Piece>, notation: &mut Vec<(String, String)>| {
        if notation.is_empty() {
            return;
        }
        let mut table =
            String::from("#table(\n  columns: 2,\n  stroke: none,\n  column-gutter: 1.5em,\n");
        for (symbol, name) in notation.iter() {
            table.push_str(&format!("  [${symbol}$], [{}],\n", escape_prose(name)));
        }
        table.push(')');
        pieces.push(Piece::Raw(table));
        notation.clear();
    };

    for (block, parsed) in document.blocks.iter().zip(&syntax) {
        match block.kind {
            BlockKind::Heading => {
                flush_notation(&mut pieces, &mut notation);
                let trimmed = block.lines[0].trim();
                let level = trimmed.chars().take_while(|c| *c == '#').count().min(6);
                let title = trimmed.trim_start_matches('#').trim();
                in_symbols = is_symbols_heading(title);
                pieces.push(Piece::Raw(format!(
                    "{} {}",
                    "=".repeat(level),
                    escape_prose(title)
                )));
            }
            BlockKind::Prose => pieces.push(Piece::Prose {
                line: block.line,
                text: escape_prose(block.lines[0].trim()),
            }),
            BlockKind::Code if in_symbols => {
                for line in &block.lines {
                    if let Some((name, symbol)) = symbol_mapping(line) {
                        notation.push((symbol, name));
                    }
                }
            }
            BlockKind::Code => {
                if let Some(table) = crate::table::read(block) {
                    if !matches!(
                        table.definition().stmt,
                        Stmt::Define {
                            body: Expr::Error(_),
                            ..
                        }
                    ) {
                        pieces.push(Piece::Raw(renderer.table(&table)));
                        continue;
                    }
                }
                let statements = &parsed.statements;
                // The classifier reads an unindented line with an operator as
                // a calculation, which sweeps up hard-wrapped prose like
                // "the shot-noise". Evaluation shrugs — nothing without `=>`
                // is computed — but typesetting must not: only what parses
                // cleanly as a definition or equation is worth an equation
                // here, and the rest reads better as the prose it was.
                let indented = block.lines[0]
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_whitespace());
                let calculates = indented
                    || statements.iter().any(|s| {
                        s.arrow
                            || matches!(
                                &s.stmt,
                                Stmt::Define { .. }
                                    | Stmt::Equation { .. }
                                    | Stmt::Directive { .. }
                            )
                            || matches!(&s.stmt, Stmt::Expr(Expr::Call(name, _)) if name == "plot")
                    });
                if !calculates || statements.iter().any(statement_holds_error) {
                    pieces.push(Piece::Prose {
                        line: block.line,
                        text: escape_prose(block.lines[0].trim()),
                    });
                    continue;
                }
                for (statement, slot) in statements.iter().zip(&parsed.slots) {
                    let answer = slot
                        .and_then(|slot| answers.get_mut(&slot.line))
                        .and_then(|q| q.pop_front());
                    // A plot statement typesets as its sampled diagram; one
                    // that failed to sample falls through and echoes as the
                    // equation it is.
                    if matches!(&statement.stmt, Stmt::Expr(Expr::Call(name, _)) if name == "plot")
                    {
                        let key = block.line + block.lines.len() - 1;
                        if let Some(plot) = plots.get_mut(&key).and_then(|queue| queue.pop_front())
                        {
                            pieces.push(Piece::Raw(renderer.lilaq(plot)));
                            continue;
                        }
                    }
                    if let Some(row) = renderer.statement(&statement.stmt, answer) {
                        pieces.push(Piece::Equation {
                            line: block.line,
                            row,
                        });
                    }
                }
            }
            BlockKind::Raw => {
                // A `typst` fence is the document speaking Typst directly:
                // its body splices in verbatim. Any other fence stays whole,
                // fence lines and all — Typst markup for a code listing.
                if fence_tag(&block.lines) == Some("typst") {
                    pieces.push(Piece::Raw(fence_body(&block.lines)));
                } else {
                    pieces.push(Piece::Raw(block.lines.join("\n")));
                }
            }
        }
    }
    flush_notation(&mut pieces, &mut notation);

    // A document that speaks raw Typst gets the `calcium` dictionary: every
    // defined name against its computed value, rendered exactly as an answer
    // would be, so a fence can quote results that follow the calculation.
    let speaks_typst = document
        .blocks
        .iter()
        .any(|b| b.kind == BlockKind::Raw && fence_tag(&b.lines) == Some("typst"));
    let dictionary = speaks_typst.then(|| {
        let mut entries = String::new();
        for name in &renderer.defined_order {
            let target = Expr::var(name);
            let value = env
                .eval_uncertain(&target)
                .unwrap_or_else(|| env.eval(&target));
            // A table is typeset where it stands, and is no one value.
            if Expr::has_error(&value) || crate::table::row_count(&value).is_some() {
                continue;
            }
            let text = doc::render_answer(&value, &env);
            let math = renderer.expr(&parse_expr(&text), Prec::Lowest);
            entries.push_str(&format!("  \"{name}\": ${math}$,\n"));
        }
        if entries.is_empty() {
            "#let calcium = (:)".to_string()
        } else {
            format!("#let calcium = (\n{entries})")
        }
    });

    assemble(pieces, dictionary, has_plots)
}

/// The info string of a fence's opening line: the `typst` of ```` ```typst ````.
fn fence_tag(lines: &[String]) -> Option<&str> {
    lines
        .first()?
        .trim_start_matches('`')
        .split_whitespace()
        .next()
}

/// A fence's body: the lines between the fence markers.
fn fence_body(lines: &[String]) -> String {
    let ticks = doc::fence_open(&lines[0]).unwrap_or(3);
    let mut body = &lines[1..];
    if body.last().is_some_and(|l| doc::fence_close(l, ticks)) {
        body = &body[..body.len() - 1];
    }
    body.join("\n")
}

/// Joins pieces into final markup: prose from adjacent source lines flows
/// back together into paragraphs, and equations from adjacent lines share
/// one aligned block, the way the source lined them up.
fn assemble(pieces: Vec<Piece>, preamble: Option<String>, has_plots: bool) -> String {
    let mut header = String::from(
        "// Generated by `calcium typst` — edit the .calcium source instead.\n\
         #import \"@preview/fancy-units:0.1.1\": fancy-units-configure, unit, qty\n",
    );
    if has_plots {
        header.push_str("#import \"@preview/lilaq:0.6.0\" as lq\n");
    }
    header.push_str("#fancy-units-configure(\n  per-mode: \"slash\",\n)");
    let mut out: Vec<String> = vec![header];
    out.extend(preamble);
    let mut index = 0;
    while index < pieces.len() {
        match &pieces[index] {
            Piece::Raw(text) => {
                out.push(text.clone());
                index += 1;
            }
            Piece::Prose { .. } => {
                let mut paragraph: Vec<&str> = Vec::new();
                let mut last = None;
                while let Some(Piece::Prose { line, text }) = pieces.get(index) {
                    if last.is_some_and(|l: usize| *line > l + 1) {
                        break;
                    }
                    paragraph.push(text);
                    last = Some(*line);
                    index += 1;
                }
                out.push(paragraph.join("\n"));
            }
            Piece::Equation { .. } => {
                let mut rows: Vec<&EquationRow> = Vec::new();
                let mut last = None;
                while let Some(Piece::Equation { line, row }) = pieces.get(index) {
                    if last.is_some_and(|l: usize| *line > l + 1) {
                        break;
                    }
                    rows.push(row);
                    last = Some(*line);
                    index += 1;
                }
                out.push(render_equations(&rows));
            }
        }
    }
    let mut text = out.join("\n\n");
    text.push('\n');
    text
}

/// Whether a statement carries a parse error anywhere in it.
fn statement_holds_error(statement: &Statement) -> bool {
    match &statement.stmt {
        Stmt::Define { body, .. } => Expr::has_error(body),
        Stmt::Equation { lhs, rhs } => Expr::has_error(lhs) || Expr::has_error(rhs),
        Stmt::Expr(expr) => Expr::has_error(expr),
        Stmt::SumDefine { .. } => false,
        Stmt::Directive { value, .. } => value.as_ref().map(Expr::has_error).unwrap_or(false),
    }
}

fn is_symbols_heading(title: &str) -> bool {
    let lower = title.trim().to_lowercase();
    lower == "symbols" || lower == "notation"
}

/// Reads one `name # symbol` line of a symbols section. The head must be a
/// bare name — parsed by the real parser, so multi-word names just work — and
/// the symbol is the comment text, taken verbatim as Typst math.
fn symbol_mapping(line: &str) -> Option<(String, String)> {
    let at = comment_byte(line)?;
    let (head, tail) = line.split_at(at);
    let symbol = tail.trim_start_matches('#').trim();
    if symbol.is_empty() {
        return None;
    }
    match parse_line(head).as_slice() {
        [
            Statement {
                stmt: Stmt::Expr(Expr::Var(name)),
                arrow: false,
                ..
            },
        ] => Some((name.clone(), symbol.to_string())),
        _ => None,
    }
}

/// Byte offset of a line's `#` comment, via the engine's lexer — which
/// reports in UTF-16, the currency of text views, so convert back.
fn comment_byte(line: &str) -> Option<usize> {
    let utf16 = crate::lexer::comment_start(line)?;
    let mut count = 0;
    for (byte, ch) in line.char_indices() {
        if count >= utf16 {
            return Some(byte);
        }
        count += ch.len_utf16();
    }
    Some(line.len())
}

/// One display equation: an optional left-hand side to align on, and the
/// pieces that follow it, joined by `=`.
struct EquationRow {
    lhs: Option<String>,
    rest: Vec<String>,
}

fn render_equations(rows: &[&EquationRow]) -> String {
    let aligned = rows.len() > 1;
    let mut lines = Vec::new();
    for row in rows {
        let mut line = String::new();
        if let Some(lhs) = &row.lhs {
            line.push_str(lhs);
            line.push_str(if aligned { " &= " } else { " = " });
        }
        line.push_str(&row.rest.join(" = "));
        lines.push(line);
    }
    if aligned {
        format!("$ {} $", lines.join(" \\\n  "))
    } else {
        format!("$ {} $", lines.join(" "))
    }
}

/// Escapes a line of prose for Typst markup. `*` and `_` pass through —
/// Markdown emphasis and Typst emphasis agree closely enough — but the
/// characters that switch Typst into another mode do not.
fn escape_prose(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\\' | '#' | '$' | '@' | '<' => {
                out.push('\\');
                out.push(c);
            }
            _ => out.push(c),
        }
    }
    // `//` would start a Typst comment mid-sentence.
    out.replace("//", "\\/\\/")
}

// ---------------------------------------------------------------------------
// Expressions
// ---------------------------------------------------------------------------

/// Binding strength, used to decide where parentheses are required.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Prec {
    Lowest,
    Add,
    Mul,
    Atom,
}

struct Renderer {
    symbols: HashMap<String, String>,
    defined: HashSet<String>,
    /// Names the document itself declared as units with `@unit`.
    declared: HashSet<String>,
    /// Parameterless definitions in first-appearance order — the keys of
    /// the preamble dictionary.
    defined_order: Vec<String>,
    env: Env,
    fmt: NumFormat,
}

impl Renderer {
    fn new(blocks: &[Block], syntax: &[doc::BlockSyntax]) -> Renderer {
        let mut symbols = HashMap::new();
        let mut defined = HashSet::new();
        let mut declared = HashSet::new();
        let mut defined_order: Vec<String> = Vec::new();
        let mut in_symbols = false;
        for (block, parsed) in blocks.iter().zip(syntax) {
            match block.kind {
                BlockKind::Heading => {
                    let title = block.lines[0].trim().trim_start_matches('#').trim();
                    in_symbols = is_symbols_heading(title);
                }
                BlockKind::Code if in_symbols => {
                    for line in &block.lines {
                        if let Some((name, symbol)) = symbol_mapping(line) {
                            symbols.insert(name, symbol);
                        }
                    }
                }
                BlockKind::Code => {
                    for statement in &parsed.statements {
                        match &statement.stmt {
                            Stmt::Define { name, params, .. } => {
                                if defined.insert(name.clone()) && params.is_none() {
                                    defined_order.push(name.clone());
                                }
                            }
                            Stmt::SumDefine { name } => {
                                if defined.insert(name.clone()) {
                                    defined_order.push(name.clone());
                                }
                            }
                            Stmt::Directive { name, value }
                                if matches!(name.as_str(), "@unit" | "@units") =>
                            {
                                declared.extend(doc::unit_names(value.as_ref()));
                            }
                            _ => {}
                        }
                    }
                }
                BlockKind::Prose | BlockKind::Raw => {}
            }
        }
        Renderer {
            symbols,
            defined,
            declared,
            defined_order,
            env: Env::with_prelude(),
            fmt: NumFormat::default(),
        }
    }

    /// A table as a table, under the name it defines.
    fn table(&self, table: &crate::table::Table) -> String {
        let text = |cell: &str| {
            let mut out = escape_prose(&cell.replace("\\|", "|"));
            for mark in ['[', ']', '*', '_', '`'] {
                out = out.replace(mark, &format!("\\{mark}"));
            }
            format!("[{out}]")
        };
        let headings: Vec<String> = table.headings.iter().map(|heading| text(heading)).collect();
        let mut out = format!(
            "#figure(\n  table(\n    columns: {},\n    table.header({}),\n",
            headings.len(),
            headings.join(", ")
        );
        for row in &table.rows {
            let cells = row.iter().enumerate().map(|(column, cell)| {
                let value = parse_expr(&cell.replace("\\|", "|"));
                match column == 0 || cell.is_empty() || Expr::has_error(&value) {
                    true => text(cell),
                    false => format!("[${}$]", self.expr(&value, Prec::Lowest)),
                }
            });
            out.push_str(&format!("    {},\n", cells.collect::<Vec<_>>().join(", ")));
        }
        out.push_str(&format!("  ),\n  caption: {},\n)", text(&table.name)));
        out
    }

    /// One statement as an equation row, or nothing for statements with no
    /// typeset form (directives, `+=` headers).
    fn statement(&self, stmt: &Stmt, answer: Option<&doc::Answer>) -> Option<EquationRow> {
        let answer_math = answer
            .filter(|a| !a.is_error && !a.text.is_empty())
            .map(|a| self.expr(&parse_expr(&a.text), Prec::Lowest));
        match stmt {
            Stmt::Define { name, params, body } => {
                let mut lhs = self.name(name);
                if let Some(params) = params {
                    let list: Vec<String> = params.iter().map(|p| self.name(p)).collect();
                    // The space matters: a letter or string subscript would
                    // swallow a directly attached argument list.
                    lhs.push_str(&format!(" ({})", list.join(", ")));
                }
                let mut rest = vec![self.expr(body, Prec::Lowest)];
                rest.extend(answer_math);
                Some(EquationRow {
                    lhs: Some(lhs),
                    rest,
                })
            }
            Stmt::Equation { lhs, rhs } => Some(EquationRow {
                lhs: Some(self.expr(lhs, Prec::Lowest)),
                rest: vec![self.expr(rhs, Prec::Lowest)],
            }),
            Stmt::Expr(expr) => {
                let rendered = self.expr(expr, Prec::Lowest);
                match answer_math {
                    Some(answer) => Some(EquationRow {
                        lhs: Some(rendered),
                        rest: vec![answer],
                    }),
                    None => Some(EquationRow {
                        lhs: None,
                        rest: vec![rendered],
                    }),
                }
            }
            Stmt::SumDefine { .. } | Stmt::Directive { .. } => None,
        }
    }

    /// A name as Typst math: its declared symbol, a fancy-units unit, a bare
    /// letter, or quoted text as the last resort.
    fn name(&self, name: &str) -> String {
        if let Some(symbol) = self.symbols.get(name) {
            return symbol.clone();
        }
        if self.is_unit(name) {
            // Word-like names go to fancy-units; a currency symbol would
            // derail its parser — `$` opens math inside the body — so those
            // stay quoted.
            return if unit_word_like(name) {
                format!("#unit[{name}]")
            } else {
                format!("\"{name}\"")
            };
        }
        if name.chars().count() == 1 || is_greek(name) {
            return name.to_string();
        }
        format!("\"{name}\"")
    }
}

#[cfg(test)]
mod tests;
