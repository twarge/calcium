//! The document layer: turning a `.calcium` file into blocks, evaluating them
//! top to bottom, and writing answers back after each `=>`.
//!
//! A document is Markdown in which some lines are calculations. The rule: an
//! indented line is code; an unindented line is guessed at, and unindented text
//! ending in sentence punctuation is prose.
//!
//! A Markdown fence — three backticks at the start of a line — opens a raw
//! block that runs to the closing fence, blank lines and all. The engine
//! never evaluates one; the Typst converter gives fences their meaning.

use crate::ast::*;
use crate::eval::{Ctx, Def, Env};
use crate::format::render_with;
use crate::num::NumFormat;
use crate::parser::parse_line;
use crate::solve;
use crate::table::Part;

/// One logical unit of the document: a run of source lines that parse
/// together, because continuation lines are indented further than the first.
#[derive(Clone, Debug)]
pub struct Block {
    /// Index of the first source line, 0-based.
    pub line: usize,
    /// The source lines making up this block.
    pub lines: Vec<String>,
    pub kind: BlockKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockKind {
    Prose,
    Heading,
    Code,
    /// A fenced code block, fence lines included. Verbatim foreign text: the
    /// engine skips it, and the Typst converter splices a `typst`-tagged
    /// fence through as raw markup and typesets any other as a code listing.
    Raw,
}

/// An answer to be shown after a `=>`.
#[derive(Clone, Debug)]
pub struct Answer {
    /// The source line the `=>` sits on.
    pub line: usize,
    pub text: String,
    pub is_error: bool,
    /// Where on that line the answer is written: the byte range running
    /// from just past the arrow to the end of whatever answer is there now.
    pub span: (usize, usize),
    /// The same range in UTF-16 units — what a text view counts in.
    pub span_utf16: (usize, usize),
}

/// Where one `=>` and its answer sit in the source.
///
/// Read off the parser's tokens rather than searched for in the text, so
/// an arrow inside a string literal is not an arrow, `⇒` is one, and each
/// `;`-separated statement on a line owns its own answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AnswerSlot {
    /// The source line, 0-based.
    pub line: usize,
    /// Byte offset of the arrow within that line.
    pub arrow: usize,
    /// Byte range of the answer: from just past the arrow to the
    /// statement's `;`, the trailing comment, or the end of the line.
    pub start: usize,
    pub end: usize,
}

/// The slot of each statement in a block, `None` for one without an arrow.
pub(crate) fn answer_slots(block: &Block, text: &str, statements: &[Statement]) -> Vec<Option<AnswerSlot>> {
    // Each line's place in the joined text: where its trimmed content
    // starts there, and how much leading whitespace the trim removed.
    let mut places = Vec::with_capacity(block.lines.len());
    let mut at = 0;
    for (line, (code, whole)) in block.lines.iter().zip(contributions(block)) {
        places.push((at, line.len() - line.trim_start().len(), code.len(), whole));
        at += code.len() + 1;
    }
    statements
        .iter()
        .map(|statement| {
            let (arrow, start, end) = statement.answer?;
            let index = places
                .iter()
                .position(|&(from, _, len, _)| arrow >= from && start <= from + len)?;
            let (from, lead, len, whole) = places[index];
            let line = &block.lines[index];
            // An answer never runs past its own line.
            let mut end = end.clamp(start, from + len);
            let slot_end = if end == from + len && whole {
                // To the very end, trailing whitespace included.
                line.len()
            } else if end == from + len {
                // Up to the comment this line ends with.
                lead + len
            } else {
                // A comment follows: leave the space before it alone.
                if text[end..].starts_with('#') {
                    end = start + text[start..end].trim_end().len();
                }
                lead + end - from
            };
            Some(AnswerSlot {
                line: block.line + index,
                arrow: lead + arrow - from,
                start: lead + start - from,
                end: slot_end,
            })
        })
        .collect()
}

/// Every answer slot in a document, in source order, without evaluating.
pub fn answer_slot_list(source: &str) -> Vec<AnswerSlot> {
    let mut out = Vec::new();
    for block in split_blocks(source) {
        if block.kind != BlockKind::Code {
            continue;
        }
        let (text, statements) = read(&block);
        out.extend(answer_slots(&block, &text, &statements).into_iter().flatten());
    }
    out
}

#[derive(Clone, Debug, Default)]
pub struct Document {
    pub blocks: Vec<Block>,
    pub answers: Vec<Answer>,
    /// Every `plot(...)` in the document, sampled with the environment as
    /// it stood at that line.
    pub plots: Vec<crate::plot::Plot>,
}

/// Splits source into blocks. A line indented further than the block's first
/// line continues that block.
pub fn split_blocks(source: &str) -> Vec<Block> {
    let lines: Vec<&str> = source.lines().collect();
    let mut blocks: Vec<Block> = Vec::new();
    let mut index = 0;

    while index < lines.len() {
        let line = lines[index];
        if line.trim().is_empty() {
            index += 1;
            continue;
        }
        // A fence swallows everything to its closing fence — blank lines
        // included — or to the end of the document, as Markdown has it.
        if let Some(ticks) = fence_open(line) {
            let start = index;
            let mut collected = vec![line.to_string()];
            index += 1;
            while index < lines.len() {
                let next = lines[index];
                collected.push(next.to_string());
                index += 1;
                if fence_close(next, ticks) {
                    break;
                }
            }
            blocks.push(Block {
                line: start,
                lines: collected,
                kind: BlockKind::Raw,
            });
            continue;
        }

        let indent = indent_of(line);
        let kind = classify(line);

        let mut collected = vec![line.to_string()];
        let start = index;
        index += 1;

        // A `name +=` line never takes continuations: the definitions below
        // it are separate blocks that it accumulates, not part of its own
        // expression.
        let is_sum_header = line.trim_end().ends_with("+=");
        // Only code blocks take continuations; prose lines stand alone.
        if kind == BlockKind::Code && !is_sum_header {
            while index < lines.len() {
                let next = lines[index];
                if next.trim().is_empty() || indent_of(next) <= indent {
                    break;
                }
                // A more-indented line that is itself a definition starts a new
                // block; this is what makes the `+=` summing form work.
                collected.push(next.to_string());
                index += 1;
            }
        }

        blocks.push(Block {
            line: start,
            lines: collected,
            kind,
        });
    }
    blocks
}

fn indent_of(line: &str) -> usize {
    line.chars()
        .take_while(|c| c.is_whitespace())
        .map(|c| if c == '\t' { 4 } else { 1 })
        .sum()
}

/// The number of backticks opening a fence, if this line opens one: three or
/// more at the start of an unindented line, with the info string after them.
pub(crate) fn fence_open(line: &str) -> Option<usize> {
    if !line.starts_with("```") {
        return None;
    }
    Some(line.chars().take_while(|c| *c == '`').count())
}

/// Whether a line closes a fence of `ticks` backticks: at least as many, and
/// nothing else on the line.
pub(crate) fn fence_close(line: &str, ticks: usize) -> bool {
    let trimmed = line.trim();
    !trimmed.is_empty()
        && trimmed.chars().all(|c| c == '`')
        && trimmed.chars().count() >= ticks
}

