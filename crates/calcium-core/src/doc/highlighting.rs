use super::*;

/// How a source line reads, and where its comment starts if it has one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineInfo {
    pub kind: BlockKind,
    /// UTF-16 offset of a trailing `#` comment within the line.
    pub comment: Option<usize>,
    /// UTF-16 offset of a `#?` autocomplete request.
    pub query: Option<usize>,
    /// UTF-16 offset and length of a name this line *re*defines — a unit or
    /// constant of Calcium's, or one that the document defined earlier.
    /// The tesla incident is why an editor wants to mark these.
    pub redefines: Option<(usize, usize)>,
    /// When that name was Calcium's own until this line, a sentence saying
    /// what the document can no longer write with it.
    pub overwrites: Option<String>,
    /// Heading depth, for headings: the number of leading `#`, capped at 6.
    pub heading_level: Option<u8>,
    /// For a continuation line, the line its block starts on. A block's lines
    /// are one statement; an editor inserting a whole line — a directive —
    /// must go above this line, not mid-block where it would splice in.
    pub block_start: Option<usize>,
}

/// How each source line reads, with its comment, one entry per line.
pub fn line_info(source: &str) -> Vec<LineInfo> {
    ParsedDocument::parse(source).line_info()
}

pub(super) fn describe_lines(parsed: &ParsedDocument<'_>) -> Vec<LineInfo> {
    let source = parsed.source;
    let kinds = block_kinds(source, &parsed.blocks);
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
                overwrites: None,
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
    // redefinition if it is Calcium's own, prefixed units such as `km`
    // included, or an earlier block defined it.
    let env = Env::with_prelude();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let lines: Vec<&str> = source.lines().collect();
    for (block, syntax) in parsed.blocks.iter().zip(&parsed.syntax) {
        for offset in 1..block.lines.len() {
            if let Some(slot) = infos.get_mut(block.line + offset) {
                slot.block_start = Some(block.line);
            }
        }
        if block.kind != BlockKind::Code {
            continue;
        }
        // In a table's line a `#` is a comment only after the last bar.
        for (offset, parts) in crate::table::parts(block)
            .unwrap_or_default()
            .iter()
            .enumerate()
            .skip(1)
        {
            if let Some(slot) = infos.get_mut(block.line + offset) {
                let line = &block.lines[offset];
                slot.comment = parts
                    .iter()
                    .find(|(part, _)| *part == Part::Comment)
                    .map(|(_, at)| line[..at.start].encode_utf16().count());
            }
        }
        for statement in &syntax.statements {
            let name = match &statement.stmt {
                Stmt::Define { name, .. } => name.clone(),
                Stmt::SumDefine { name } => name.clone(),
                _ => continue,
            };
            let builtin = !seen.contains(&name) && crate::host::is_builtin(&env, &name);
            if builtin || seen.contains(&name) {
                // The name sits on the block's first line, textually before
                // its `=`; the first occurrence is the definition site.
                if let Some(line) = lines.get(block.line) {
                    if let Some(byte) = line.find(name.as_str()) {
                        let offset = line[..byte].encode_utf16().count();
                        let length = name.encode_utf16().count();
                        if let Some(slot) = infos.get_mut(block.line) {
                            slot.redefines = Some((offset, length));
                            slot.overwrites = builtin.then(|| overwritten(&env, &name));
                        }
                    }
                }
            }
            seen.insert(name);
        }
    }
    infos
}

fn overwritten(env: &Env, name: &str) -> String {
    match env.spelled_out(name) {
        Some(word) => format!("“{name}” no longer means {word} below this line"),
        None if env.is_unit_name(name) => {
            format!("“{name}” is no longer the built-in unit below this line")
        }
        None => format!("“{name}” no longer has its built-in value below this line"),
    }
}

/// How each source line reads, one entry per line.
///
/// Exposed so an editor can colour prose differently from calculations without
/// inventing its own rule. The two must agree: a line the engine treats as a
/// calculation but the editor greys out as prose looks broken, and the
/// heuristic here is subtler than it first appears.
pub fn line_kinds(source: &str) -> Vec<BlockKind> {
    block_kinds(source, &split_blocks(source))
}

fn block_kinds(source: &str, blocks: &[Block]) -> Vec<BlockKind> {
    let mut kinds = vec![BlockKind::Prose; source.lines().count()];
    for block in blocks {
        for offset in 0..block.lines.len() {
            if let Some(slot) = kinds.get_mut(block.line + offset) {
                *slot = block.kind;
            }
        }
    }
    kinds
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
    ParsedDocument::parse(source).tokens()
}

pub(super) fn block_tokens(parsed: &ParsedDocument<'_>) -> Vec<Vec<TokenSpan>> {
    let source = parsed.source;
    let mut spans = vec![Vec::new(); source.lines().count()];
    for (block, syntax) in parsed.blocks.iter().zip(&parsed.syntax) {
        if block.kind != BlockKind::Code {
            continue;
        }
        let table = crate::table::parts(block);
        for (offset, line) in block.lines.iter().enumerate() {
            spans[block.line + offset] = match &table {
                Some(parts) if offset > 0 => table_tokens(line, &parts[offset]),
                _ => line_tokens(line, if offset == 0 { &syntax.statements } else { &[] }),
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
            Part::Code => {
                spans.extend(line_tokens(&line[at.clone()], &[]).into_iter().map(|span| {
                    TokenSpan {
                        offset: utf16(at.start) + span.offset,
                        ..span
                    }
                }))
            }
            Part::Comment => {}
        }
    }
    spans
}

fn line_tokens(line: &str, statements: &[Statement]) -> Vec<TokenSpan> {
    use crate::lexer::{Tok, lex};
    let utf16 = |byte: usize| line[..byte].encode_utf16().count();

    // Where the defined name sits, so its Word tokens — possibly several,
    // names may contain spaces — read as the definition.
    let definition: Option<(usize, usize)> = statements.iter().find_map(|s| match &s.stmt {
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
