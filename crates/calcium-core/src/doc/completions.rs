use super::*;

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
    let upto = source.lines().take(line).collect::<Vec<_>>().join("\n");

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