/// Decides whether a line is prose or a calculation.
fn classify(line: &str) -> BlockKind {
    let trimmed = line.trim();
    // Indented lines are code by fiat — before the heading test, because an
    // indented `#` line is a commented-out calculation, not a heading.
    // Headings live at the margin.
    if indent_of(line) > 0 {
        return BlockKind::Code;
    }
    if trimmed.starts_with('#') && !trimmed.starts_with("#?") {
        return BlockKind::Heading;
    }
    // Markdown list items and link definitions are prose.
    if trimmed.starts_with("* ")
        || trimmed.starts_with("- ")
        || trimmed.starts_with("> ")
        || (trimmed.starts_with('[') && trimmed.contains("]:"))
    {
        return BlockKind::Prose;
    }
    // An explicit `=>` always means the author wants an answer — unless it is
    // inside `inline code`, where the prose is talking *about* the operator.
    // `#?` likewise: it is an autocomplete request, and it must win over the
    // sentence-punctuation test below, which would otherwise read the `?` as
    // the end of a question.
    let outside = crate::check::outside_code_spans(trimmed);
    if outside.contains("=>") || outside.contains('⇒') || outside.contains("#?") {
        return BlockKind::Code;
    }
    // Otherwise: prose if it ends with sentence punctuation.
    if trimmed.ends_with('.')
        || trimmed.ends_with('!')
        || trimmed.ends_with('?')
        || trimmed.ends_with(':')
        || trimmed.ends_with(',')
    {
        return BlockKind::Prose;
    }
    // A bare line with no operators at all reads as prose.
    if !trimmed.contains(['=', '+', '-', '*', '/', '^', '(']) {
        return BlockKind::Prose;
    }
    BlockKind::Code
}

/// What each line of a block contributes to the joined text: its code,
/// trimmed, and whether that runs to the end of the line. A comment on a
/// line that is continued below ends at that line, so it is left out —
/// joined in, it would swallow every continuation line after it.
fn contributions(block: &Block) -> Vec<(&str, bool)> {
    let last = block.lines.len() - 1;
    block
        .lines
        .iter()
        .enumerate()
        .map(|(index, line)| {
            let trimmed = line.trim();
            match crate::lexer::comment_byte(trimmed) {
                Some(at) if index < last => (trimmed[..at].trim_end(), false),
                _ => (trimmed, true),
            }
        })
        .collect()
}

/// Joins a block's lines into one logical line for the parser.
pub(crate) fn joined(block: &Block) -> String {
    contributions(block)
        .iter()
        .map(|(code, _)| *code)
        .collect::<Vec<_>>()
        .join(" ")
}

/// A block's joined text and the statements in it. A table is one statement,
/// read line by line: its joined text says nothing of where a row ends.
pub(crate) fn read(block: &Block) -> (String, Vec<Statement>) {
    let text = joined(block);
    let statements = match crate::table::read(block) {
        Some(table) => vec![table.definition()],
        None => parse_line(&text),
    };
    (text, statements)
}

/// Evaluates a whole document, producing an answer for every `=>`.
pub fn evaluate(source: &str) -> Document {
    let mut env = Env::with_prelude();
    evaluate_in(source, &mut env)
}

pub fn evaluate_in(source: &str, env: &mut Env) -> Document {
    // A fresh document should not inherit taint residue from the last one.
    crate::eval::reset_taints();
    let blocks = split_blocks(source);
    let mut answers = Vec::new();
    let mut plots = Vec::new();

    // `name +=` sums the definitions that follow it, until something that is
    // not an indented definition comes along.
    let mut pending_sum: Option<PendingSum> = None;

    for block in &blocks {
        if block.kind != BlockKind::Code {
            // A heading or paragraph closes any open summing definition.
            if let Some(sum) = pending_sum.take() {
                sum.close(env);
            }
            continue;
        }

        // Dedenting out of the summing block closes it too.
        if let Some(sum) = &pending_sum {
            if indent_of(&block.lines[0]) <= sum.indent {
                pending_sum.take().unwrap().close(env);
            }
        }

        let (text, statements) = read(block);
        // Where each statement's answer goes.
        let slots = answer_slots(block, &text, &statements);

        for (statement, slot) in statements.into_iter().zip(slots) {
            // A fresh work budget per statement: one runaway answer becomes
            // an error while the rest of the document still evaluates.
            crate::eval::refuel();
            let mut result: Option<Expr> = None;

            match &statement.stmt {
                Stmt::Define { name, params, body } => {
                    // Feed a running `+=` accumulator.
                    if let Some(sum) = pending_sum.as_mut() {
                        sum.parts.push(Expr::var(name));
                    }
                    env.define(name, params.clone(), body.clone());
                    if statement.arrow {
                        let target = Expr::var(name);
                        result = Some(
                            env.eval_uncertain(&target)
                                .unwrap_or_else(|| env.eval(&target)),
                        );
                    }
                }
                Stmt::SumDefine { name } => {
                    if let Some(sum) = pending_sum.take() {
                        sum.close(env);
                    }
                    pending_sum = Some(PendingSum {
                        name: name.clone(),
                        parts: Vec::new(),
                        indent: indent_of(&block.lines[0]),
                    });
                }
                Stmt::Equation { lhs, rhs } => {
                    env.push_equation(lhs.clone(), rhs.clone());
                    if statement.arrow {
                        result = Some(env.eval(&Expr::Relation(
                            Box::new(lhs.clone()),
                            Box::new(rhs.clone()),
                        )));
                    }
                }
                Stmt::Directive { name, value } => {
                    apply_directive(env, name, value.as_ref());
                }
                Stmt::Expr(expr) => {
                    if let Some(sum) = pending_sum.take() {
                        sum.close(env);
                    }
                    // A plot samples against the environment as it stands
                    // here, arrow or no arrow; the drawing belongs below
                    // the block it was asked on.
                    if let Expr::Call(name, args) = expr {
                        if name == "plot" {
                            if let Some(mut plot) = crate::plot::sample(env, args) {
                                plot.line = block.line + block.lines.len() - 1;
                                plots.push(plot);
                            }
                        }
                    }
                    if statement.arrow {
                        result = Some(
                            env.eval_uncertain(expr)
                                .unwrap_or_else(|| solve::evaluate_or_solve(env, expr)),
                        );
                    }
                }
            }

            if statement.arrow {
                // A statement with an arrow always has a slot; the fallback
                // is the end of the block's last line.
                let slot = slot.unwrap_or_else(|| {
                    let last = block.lines.len() - 1;
                    let len = block.lines[last].len();
                    AnswerSlot { line: block.line + last, arrow: len, start: len, end: len }
                });
                let source_line = &block.lines[slot.line - block.line];
                let utf16 = |byte: usize| source_line[..byte].encode_utf16().count();
                let value = result.unwrap_or_else(|| Expr::Error("no result".to_string()));
                // An error anywhere in the result makes the whole answer an
                // error, and the message alone is far more use than the
                // half-built expression it was found in.
                let text = match first_error(&value) {
                    Some(message) => message,
                    None => render_answer(&value, env),
                };
                answers.push(Answer {
                    line: slot.line,
                    span: (slot.start, slot.end),
                    span_utf16: (utf16(slot.start), utf16(slot.end)),
                    text,
                    is_error: holds_error(&value),
                });
            }
        }
    }

    if let Some(sum) = pending_sum.take() {
        sum.close(env);
    }

    Document { blocks, answers, plots }
}

/// An open `name +=` accumulator.
struct PendingSum {
    name: String,
    parts: Vec<Expr>,
    indent: usize,
}

impl PendingSum {
    fn close(self, env: &mut Env) {
        env.define(&self.name, None, Expr::add(self.parts));
    }
}

