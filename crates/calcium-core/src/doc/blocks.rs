use super::*;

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

pub(super) fn indent_of(line: &str) -> usize {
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
    !trimmed.is_empty() && trimmed.chars().all(|c| c == '`') && trimmed.chars().count() >= ticks
}

/// Decides whether a line is prose or a calculation.
pub(super) fn classify(line: &str) -> BlockKind {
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
    let outside = outside_code_spans(trimmed);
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
pub(super) fn contributions(block: &Block) -> Vec<(&str, bool)> {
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
        None => crate::parser::parse_statements(&text, indent_of(&block.lines[0]) > 0),
    };
    (text, statements)
}

/// Blanks out `` `inline code` `` spans.
pub fn outside_code_spans(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut inside = false;
    for ch in line.chars() {
        if ch == '`' {
            inside = !inside;
            out.push(' ');
        } else if inside {
            out.push(' ');
        } else {
            out.push(ch);
        }
    }
    out
}
