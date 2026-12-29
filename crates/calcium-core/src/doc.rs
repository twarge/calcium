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

mod answers;
mod blocks;
mod completions;
mod directives;
mod highlighting;

use crate::ast::*;
pub(crate) use answers::answer_slots;
pub use answers::{Answer, AnswerSlot, rewrite, strip_answers};
use blocks::{contributions, indent_of};
pub(crate) use blocks::{fence_close, fence_open, read};
pub use blocks::{outside_code_spans, split_blocks};
pub(crate) use completions::completion_match;
pub use completions::{Completion, completions};
use directives::apply_directive;
pub(crate) use directives::unit_names;
pub use highlighting::{LineInfo, TokenClass, TokenSpan, line_info, line_kinds, tokens};
use highlighting::{block_tokens, describe_lines};

use crate::eval::{Ctx, Def, Env};
use crate::format::render_with;
use crate::num::NumFormat;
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

/// A snapshot of the source and the syntax shared by evaluation, export and
/// editor queries. Block syntax is indexed in the same order as blocks.
pub struct ParsedDocument<'a> {
    source: &'a str,
    blocks: Vec<Block>,
    syntax: Vec<BlockSyntax>,
}

#[derive(Default)]
pub(crate) struct BlockSyntax {
    pub statements: Vec<Statement>,
    pub slots: Vec<Option<AnswerSlot>>,
}

impl<'a> ParsedDocument<'a> {
    pub fn parse(source: &'a str) -> Self {
        let blocks = split_blocks(source);
        let syntax = blocks
            .iter()
            .map(|block| {
                if block.kind != BlockKind::Code {
                    return BlockSyntax::default();
                }
                let (text, statements) = read(block);
                let slots = answer_slots(block, &text, &statements);
                BlockSyntax { statements, slots }
            })
            .collect();
        Self {
            source,
            blocks,
            syntax,
        }
    }

    pub fn slots(&self) -> impl Iterator<Item = AnswerSlot> + '_ {
        self.syntax
            .iter()
            .flat_map(|block| block.slots.iter().flatten().copied())
    }

    pub fn line_info(&self) -> Vec<LineInfo> {
        describe_lines(self)
    }
    pub fn tokens(&self) -> Vec<Vec<TokenSpan>> {
        block_tokens(self)
    }

    pub fn evaluate_in(self, env: &mut Env) -> Document {
        self.evaluate_with_syntax(env).0
    }

    pub(crate) fn evaluate_with_syntax(self, env: &mut Env) -> (Document, Vec<BlockSyntax>) {
        let document = evaluate_blocks(self.blocks, &self.syntax, env);
        (document, self.syntax)
    }
}

/// Every answer slot in a document, in source order, without evaluating.
pub fn answer_slot_list(source: &str) -> Vec<AnswerSlot> {
    ParsedDocument::parse(source).slots().collect()
}

#[derive(Clone, Debug, Default)]
pub struct Document {
    pub blocks: Vec<Block>,
    pub answers: Vec<Answer>,
    /// Every `plot(...)` in the document, sampled with the environment as
    /// it stood at that line.
    pub plots: Vec<crate::plot::Plot>,
}

/// Evaluates a whole document, producing an answer for every `=>`.
pub fn evaluate(source: &str) -> Document {
    let mut env = Env::with_prelude();
    evaluate_in(source, &mut env)
}

pub fn evaluate_in(source: &str, env: &mut Env) -> Document {
    ParsedDocument::parse(source).evaluate_in(env)
}

fn evaluate_blocks(blocks: Vec<Block>, syntax: &[BlockSyntax], env: &mut Env) -> Document {
    // A fresh document should not inherit taint residue from the last one.
    crate::eval::reset_taints();
    let mut answers = Vec::new();
    let mut plots = Vec::new();

    // `name +=` sums the definitions that follow it, until something that is
    // not an indented definition comes along.
    let mut pending_sum: Option<PendingSum> = None;

    for (block, parsed) in blocks.iter().zip(syntax) {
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

        for (statement, slot) in parsed.statements.iter().zip(parsed.slots.iter().copied()) {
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
                    AnswerSlot {
                        line: block.line + last,
                        arrow: len,
                        start: len,
                        end: len,
                    }
                });
                let source_line = &block.lines[slot.line - block.line];
                let utf16 = |byte: usize| source_line[..byte].encode_utf16().count();
                let value = result.unwrap_or_else(|| Expr::Error("no result".to_string()));
                // An error anywhere in the result makes the whole answer an
                // error, and the message alone is far more use than the
                // half-built expression it was found in.
                let error = value.first_error();
                let text = match error {
                    Some(message) => message.to_owned(),
                    None => render_answer(&value, env),
                };
                answers.push(Answer {
                    line: slot.line,
                    span: (slot.start, slot.end),
                    span_utf16: (utf16(slot.start), utf16(slot.end)),
                    text,
                    is_error: error.is_some(),
                });
            }
        }
    }

    if let Some(sum) = pending_sum.take() {
        sum.close(env);
    }

    Document {
        blocks,
        answers,
        plots,
    }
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
    if env.is_pure_units(value)
        && has_positive_unit(value)
        && !rendered.starts_with(|c: char| c.is_ascii_digit())
    {
        return format!("1 {rendered}");
    }
    rendered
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
mod tests;