/// A value rendered the way an answer prints. One special case: a value
/// that is nothing but units keeps an explicit coefficient — `1 kHz`, not
/// the bare `kHz` canonicalization leaves behind — so a quantity of one
/// reads as the quantity it is. Conversions render their own magnitude,
/// hence the leading-digit check, and a pure reciprocal like `1/Hz`
/// already leads with its 1.
pub(crate) fn render_answer(value: &Expr, env: &Env) -> String {
    let rendered = render_with(value, &env.fmt);
    if is_pure_units(value, env)
        && has_positive_unit(value)
        && !rendered.starts_with(|c: char| c.is_ascii_digit())
    {
        return format!("1 {rendered}");
    }
    rendered
}

/// Whether a value is purely units: unit names, possibly under numeric
/// powers, and nothing else.
fn is_pure_units(expr: &Expr, env: &Env) -> bool {
    match expr {
        Expr::Var(name) => env.is_unit_name(name),
        Expr::Pow(base, exp) => is_pure_units(base, env) && exp.as_num().is_some(),
        Expr::Mul(factors) => {
            !factors.is_empty() && factors.iter().all(|f| is_pure_units(f, env))
        }
        _ => false,
    }
}

/// Whether any unit factor carries a positive exponent, so the rendered
/// form has a numerator for the 1 to sit against.
fn has_positive_unit(expr: &Expr) -> bool {
    match expr {
        Expr::Var(_) => true,
        Expr::Pow(_, exp) => exp.as_num().map(|n| !n.is_negative()).unwrap_or(true),
        Expr::Mul(factors) => factors.iter().any(has_positive_unit),
        _ => false,
    }
}

/// The first error message in a result, if there is one.
fn first_error(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Error(message) => Some(message.clone()),
        Expr::Add(items) | Expr::Mul(items) => items.iter().find_map(first_error),
        Expr::Matrix(rows) => rows.iter().flatten().find_map(first_error),
        Expr::Dict(entries) => entries.iter().find_map(|(_, value)| first_error(value)),
        Expr::Pow(a, b) | Expr::Convert(a, b) | Expr::Relation(a, b) | Expr::PlusMinus(a, b) => {
            first_error(a).or_else(|| first_error(b))
        }
        Expr::Call(_, args) => args.iter().find_map(|a| first_error(&a.value)),
        Expr::Abs(a) | Expr::Not(a) | Expr::Transpose(a) => first_error(a),
        Expr::If(c, t, f) => first_error(c).or_else(|| first_error(t)).or_else(|| first_error(f)),
        _ => None,
    }
}

/// Whether an error is anywhere in the result, not just at the top. A nested
/// error means the printed answer is not valid source text.
pub(crate) fn holds_error(expr: &Expr) -> bool {
    match expr {
        Expr::Error(_) => true,
        Expr::Add(items) | Expr::Mul(items) => items.iter().any(holds_error),
        Expr::Matrix(rows) => rows.iter().flatten().any(holds_error),
        Expr::Dict(entries) => entries.iter().any(|(_, value)| holds_error(value)),
        Expr::Pow(a, b) | Expr::Convert(a, b) | Expr::Relation(a, b) | Expr::PlusMinus(a, b) => {
            holds_error(a) || holds_error(b)
        }
        Expr::Call(_, args) => args.iter().any(|a| holds_error(&a.value)),
        Expr::Abs(a) | Expr::Not(a) | Expr::Transpose(a) => holds_error(a),
        Expr::If(c, t, f) => holds_error(c) || holds_error(t) || holds_error(f),
        _ => false,
    }
}

fn apply_directive(env: &mut Env, name: &str, value: Option<&Expr>) {
    // Directives change how bodies evaluate without touching a definition.
    env.clear_value_cache();
    let key = name.trim_start_matches('@');
    match key {
        "precision" | "p" | "prec" => {
            if let Some(n) = value
                .map(|v| env.eval(v))
                .and_then(|v| v.as_num().and_then(|n| n.to_i64()))
            {
                // Guard against `@p = 1000` asking for a thousand digits.
                env.fmt.precision = n.clamp(0, 40) as usize;
            }
        }
        "group" | "g" | "grouping" => {
            if let Some(v) = value.map(|v| env.eval(v)) {
                env.fmt.grouping = !matches!(v, Expr::Bool(false))
                    && !matches!(&v, Expr::Num(n, _) if n.is_zero());
            }
        }
        "sigfigs" | "sigfig" | "sf" => {
            env.sigfigs = match value.map(|v| env.eval(v)) {
                None => true,
                Some(v) => {
                    !matches!(v, Expr::Bool(false))
                        && !matches!(&v, Expr::Num(n, _) if n.is_zero())
                        && !matches!(&v, Expr::Var(word) if word == "off" || word == "no")
                }
            };
        }
        "unit" | "units" => {
            for name in unit_names(value) {
                env.declare_unit(&name);
            }
        }
        culture => apply_culture(&mut env.fmt, culture),
    }
}

