use super::*;

/// Whether a word is one the parser would join to a name beside it.
fn joins(tok: &Tok) -> bool {
    match tok {
        Tok::Word(word) => {
            !is_keyword(word)
                && word
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_alphabetic() || c == '_')
        }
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
    let at = tokens
        .iter()
        .position(|t| joins(&t.tok) && t.start <= byte && byte <= t.end)?;
    let mut first = at;
    while first > 0 && tokens[first].space_before && joins(&tokens[first - 1].tok) {
        first -= 1;
    }
    let mut last = at;
    while last + 1 < tokens.len() && tokens[last + 1].space_before && joins(&tokens[last + 1].tok) {
        last += 1;
    }
    if tokens
        .get(last + 1)
        .is_some_and(|next| next.tok == Tok::LParen)
    {
        return None;
    }
    let words: Vec<&str> = tokens[first..=last]
        .iter()
        .map(|t| &line[t.start..t.end])
        .collect();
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
            && !tokens
                .get(at + from.len())
                .is_some_and(|next| next.space_before && joins(&next.tok));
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
    let read = |name: &String| {
        if name == from {
            to.to_string()
        } else {
            name.clone()
        }
    };
    let mut found = Vec::new();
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
        for statement in statements {
            let mut names = match &statement.stmt {
                Stmt::Define { name, body, .. } => {
                    let mut names = vec![format!("= {}", read(name))];
                    names.extend(body.free_vars().iter().map(read));
                    names
                }
                Stmt::SumDefine { name } => vec![format!("+= {}", read(name))],
                Stmt::Expr(expr) => expr.free_vars().iter().map(read).collect(),
                Stmt::Equation { lhs, rhs } => lhs
                    .free_vars()
                    .iter()
                    .chain(rhs.free_vars().iter())
                    .map(read)
                    .collect(),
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
pub fn rename(
    from: &str,
    to: &str,
    texts: &[String],
    expressions: &[String],
) -> Result<Renamed, String> {
    let prelude = Env::with_prelude();
    let to = to.split_whitespace().collect::<Vec<_>>().join(" ");
    let words: Vec<&str> = from.split_whitespace().collect();
    if words.is_empty() {
        return Err("There is no name to change.".into());
    }
    if !is_name(&to) {
        return Err(format!(
            "{} cannot be the name of a value.",
            if to.is_empty() { "Nothing" } else { &to }
        ));
    }
    if is_builtin(&prelude, &to) {
        return Err(format!("{to} is a unit or a constant of Calcium's."));
    }
    let apart =
        || format!("{from} could not be told from the names around it; change it in the text.");
    let mut renamed = Renamed {
        texts: Vec::new(),
        expressions: Vec::new(),
    };
    for text in texts {
        let mut lines: Vec<String> = text.split('\n').map(str::to_string).collect();
        for block in doc::split_blocks(text)
            .iter()
            .filter(|block| block.kind == BlockKind::Code)
        {
            let table = table::parts(block);
            for (offset, line) in lines[block.line..block.line + block.lines.len()]
                .iter_mut()
                .enumerate()
            {
                match &table {
                    // The names of rows and columns are texts, and stay.
                    Some(parts) if offset > 0 => {
                        for (_, at) in parts[offset]
                            .iter()
                            .rev()
                            .filter(|(part, _)| *part == Part::Code)
                        {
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
            let mut names: Vec<String> = expr
                .free_vars()
                .into_iter()
                .map(|name| if name == from { to.clone() } else { name })
                .collect();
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
    if text == "-0" || text.is_empty() {
        "0".into()
    } else {
        text.to_string()
    }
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
    let source = lines
        .get(line)
        .cloned()
        .ok_or("The value's line is not in the text.")?;
    let tokens = lex(&source);
    let end = tokens
        .iter()
        .position(|t| matches!(t.tok, Tok::Arrow | Tok::Eof | Tok::HashQuestion))
        .unwrap_or(tokens.len());
    let tokens = &tokens[..end];
    let equals = tokens
        .iter()
        .position(|t| t.tok == Tok::Eq)
        .ok_or("The line defines nothing.")?;
    let mut at = equals + 1;
    let start = tokens
        .get(at)
        .map(|t| t.start)
        .ok_or("The line defines nothing.")?;
    if tokens[at].tok == Tok::Minus {
        at += 1;
    }
    let number = tokens
        .get(at)
        .filter(|t| matches!(t.tok, Tok::Num(..)))
        .ok_or("The value is not a plain number.")?;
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
