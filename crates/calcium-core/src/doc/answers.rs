use super::*;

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
pub(crate) fn answer_slots(
    block: &Block,
    text: &str,
    statements: &[Statement],
) -> Vec<Option<AnswerSlot>> {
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