/// The names a `@unit = burrito` directive declares: bare names, alone or
/// under a product — `@unit = burrito * taco` declares both. Anything else
/// in the value is ignored, as directives do.
pub(crate) fn unit_names(value: Option<&Expr>) -> Vec<String> {
    fn collect(expr: &Expr, out: &mut Vec<String>) {
        match expr {
            Expr::Var(name) => out.push(name.clone()),
            Expr::Mul(factors) => factors.iter().for_each(|f| collect(f, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    if let Some(value) = value {
        collect(value, &mut out);
    }
    out
}

/// `@fr-FR` and friends. Only the separators matter to the engine. Switching
/// culture also restores grouping, so `3 141,59` still groups after an earlier
/// `@group = false`.
fn apply_culture(fmt: &mut NumFormat, culture: &str) {
    fmt.grouping = true;
    let comma_decimal = matches!(
        culture.split('-').next().unwrap_or(""),
        "fr" | "de" | "es" | "it" | "pt" | "nl" | "ru" | "pl" | "tr" | "sv" | "da" | "fi" | "cs"
            | "id" | "vi" | "ro" | "uk" | "el" | "hu" | "nb" | "ca"
    );
    if comma_decimal {
        fmt.decimal_sep = ',';
        fmt.group_sep = if culture.starts_with("fr") {
            '\u{202f}' // narrow no-break space, as French convention wants
        } else {
            '.'
        };
    } else {
        fmt.decimal_sep = '.';
        fmt.group_sep = ',';
    }
}

/// Rewrites a document so every `=>` is followed by its freshly computed
/// answer. This is what a UI layer applies to the text buffer.
pub fn rewrite(source: &str) -> String {
    let document = evaluate(source);
    let mut lines: Vec<String> = source.lines().map(|l| l.to_string()).collect();
    // Back to front, so a line holding several answers keeps the earlier
    // spans valid while the later ones are written.
    for answer in document.answers.iter().rev() {
        if let Some(line) = lines.get_mut(answer.line) {
            let (start, end) = answer.span;
            line.replace_range(start..end, &format!(" {}", answer.text));
        }
    }
    lines.join("\n")
}

/// How a source line reads, and where its comment starts if it has one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LineInfo {
    pub kind: BlockKind,
    /// UTF-16 offset of a trailing `#` comment within the line.
    pub comment: Option<usize>,
    /// UTF-16 offset of a `#?` autocomplete request.
    pub query: Option<usize>,
    /// UTF-16 offset and length of a name this line *re*defines — one that
    /// the prelude already provides, or that the document defined earlier.
    /// The tesla incident is why an editor wants to mark these.
    pub redefines: Option<(usize, usize)>,
    /// Heading depth, for headings: the number of leading `#`, capped at 6.
    pub heading_level: Option<u8>,
    /// For a continuation line, the line its block starts on. A block's lines
    /// are one statement; an editor inserting a whole line — a directive —
    /// must go above this line, not mid-block where it would splice in.
    pub block_start: Option<usize>,
}

/// How each source line reads, with its comment, one entry per line.
pub fn line_info(source: &str) -> Vec<LineInfo> {
    let kinds = line_kinds(source);
    let mut infos: Vec<LineInfo> = source
        .lines()
        .enumerate()
        .map(|(i, line)| {
            let kind = kinds.get(i).copied().unwrap_or(BlockKind::Prose);
            LineInfo {
                kind,
                // Only a calculation can carry these; a `#` on a prose line is
                // Markdown, and at the start of one it is a heading.
                comment: match kind {
                    BlockKind::Code => crate::lexer::comment_start(line),
                    _ => None,
                },
                query: match kind {
                    BlockKind::Code => crate::lexer::query_start(line),
                    _ => None,
                },
                redefines: None,
                heading_level: match kind {
                    BlockKind::Heading => Some(
                        line.trim_start()
                            .chars()
                            .take_while(|c| *c == '#')
                            .count()
                            .min(6) as u8,
                    ),
                    _ => None,
                },
                block_start: None,
            }
        })
        .collect();

    // Second pass for redefinitions, which need document order: a name is a
    // redefinition if the prelude provides it or an earlier block defined it.
    let env = Env::with_prelude();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let lines: Vec<&str> = source.lines().collect();
    for block in split_blocks(source) {
        for offset in 1..block.lines.len() {
            if let Some(slot) = infos.get_mut(block.line + offset) {
                slot.block_start = Some(block.line);
            }
        }
        if block.kind != BlockKind::Code {
            continue;
        }
        // In a table's line a `#` is a comment only after the last bar.
        for (offset, parts) in crate::table::parts(&block).unwrap_or_default().iter().enumerate().skip(1) {
            if let Some(slot) = infos.get_mut(block.line + offset) {
                let line = &block.lines[offset];
                slot.comment = parts
                    .iter()
                    .find(|(part, _)| *part == Part::Comment)
                    .map(|(_, at)| line[..at.start].encode_utf16().count());
            }
        }
        for statement in read(&block).1 {
            let name = match &statement.stmt {
                Stmt::Define { name, .. } => name.clone(),
                Stmt::SumDefine { name } => name.clone(),
                _ => continue,
            };
            let already = seen.contains(&name) || env.prelude_defines(&name);
            if already {
                // The name sits on the block's first line, textually before
                // its `=`; the first occurrence is the definition site.
                if let Some(line) = lines.get(block.line) {
                    if let Some(byte) = line.find(name.as_str()) {
                        let offset = line[..byte].encode_utf16().count();
                        let length = name.encode_utf16().count();
                        if let Some(slot) = infos.get_mut(block.line) {
                            slot.redefines = Some((offset, length));
                        }
                    }
                }
            }
            seen.insert(name);
        }
    }
    infos
}

/// How each source line reads, one entry per line.
///
/// Exposed so an editor can colour prose differently from calculations without
/// inventing its own rule. The two must agree: a line the engine treats as a
/// calculation but the editor greys out as prose looks broken, and the
/// heuristic here is subtler than it first appears.
pub fn line_kinds(source: &str) -> Vec<BlockKind> {
    let mut kinds = vec![BlockKind::Prose; source.lines().count()];
    for block in split_blocks(source) {
        for offset in 0..block.lines.len() {
            if let Some(slot) = kinds.get_mut(block.line + offset) {
                *slot = block.kind;
            }
        }
    }
    kinds
}

/// Removes the answer after every `=>`, leaving the arrow in place.
///
/// The editor keeps answers out of the text buffer while you type — they are
/// shown alongside instead — and materializes them again on save. Stripping
/// here rather than in the UI keeps one implementation of "which `=>` is real",
/// including the rule that an arrow inside `inline code` is prose.
pub fn strip_answers(source: &str) -> String {
    let mut out: Vec<String> = source.lines().map(|l| l.to_string()).collect();
    // Slots come from code blocks only, so a fence's arrows — Typst writes
    // its lambdas with `=>` — and prose about the operator are left alone.
    for slot in answer_slot_list(source).iter().rev() {
        if let Some(line) = out.get_mut(slot.line) {
            line.replace_range(slot.start..slot.end, "");
        }
    }
    let mut text = out.join("\n");
    if source.ends_with('\n') {
        text.push('\n');
    }
    text
}

/// One coloured span within a source line, in UTF-16 units — what a text
/// view counts in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TokenSpan {
    pub offset: usize,
    pub length: usize,
    pub class: TokenClass,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenClass {
    Number,
    Str,
    Operator,
    Keyword,
    Function,
    /// The name being defined on this line, left of its `=`.
    Definition,
    Name,
    Directive,
}

/// Lexical token spans for every line, one entry per source line; empty for
/// prose and headings, which are not calculations and take no code colours.
///
/// From the same lexer that evaluation uses, so an editor colouring by these
/// can never disagree with what the engine computes. Spans stop at the `=>`:
/// what follows is the answer, which the editor styles as an answer.
pub fn tokens(source: &str) -> Vec<Vec<TokenSpan>> {
    let mut spans = vec![Vec::new(); source.lines().count()];
    for block in split_blocks(source).iter().filter(|block| block.kind == BlockKind::Code) {
        let table = crate::table::parts(block);
        for (offset, line) in block.lines.iter().enumerate() {
            spans[block.line + offset] = match &table {
                Some(parts) if offset > 0 => table_tokens(line, &parts[offset]),
                _ => line_tokens(line),
            };
        }
    }
    spans
}

/// A line of a table: the names of its rows and columns are the texts they
/// are looked up by, and its cells and units are calculations.
fn table_tokens(line: &str, parts: &[(Part, std::ops::Range<usize>)]) -> Vec<TokenSpan> {
    let utf16 = |byte: usize| line[..byte].encode_utf16().count();
    let whole = |at: &std::ops::Range<usize>, class| TokenSpan {
        offset: utf16(at.start),
        length: line[at.clone()].encode_utf16().count(),
        class,
    };
    let mut spans = Vec::new();
    for (part, at) in parts {
        match part {
            Part::Mark => spans.push(whole(at, TokenClass::Operator)),
            Part::Name => spans.push(whole(at, TokenClass::Str)),
            Part::Code => spans.extend(line_tokens(&line[at.clone()]).into_iter().map(|span| TokenSpan {
                offset: utf16(at.start) + span.offset,
                ..span
            })),
            Part::Comment => {}
        }
    }
    spans
}

fn line_tokens(line: &str) -> Vec<TokenSpan> {
    use crate::lexer::{lex, Tok};
    let utf16 = |byte: usize| line[..byte].encode_utf16().count();

    // Where the defined name sits, so its Word tokens — possibly several,
    // names may contain spaces — read as the definition.
    let definition: Option<(usize, usize)> = parse_line(line).iter().find_map(|s| match &s.stmt {
        Stmt::Define { name, .. } | Stmt::SumDefine { name } => {
            line.find(name.as_str()).map(|at| (at, at + name.len()))
        }
        _ => None,
    });

    let toks = lex(line);
    // A call's name may span several words — `trap impedance(offset)` —
    // and the whole name is the function, not just the word touching the
    // parenthesis. Mark every Word in a run whose next token opens one.
    let mut calls = vec![false; toks.len()];
    let mut at = 0;
    while at < toks.len() {
        if matches!(toks[at].tok, Tok::Word(_)) {
            let run = at;
            while at < toks.len() && matches!(toks[at].tok, Tok::Word(_)) {
                at += 1;
            }
            if matches!(toks.get(at).map(|next| &next.tok), Some(Tok::LParen)) {
                calls[run..at].fill(true);
            }
        } else {
            at += 1;
        }
    }

    let mut spans = Vec::new();
    for (index, token) in toks.iter().enumerate() {
        let class = match &token.tok {
            Tok::Eof => break,
            // Not colours: the query is styled by its own report, and
            // invalid input is the error's to underline.
            Tok::HashQuestion | Tok::Invalid(_) => continue,
            Tok::Num(..) => TokenClass::Number,
            Tok::Str(_) => TokenClass::Str,
            Tok::Directive(_) => TokenClass::Directive,
            Tok::Word(word) => {
                if definition.is_some_and(|(from, to)| token.start >= from && token.end <= to) {
                    TokenClass::Definition
                } else if crate::parser::is_keyword(word) {
                    TokenClass::Keyword
                } else if calls[index] {
                    TokenClass::Function
                } else {
                    TokenClass::Name
                }
            }
            _ => TokenClass::Operator,
        };
        spans.push(TokenSpan {
            offset: utf16(token.start),
            length: line[token.start..token.end].encode_utf16().count(),
            class,
        });
        // The `=>` is the last thing coloured; the answer follows it.
        if token.tok == Tok::Arrow {
            break;
        }
    }
    spans
}

/// One completion candidate: a name in scope, with its current value if the
/// document gives it one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Completion {
    pub name: String,
    /// The name's value as of `line`, rendered as an answer would be; empty
    /// for prelude names and names that do not evaluate.
    pub value: String,
    pub from_document: bool,
}

/// Names usable at `line` that match `prefix`: the document's own
/// definitions first, in definition order, then prelude names
/// alphabetically — every one carrying its current value.
///
/// A name matches if it — or any word of it, names may contain spaces —
/// starts with the prefix, case-insensitively. An empty prefix matches all.
///
/// Values come from one evaluation: the document up to `line` with a probe
/// `=>` appended per *matching* name — matching, so the per-keystroke cost
/// scales with the menu, not the prelude — and each answer is exactly what
/// the editor would print for that name at that point. A name that merely
/// echoes itself, as a base unit like `gallon` does, keeps an empty value:
/// "gallon   gallon" is noise.
pub fn completions(source: &str, line: usize, prefix: &str) -> Vec<Completion> {
    let upto = source
        .lines()
        .take(line)
        .collect::<Vec<_>>()
        .join("\n");

    let mut names: Vec<String> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    // A table says how long it is: a whole one is no value for a menu.
    let mut tables: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    for block in split_blocks(&upto) {
        if block.kind != BlockKind::Code {
            continue;
        }
        for statement in read(&block).1 {
            if let Stmt::Define { name, .. } | Stmt::SumDefine { name } = &statement.stmt {
                tables.remove(name);
                if let Stmt::Define { body, .. } = &statement.stmt {
                    if let Some(rows) = crate::table::row_count(body) {
                        tables.insert(name.clone(), crate::table::summary(rows));
                    }
                }
                if seen.insert(name.clone()) {
                    names.push(name.clone());
                }
            }
        }
    }
    let doc_matches: Vec<String> = names
        .iter()
        .filter(|name| completion_match(name, prefix))
        .cloned()
        .collect();

    let env = Env::with_prelude();
    let mut prelude_matches: Vec<String> = env
        .prelude_names()
        .filter(|name| !seen.contains(*name) && completion_match(name, prefix))
        .cloned()
        .collect();
    prelude_matches.sort();

    let base = upto.lines().count();
    let mut probed = upto;
    for name in &doc_matches {
        probed.push_str("\n    ");
        if !tables.contains_key(name) {
            probed.push_str(name);
            probed.push_str(" =>");
        }
    }
    let document = evaluate(&probed);

    let mut out: Vec<Completion> = doc_matches
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let value = document
                .answers
                .iter()
                .find(|a| a.line == base + i && !a.is_error)
                .map(|a| a.text.clone())
                .filter(|value| value != name)
                .or_else(|| tables.get(name).cloned())
                .unwrap_or_default();
            Completion {
                name: name.clone(),
                value,
                from_document: true,
            }
        })
        .collect();

    // A prelude name cannot be probed — prelude definitions are opaque
    // until conversion, so `pi =>` answers `pi` — but its definition body
    // *is* its value: `pi` beside 3.1416, `gauss` beside T/10000. Functions
    // and self-referential base units show nothing.
    out.extend(prelude_matches.into_iter().map(|name| {
        let value = env
            .prelude_def(&name)
            .filter(|def| def.params.is_none())
            .map(|def| crate::format::render(&def.body))
            .filter(|body| body != &name && body.len() <= 40)
            .unwrap_or_default();
        Completion {
            name,
            value,
            from_document: false,
        }
    }));
    out
}

pub(crate) fn completion_match(name: &str, prefix: &str) -> bool {
    if prefix.is_empty() {
        return true;
    }
    let matches = |word: &str| {
        word.len() >= prefix.len()
            && word
                .chars()
                .zip(prefix.chars())
                .all(|(a, b)| a.eq_ignore_ascii_case(&b))
    };
    matches(name) || name.split_whitespace().any(matches)
}

/// Evaluates a definition body eagerly, used by tests and tooling.
pub fn define_and_eval(env: &mut Env, name: &str, body: Expr) -> Expr {
    env.insert(
        name.to_string(),
        Def {
            params: None,
            body,
            is_unit: false,
            from_prelude: false,
        },
    );
    let mut ctx = Ctx::default();
    env.eval_in(&Expr::var(name), &mut ctx)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_classify_a_definition_line() {
        let spans = &tokens("    fuel price = 3.45 $/gallon # per AAA")[0];
        let classes: Vec<TokenClass> = spans.iter().map(|s| s.class).collect();
        assert_eq!(
            classes,
            vec![
                TokenClass::Definition, // fuel
                TokenClass::Definition, // price
                TokenClass::Operator,   // =
                TokenClass::Number,     // 3.45
                TokenClass::Name,       // $
                TokenClass::Operator,   // /
                TokenClass::Name,       // gallon
            ],
            "got {spans:?}"
        );
    }

    #[test]
    fn every_word_of_a_multi_word_call_is_a_function() {
        let spans = &tokens("    plot(trap impedance(offset), 0..1)")[0];
        let classes: Vec<TokenClass> = spans.iter().map(|s| s.class).collect();
        assert_eq!(
            classes,
            vec![
                TokenClass::Function, // plot
                TokenClass::Operator, // (
                TokenClass::Function, // trap
                TokenClass::Function, // impedance
                TokenClass::Operator, // (
                TokenClass::Name,     // offset
                TokenClass::Operator, // )
                TokenClass::Operator, // ,
                TokenClass::Number,   // 0
                TokenClass::Operator, // ..
                TokenClass::Number,   // 1
                TokenClass::Operator, // )
            ],
            "got {spans:?}"
        );
    }

    #[test]
    fn tokens_stop_at_the_arrow_and_skip_prose() {
        let spans = tokens("A sentence.\n    sqrt(9) in cm => 3 cm");
        assert!(spans[0].is_empty(), "prose takes no code colours");
        let classes: Vec<TokenClass> = spans[1].iter().map(|s| s.class).collect();
        assert_eq!(
            classes,
            vec![
                TokenClass::Function, // sqrt
                TokenClass::Operator, // (
                TokenClass::Number,   // 9
                TokenClass::Operator, // )
                TokenClass::Keyword,  // in
                TokenClass::Name,     // cm
                TokenClass::Operator, // =>
            ],
            "got {:?}",
            spans[1]
        );
    }

    #[test]
    fn completions_carry_current_values() {
        let source = "    speed = 30 mph\n    distance = 60 miles\n";
        let all = completions(source, 2, "");
        let speed = all.iter().find(|c| c.name == "speed").expect("speed");
        assert!(speed.from_document);
        assert_eq!(speed.value, "30 mph");
        // Document names come before any prelude name.
        assert!(all[0].from_document && all[1].from_document);
        // Prelude names are offered too.
        assert!(all.iter().any(|c| c.name == "gallon" && !c.from_document));
    }

    #[test]
    fn prelude_completions_carry_their_definitions_as_values() {
        let pi = completions("", 0, "pi");
        let pi = pi.iter().find(|c| c.name == "pi").expect("pi");
        assert!(!pi.value.is_empty(), "pi should show its value");
        let gallon = completions("", 0, "gallon");
        let gallon = gallon.iter().find(|c| c.name == "gallon").expect("gallon");
        assert!(!gallon.value.is_empty(), "gallon should show its meaning");
    }

    #[test]
    fn completions_match_inner_words_and_respect_position() {
        let source = "    fuel price = 3.45\n\n    x = 1\n";
        // `pr` matches the second word of `fuel price`.
        let hits = completions(source, 3, "pr");
        assert!(hits.iter().any(|c| c.name == "fuel price"));
        // At line 0 nothing from the document is defined yet.
        assert!(completions(source, 0, "fu").iter().all(|c| !c.from_document));
    }

    #[test]
    fn classifies_prose_and_code() {
        assert_eq!(classify("Welcome to Calca - the text editor."), BlockKind::Prose);
        assert_eq!(classify("# Introduction"), BlockKind::Heading);
        assert_eq!(classify("    2 + 2           => 4"), BlockKind::Code);
        assert_eq!(classify("1 + 2 * 3   => 7"), BlockKind::Code);
        assert_eq!(classify("* [Finance][]"), BlockKind::Prose);
        assert_eq!(classify("[markdown]: http://example.com"), BlockKind::Prose);
    }

    #[test]
    fn an_indented_hash_line_is_a_comment_not_a_heading() {
        // What Toggle Comment produces for a whole statement: code, with the
        // comment starting at the `#`, and no heading anywhere in sight.
        assert_eq!(classify("    # fuel price = 3.45"), BlockKind::Code);
        let info = line_info("    # fuel price = 3.45");
        assert_eq!(info[0].kind, BlockKind::Code);
        assert_eq!(info[0].comment, Some(4));
        assert_eq!(info[0].heading_level, None);
    }

    #[test]
    fn a_unit_quantity_of_one_keeps_its_digit() {
        let document = evaluate("    x = 1 kHz\n    x =>\n    y = 2 kHz\n    y =>\n");
        assert_eq!(document.answers[0].text, "1 kHz");
        assert_eq!(document.answers[1].text, "2 kHz");
        // Mixed exponents too: the 1 sits against the numerator.
        let document = evaluate("    n = 1 nA/sqrt(Hz)\n    n =>\n");
        assert_eq!(document.answers[0].text, "1 nA/sqrt(Hz)");
    }

    #[test]
    fn conversions_do_not_double_their_one() {
        let document = evaluate("    1 J in N*m =>\n    1 N in kg*m/s^2 =>\n");
        assert_eq!(document.answers[0].text, "1 N*m");
        assert_eq!(document.answers[1].text, "1 kg*m/s^2");
    }

    #[test]
    fn fences_read_raw_and_span_blank_lines() {
        let source = "```typst\n#import \"@preview/zap:0.6.0\"\n\nx = 1\n```\nAfter.\n";
        let blocks = split_blocks(source);
        assert_eq!(blocks[0].kind, BlockKind::Raw);
        assert_eq!(blocks[0].lines.len(), 5);
        assert_eq!(blocks[1].kind, BlockKind::Prose);
        assert_eq!(line_kinds(source)[..5], [BlockKind::Raw; 5]);
        // Nothing in a fence evaluates: no answers, no definitions.
        assert!(evaluate(source).answers.is_empty());
    }

    #[test]
    fn an_unclosed_fence_runs_to_the_end_of_the_document() {
        let blocks = split_blocks("```typst\nx = 1 => 1\n");
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].kind, BlockKind::Raw);
        assert!(evaluate("```typst\nx = 1 => 1\n").answers.is_empty());
    }

    #[test]
    fn a_longer_fence_holds_until_its_own_length_closes_it() {
        let blocks = split_blocks("````typst\n```\nstill inside\n````\nOut.\n");
        assert_eq!(blocks[0].kind, BlockKind::Raw);
        assert_eq!(blocks[0].lines.len(), 4);
        assert_eq!(blocks[1].kind, BlockKind::Prose);
    }

    #[test]
    fn strip_answers_leaves_fence_arrows_alone() {
        // Typst writes lambdas with `=>`; stripping one would eat its body.
        let source = "```typst\n#let f = (x) => x + 1\n```\n    2 + 2 => 4\n";
        let stripped = strip_answers(source);
        assert!(stripped.contains("(x) => x + 1"), "got:\n{stripped}");
        assert!(stripped.contains("2 + 2 =>\n"), "got:\n{stripped}");
    }

    #[test]
    fn joins_indented_continuations_into_one_block() {
        let source = "    job total = callout +\n      (parts + labour) * hours\n\n    hours = 6";
        let blocks = split_blocks(source);
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0].lines.len(), 2);
        assert_eq!(blocks[1].lines.len(), 1);
    }

    #[test]
    fn evaluates_a_document_and_writes_answers_back() {
        let source = "    x = 2\n    x + 3 => stale";
        let output = rewrite(source);
        assert!(output.ends_with("=> 5"), "got {output:?}");
    }

    #[test]
    fn summing_definitions_accumulate_the_block_below() {
        let source = "\
    expenses +=

      rent  = 750
      utils = 200

    expenses => 0";
        let document = evaluate(source);
        assert_eq!(document.answers.last().unwrap().text, "950");
    }

    #[test]
    fn strips_and_restores_answers() {
        let source = "    x = 2\n    x + 3 => 5\nProse mentioning `=>` stays put.";
        let stripped = strip_answers(source);
        assert_eq!(
            stripped,
            "    x = 2\n    x + 3 =>\nProse mentioning `=>` stays put."
        );
        // Round trip: stripping then rewriting reproduces the answers.
        assert_eq!(rewrite(&stripped), source);
    }

    #[test]
    fn stripping_is_idempotent_and_keeps_trailing_newline() {
        let source = "    1 + 1 => 2\n";
        let once = strip_answers(source);
        assert_eq!(once, "    1 + 1 =>\n");
        assert_eq!(strip_answers(&once), once);
    }

    #[test]
    fn an_autocomplete_request_is_code_despite_its_question_mark() {
        let info = line_info("speed of light = #?");
        assert_eq!(info[0].kind, BlockKind::Code);
        assert_eq!(info[0].query, Some(17));
    }

    #[test]
    fn redefinitions_are_marked_where_they_happen() {
        let source = [
            "    price = 3",     // fresh: unmarked
            "    price = 4",     // redefines the document's own name
            "    T = 125 degC",  // shadows the tesla
            "    fresh = T",     // uses, does not define: unmarked
        ]
        .join("\n");
        let info = line_info(&source);
        assert_eq!(info[0].redefines, None);
        assert_eq!(info[1].redefines, Some((4, 5)));
        assert_eq!(info[2].redefines, Some((4, 1)));
        assert_eq!(info[3].redefines, None);
    }

    #[test]
    fn comments_are_found_on_calculations_only() {
        let source = ["    I = 3/2 # nuclear spin", "# A heading", "Prose with # in it."]
            .join("\n");
        let info = line_info(&source);
        assert_eq!(info[0].comment, Some(12));
        assert_eq!(info[1].kind, BlockKind::Heading);
        assert_eq!(info[1].comment, None);
        assert_eq!(info[2].kind, BlockKind::Prose);
        assert_eq!(info[2].comment, None);
    }

    #[test]
    fn line_kinds_agree_with_how_lines_are_evaluated() {
        let source = [
            "# A heading",              // heading
            "",                         // blank
            "T = 125 degC",             // code: unindented, but assigns
            "ye = 2*pi*2.8024 MHz/gauss", // code
            "This is a sentence.",      // prose: ends with a full stop
            "    indented = 1",         // code by indentation
            "* a list item",            // prose
        ]
        .join("\n");
        assert_eq!(
            line_kinds(&source),
            vec![
                BlockKind::Heading,
                BlockKind::Prose,
                BlockKind::Code,
                BlockKind::Code,
                BlockKind::Prose,
                BlockKind::Code,
                BlockKind::Prose,
            ]
        );
    }

    #[test]
    fn continuation_lines_name_their_block_start() {
        let source = [
            "    monthly payment",                    // block start
            "      = rate/(1 - (1 + rate)^(-n)) * f", // continuation
            "      => 1",                             // continuation
            "    x = 2",                              // its own block
        ]
        .join("\n");
        let starts: Vec<_> = line_info(&source).iter().map(|l| l.block_start).collect();
        assert_eq!(starts, vec![None, Some(0), Some(0), None]);
    }

    #[test]
    fn a_stale_answer_cannot_break_its_own_line() {
        // Whatever is sitting after the `=>` is the previous answer, possibly
        // mid-edit. It must never be reported as the calculation's error.
        for source in ["    1+2=> 3'", "    1+2=> 3`x", "    1+2=> \"oops"] {
            let answers = evaluate(source).answers;
            assert_eq!(answers.len(), 1, "no answer for {source:?}");
            assert_eq!(answers[0].text, "3", "wrong answer for {source:?}");
            assert!(!answers[0].is_error, "flagged an error for {source:?}");
        }
    }

    #[test]
    fn a_broken_line_still_answers_when_an_arrow_was_asked_for() {
        // Neither of these can be computed — one fails to tokenize, the other
        // to parse — but both asked for an answer, and silence would leave the
        // author with no idea why nothing happened.
        for source in ["    3 + . =>", "    1 + 2 * =>", "    5 m in kg =>"] {
            let answers = evaluate(source).answers;
            assert_eq!(answers.len(), 1, "no answer for {source:?}");
            assert!(answers[0].is_error, "not flagged as an error: {source:?}");
            assert!(!answers[0].text.is_empty(), "empty message for {source:?}");
        }
    }

    #[test]
    fn sigfigs_directive_reads_decimal_points_as_precision() {
        let source = "    @sigfigs\n    2.0 * 3.11 => 0\n    2. * 3.11 => 0\n    1.5 + 2.50 => 0\n    2 * 3.11 => 0";
        let texts: Vec<String> = evaluate(source).answers.iter().map(|a| a.text.clone()).collect();
        // Two sig figs, one, tenths from the coarser addend — and an exact
        // integer imposes no limit at all.
        assert_eq!(texts, vec!["6.2", "6", "4.0", "6.22"]);
    }

    #[test]
    fn sigfigs_defaults_off_and_the_directive_can_revoke_it() {
        let plain = evaluate("    2.0 * 3.11 => 0");
        assert_eq!(plain.answers[0].text, "6.22");
        let revoked = evaluate("    @sigfigs\n    @sigfigs = off\n    2.0 * 3.11 => 0");
        assert_eq!(revoked.answers[0].text, "6.22");
    }

    #[test]
    fn explicit_uncertainty_survives_sigfigs_mode() {
        let document = evaluate("    @sigfigs\n    (2 ± 0.5) * 3.11 => 0");
        assert_eq!(document.answers[0].text, "6.2 ± 1.6");
    }

    #[test]
    fn precision_directive_changes_output() {
        let source = "    @precision = 8\n    pi => 0";
        let document = evaluate(source);
        assert_eq!(document.answers[0].text, "3.14159265");
    }

    #[test]
    fn grouping_directive_changes_output() {
        let source = "    @group = false\n    1234567890 => 0";
        let document = evaluate(source);
        assert_eq!(document.answers[0].text, "1234567890");
    }

    #[test]
    fn unit_directive_declares_a_base_unit() {
        // A declared unit renders like a prelude one: a bare answer keeps
        // its coefficient of one instead of looking like a stray symbol.
        let document = evaluate("    @unit = burrito\n    burrito => 0");
        assert_eq!(document.answers[0].text, "1 burrito");
    }

    #[test]
    fn a_declared_unit_with_a_body_converts_but_stays_symbolic() {
        // `firkin` is deliberately a prelude name (9 imperial gallons):
        // declaring it reclaims the name, so the redefinition stays a unit
        // instead of shadowing as a plain variable.
        let source = "    @unit = firkin\n    firkin = 90 lb\n    2 firkin => 0\n    2 firkin in kg => 0";
        let texts: Vec<String> = evaluate(source).answers.iter().map(|a| a.text.clone()).collect();
        assert_eq!(texts, vec!["2 firkin", "81.6466 kg"]);
    }

    #[test]
    fn declaring_after_defining_upgrades_the_definition() {
        let source = "    firkin = 90 lb\n    @unit = firkin\n    2 firkin => 0\n    2 firkin in kg => 0";
        let texts: Vec<String> = evaluate(source).answers.iter().map(|a| a.text.clone()).collect();
        assert_eq!(texts, vec!["2 firkin", "81.6466 kg"]);
    }

    #[test]
    fn one_unit_directive_declares_a_product_of_names() {
        let document = evaluate("    @unit = burrito * taco\n    taco => 0");
        assert_eq!(document.answers[0].text, "1 taco");
    }
    #[test]
    fn an_arrow_inside_a_string_is_not_the_arrow() {
        let once = rewrite("    s = \"a => b\" =>");
        assert_eq!(once, "    s = \"a => b\" => \"a => b\"");
        assert_eq!(rewrite(&once), once);
        assert_eq!(strip_answers(&once), "    s = \"a => b\" =>");
    }

    #[test]
    fn each_statement_on_a_line_keeps_its_own_answer() {
        let once = rewrite("    1+1 => ; 2+2 =>");
        assert_eq!(once, "    1+1 => 2; 2+2 => 4");
        assert_eq!(rewrite(&once), once);
        assert_eq!(
            rewrite("    a = 3; b = a*2 => 7; c = b + 1 =>"),
            "    a = 3; b = a*2 => 6; c = b + 1 => 7"
        );
        assert_eq!(strip_answers(&once), "    1+1 =>; 2+2 =>");
    }

    #[test]
    fn a_comment_after_an_answer_survives() {
        assert_eq!(rewrite("    2+2 => 5 # note"), "    2+2 => 4 # note");
        assert_eq!(rewrite("    2+2 => # note"), "    2+2 => 4 # note");
        assert_eq!(strip_answers("    2+2 => 4 # note"), "    2+2 => # note");
    }

    #[test]
    fn the_unicode_arrow_is_answered_too() {
        assert_eq!(rewrite("    3+3 ⇒ 7"), "    3+3 ⇒ 6");
        assert_eq!(rewrite("3+3 ⇒"), "3+3 ⇒ 6");
    }

    #[test]
    fn answer_spans_count_utf16_and_follow_continuation_lines() {
        let answers = evaluate("    \"🚀\" => old\n    x = 1\n      + 2 =>   \n").answers;
        // `    "🚀" =>` is 4 + 1 + 2 + 1 + 1 + 2 = 11 UTF-16 units.
        assert_eq!((answers[0].line, answers[0].span_utf16), (0, (11, 15)));
        // The arrow is on the continuation line; trailing blanks belong to
        // the answer.
        assert_eq!((answers[1].line, answers[1].span), (2, (12, 15)));
    }

    /// The answer text of a one-line document.
    fn answer(line: &str) -> String {
        evaluate(&format!("    {line} =>")).answers[0].text.clone()
    }

    /// Runs on a main-thread-sized stack. Evaluation recurses to its depth
    /// cap by design, and unoptimised frames at that depth outgrow the
    /// 2 MiB a test thread gets; optimised, as the apps build the engine,
    /// the same documents fit a 512 KiB thread.
    fn on_a_full_stack<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
        std::thread::Builder::new()
            .stack_size(16 << 20)
            .spawn(work)
            .unwrap()
            .join()
            .unwrap()
    }

    #[test]
    fn min_is_the_minute_and_still_the_function() {
        assert_eq!(answer("90 km / (45 min) in km/hr"), "120 km/hr");
        assert_eq!(answer("2 hr in min"), "120 min");
        assert_eq!(answer("min(3, 4)"), "3");
        assert_eq!(answer("min([5, 2, 9])"), "2");
    }

    #[test]
    fn min_and_max_compare_quantities_across_units() {
        assert_eq!(answer("min(2 min, 90 s)"), "90 s");
        assert_eq!(answer("max(2 min, 90 s)"), "2 min");
        assert_eq!(answer("max(1 km, 500 m, 2 mi)"), "2 mi");
        assert_eq!(answer("min([3 ft, 1 m, 30 in])"), "30 in");
        assert_eq!(answer("max(-2 kg, -3 kg)"), "-2 kg");
        assert_eq!(answer("max(60 mph, 100 km/hr)"), "100 km/hr");
        // Nothing to compare: different dimensions, or an unknown.
        assert_eq!(answer("min(2 m, 3 s)"), "min(2 m, 3 s)");
        assert_eq!(answer("min(2 x, 3 x)"), "min(2 x, 3 x)");
        // And an uncomparable call is left standing even where the
        // document gives the solver something to say about `min`.
        let answers = evaluate("    t = 5 min\n    min(t, 200 s) =>\n    min(3, 2 m) =>").answers;
        assert_eq!(answers[0].text, "200 s");
        assert_eq!(answers[1].text, "min(3, 2 m)");
    }

    #[test]
    fn unbounded_numeric_work_is_refused_not_attempted() {
        assert!(answer("choose(10^9, 5*10^8)").contains("too large"));
        assert_eq!(answer("choose(52, 5)"), "2,598,960");
        assert_eq!(answer("(9^4096)^4096"), "Infinity");
        assert_eq!(answer("sum(x, x = 1..10^10)"), "sum(x, x = 1..10^10)");
        assert_eq!(answer("sum(x, x = 1..1000)"), "500,500");
        assert!(answer("der(x^2, x, 10^10)").contains("order above"));
        assert!(answer("taylor(sin(x), x=0, 10^8)").contains("order above"));
    }

    #[test]
    fn a_runaway_plot_stops_after_a_few_dry_samples() {
        let started = std::time::Instant::now();
        on_a_full_stack(|| {
            evaluate("    fib(n) = if nn < 2 then n else fib(n - 1) + fib(n - 2)\n    plot(fib(x), x = 0..30)\n")
        });
        // 256 full tanks took minutes; a handful takes well under this
        // even unoptimised.
        assert!(started.elapsed() < std::time::Duration::from_secs(60));
    }

    #[test]
    fn long_chains_are_an_error_not_a_stack_overflow() {
        for op in [" mod 5", " | 1", " & 1", " || a", " && a", " in m", "[0]"] {
            let text = answer(&format!("1{}", op.repeat(20_000)));
            assert_eq!(text, "nested too deeply", "{op}");
        }
        assert!(answer("reduce(g, 1..20000)").contains("too many items"));
        assert_eq!(answer("reduce(g, [1, 2, 3])"), "g(g(1, 2), 3)");
        assert_eq!(answer("7 mod 5 mod 3"), "2");
    }

    #[test]
    fn a_definition_chain_past_the_depth_cap_is_an_error() {
        let mut source = String::from("    b0 = 100\n");
        for i in 1..=300 {
            source.push_str(&format!("    b{i} = b{} + {i}\n", i - 1));
        }
        source.push_str("    b300 =>\n    b100 =>\n");
        let answers = on_a_full_stack(move || evaluate(&source).answers);
        assert!(answers[0].is_error, "{}", answers[0].text);
        assert_eq!(answers[1].text, "5,150");
    }

    #[test]
    fn large_numeric_determinants_are_exact() {
        // Independently, by exact Fraction elimination in Python.
        let m = "[7, -3, 2, 0, 1, 4, -2, 5; 1, 6, -4, 3, 0, 2, 8, -1; -5, 2, 9, 1, 3, -6, 0, 4; \
                 2, 0, 1, -8, 5, 3, 7, -2; 4, -1, 0, 6, -9, 1, 2, 3; 0, 5, -7, 2, 4, 8, -3, 1; \
                 3, 8, 6, -4, 2, 0, 5, -7; -2, 4, 3, 5, -1, 7, 1, 6]";
        assert_eq!(answer(&format!("|{m}|")), "14,504,256");
        assert_eq!(answer("|[a, b; c, d]|"), "a*d - b*c");
        assert_eq!(answer("|[1 m, 2 m; 3 m, 4 m]|"), "-2 m^2");
    }

    #[test]
    fn exact_numbers_beyond_f64_still_print() {
        assert_eq!(answer("10^400"), "1e400");
        assert_eq!(answer("1/10^400"), "1e-400");
        assert_eq!(answer("-10^400 / 3"), "-3.3333e399");
        assert_eq!(answer("1e99999999999999999999"), "Infinity");
        assert_eq!(answer("1.5e-9223372036854775807"), "0");
    }

    #[test]
    fn a_comment_ends_at_its_own_line_of_a_continued_statement() {
        assert_eq!(rewrite("    y = 1 # one\n      + 2\n    y =>"), "    y = 1 # one\n      + 2\n    y => 3");
        assert_eq!(rewrite("    w = 4 # c\n      * 2 => 1 # d"), "    w = 4 # c\n      * 2 => 8 # d");
    }

    #[test]
    fn stripping_sees_through_whatever_answers_are_written() {
        // What an editor's "unsaved changes" test rests on: the stripped
        // text is the same before and after answers are spliced in.
        let source = "# Title\n\nSome prose about `=>` here.\n\n    a = 3; b = a*2 => ; c = b + 1 =>\n    s = \"x => y\" => stale # note\n    m = [1, 2; 3, 4] =>   \n    |m| ⇒\n    total = a\n      + b => 0\n";
        // `rewrite` stands in for the splice; it alone drops the final
        // newline, which is put back for the comparison.
        let spliced = |text: &str| rewrite(text) + "\n";
        let bare = strip_answers(source);
        assert_eq!(strip_answers(&spliced(source)), bare);
        assert_eq!(strip_answers(&spliced(&bare)), bare);
        assert_eq!(strip_answers(&bare), bare);
    }

}
