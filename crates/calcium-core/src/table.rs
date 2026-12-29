//! A Markdown table set in under the name it defines:
//!
//! ```text
//! sizes =
//!   | dash | inner (mm) | section (mm) |
//!   | ---- | ---------- | ------------ |
//!   | 010  | 6.07       | 1.78         |
//!   | 210  | 18.64      | 3.53         |
//! ```
//!
//! The first column names the rows, as text, so `010` keeps its zero. A unit
//! in brackets after a column's name is the unit of that column's bare
//! numbers. Any other cell is a calculation, read like the ones outside the
//! table; an empty one is not there.
//!
//! Underneath, a table is a dictionary of its rows, each a dictionary of its
//! cells: `sizes[210, "inner"]` looks a cell up and `sizes[210]` a whole row
//! (see `Env::eval_index`). Everything that reads a document line by line —
//! colors, comments, renaming — asks here which parts of a table's line are
//! calculations and which are names.

use std::ops::Range;

use crate::ast::*;
use crate::doc::Block;
use crate::eval::is_bare;
use crate::parser::{parse_expr, parse_line};

/// A cell of a column with a unit, until it is worked out: this function of
/// the cell and the unit. No document can call it: a name has no `in` in it.
pub(crate) const OF_UNIT: &str = "in unit";

pub(crate) struct Table<'a> {
    pub name: String,
    /// The headings as written, units included.
    pub headings: Vec<&'a str>,
    /// Each row's cells as written, the row's name first.
    pub rows: Vec<Vec<&'a str>>,
    /// How many columns the line of dashes has.
    dashes: usize,
}

/// What a part of a table's line is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Part {
    /// A `|`, or a cell of the line of dashes.
    Mark,
    /// The name of a column or a row.
    Name,
    /// A calculation: a cell, or a column's unit.
    Code,
    /// A `#` after the last bar, or on a line of its own.
    Comment,
}

/// The table a block is, if it is one: a name and its `=`, then lines set in
/// under it of which the first starts with a `|` and the second is the line
/// of dashes. Without the dashes it is a calculation: `|a - b|` may well be
/// written on a line of its own.
pub(crate) fn read(block: &Block) -> Option<Table<'_>> {
    let first = block.lines.first()?.trim();
    let first = crate::lexer::comment_byte(first).map_or(first, |at| first[..at].trim_end());
    if block.lines.len() < 3 || !first.ends_with('=') {
        return None;
    }
    let mut lines = block.lines[1..]
        .iter()
        .map(|line| line.as_str())
        .filter(|line| !is_comment(line));
    let headings = cells(lines.next()?)?;
    let dashes = cells(lines.next()?)?;
    if dashes.is_empty() || !dashes.iter().all(|cell| is_rule(cell)) {
        return None;
    }
    let name = match parse_line(&format!("{first} 0")).as_slice() {
        [
            Statement {
                stmt: Stmt::Define {
                    name, params: None, ..
                },
                ..
            },
        ] => name.clone(),
        _ => return None,
    };
    // A line that does not start with a bar is a row of nothing, which
    // `definition` has something to say about.
    let rows = lines.map(|line| cells(line).unwrap_or_default()).collect();
    Some(Table {
        name,
        headings,
        rows,
        dashes: dashes.len(),
    })
}

impl Table<'_> {
    /// The definition the table is: of a dictionary of dictionaries, or of
    /// what is wrong with it, which is then the answer to every lookup.
    pub fn definition(&self) -> Statement {
        let body = self.dictionary().unwrap_or_else(Expr::Error);
        Statement {
            stmt: Stmt::Define {
                name: self.name.clone(),
                params: None,
                body,
            },
            arrow: false,
            answer: None,
        }
    }

    fn dictionary(&self) -> Result<Expr, String> {
        let columns: Vec<(String, Option<Expr>)> = self
            .headings
            .iter()
            .map(|heading| {
                let (name, unit) = heading_parts(heading);
                (text(name), unit.map(|at| parse_expr(&heading[at])))
            })
            .collect();
        for (index, (name, _)) in columns.iter().enumerate() {
            if !name.is_empty() && columns[..index].iter().any(|(other, _)| other == name) {
                return Err(format!("two columns are named {name}"));
            }
        }
        if self.dashes != columns.len() {
            return Err(format!(
                "the table has {} columns and dashes for {}",
                columns.len(),
                self.dashes
            ));
        }
        let mut rows: Vec<(String, Expr)> = Vec::with_capacity(self.rows.len());
        let mut names = std::collections::HashSet::new();
        for row in &self.rows {
            let Some(first) = row.first() else {
                return Err("every line of a table starts with a |".to_string());
            };
            let name = text(first);
            if name.is_empty() {
                return Err("a row of the table has no name".to_string());
            }
            if row.len() != columns.len() {
                return Err(format!(
                    "the row {name} has {} cells for {} columns",
                    row.len(),
                    columns.len()
                ));
            }
            if !names.insert(name.clone()) {
                return Err(format!("two rows are named {name}"));
            }
            let mut entries = Vec::with_capacity(columns.len());
            for (index, ((column, unit), cell)) in columns.iter().zip(row).enumerate() {
                if column.is_empty() || cell.is_empty() {
                    continue;
                }
                // The first column is text, unless its heading has a unit.
                let value = match unit {
                    None if index == 0 => Expr::Str(name.clone()),
                    _ => calculation(cell, unit.as_ref()),
                };
                entries.push((column.clone(), value));
            }
            rows.push((name, Expr::Dict(entries)));
        }
        Ok(Expr::Dict(rows))
    }
}

/// A cell worked out in its column's unit, if it has one.
fn calculation(cell: &str, unit: Option<&Expr>) -> Expr {
    let value = parse_expr(&unescaped(cell));
    match (unit, &value) {
        (Some(_), Expr::Str(_) | Expr::Error(_)) | (None, _) => value,
        (Some(unit), _) if is_bare(&value) => Expr::mul(vec![value, unit.clone()]),
        // What names come to, and so whether it has a unit, is known later.
        (Some(unit), _) => Expr::Call(
            OF_UNIT.to_string(),
            vec![Arg::positional(value), Arg::positional(unit.clone())],
        ),
    }
}

/// How many rows a value has that is a table: a dictionary of dictionaries.
pub(crate) fn row_count(value: &Expr) -> Option<usize> {
    match value {
        Expr::Dict(rows)
            if !rows.is_empty() && rows.iter().all(|(_, row)| matches!(row, Expr::Dict(_))) =>
        {
            Some(rows.len())
        }
        _ => None,
    }
}

/// A table in few words, where a whole one would be too much to show.
pub(crate) fn summary(rows: usize) -> String {
    if rows == 1 {
        "1 row".to_string()
    } else {
        format!("{rows} rows")
    }
}

/// Whether a heading's or a row's name reads as `number`: `010` as 10 and
/// `1/4` as 0.25, but not `1/4-20`.
pub(crate) fn reads_as(name: &str, number: f64) -> bool {
    let plain = |text: &str| {
        let starts = |c: char| c.is_ascii_digit() || matches!(c, '.' | '-' | '+');
        if text.starts_with(starts) {
            text.parse::<f64>().ok()
        } else {
            None
        }
    };
    let value = match name.split_once('/') {
        Some((over, under)) => plain(over.trim())
            .zip(plain(under.trim()))
            .map(|(over, under)| over / under),
        None => plain(name),
    };
    value.is_some_and(|value| (value - number).abs() <= 1e-12 * number.abs())
}

type LineParts = Vec<(Part, Range<usize>)>;

/// What each line of a block is made of, when the block is a table: byte
/// ranges of the line, in order. The first line, with the name the table
/// defines, reads like any other and has none.
pub(crate) fn parts(block: &Block) -> Option<Vec<LineParts>> {
    read(block)?;
    let mut seen = 0;
    let lines =
        block.lines.iter().enumerate().map(|(index, line)| {
            let mut out = Vec::new();
            if index == 0 {
                return out;
            }
            if is_comment(line) {
                out.push((
                    Part::Comment,
                    line.len() - line.trim_start().len()..line.len(),
                ));
                return out;
            }
            seen += 1;
            let (marks, spans, comment) = split(line);
            out.extend(marks.into_iter().map(|at| (Part::Mark, at..at + 1)));
            for (column, span) in spans.into_iter().enumerate() {
                match (seen, column) {
                    (1, _) => {
                        let (name, unit) = heading_parts(&line[span.clone()]);
                        out.push((Part::Name, span.start..span.start + name.len()));
                        out.extend(unit.map(|unit| {
                            (Part::Code, span.start + unit.start..span.start + unit.end)
                        }));
                    }
                    (2, _) => out.push((Part::Mark, span)),
                    (_, 0) => out.push((Part::Name, span)),
                    _ => out.push((Part::Code, span)),
                }
            }
            out.extend(comment.map(|at| (Part::Comment, at..line.len())));
            out.retain(|(_, range)| !range.is_empty());
            out.sort_by_key(|(_, range)| range.start);
            out
        });
    Some(lines.collect())
}

fn is_comment(line: &str) -> bool {
    line.trim_start().starts_with('#')
}

/// `---`, `:---`, `---:` or `:---:`, of one dash or more.
fn is_rule(cell: &str) -> bool {
    let dashes = cell.strip_prefix(':').unwrap_or(cell);
    let dashes = dashes.strip_suffix(':').unwrap_or(dashes);
    !dashes.is_empty() && dashes.bytes().all(|c| c == b'-')
}

/// A line's cells, trimmed, or None for a line that does not start with a bar.
fn cells(line: &str) -> Option<Vec<&str>> {
    let (marks, spans, _) = split(line);
    (!marks.is_empty()).then(|| spans.into_iter().map(|span| &line[span]).collect())
}

/// Where a line's bars, its cells and its comment are. As Markdown has it, a
/// bar in a cell is written `\|`, in quotes or not, and the last bar may be
/// left out.
fn split(line: &str) -> (Vec<usize>, Vec<Range<usize>>, Option<usize>) {
    let mut marks = Vec::new();
    let mut spans = Vec::new();
    if !line.trim_start().starts_with('|') {
        return (marks, spans, None);
    }
    let trimmed = |from: usize, to: usize| {
        let cell = &line[from..to];
        let start = from + cell.len() - cell.trim_start().len();
        start..start + cell.trim().len()
    };
    let mut escaped = false;
    for (at, c) in line.char_indices() {
        if c == '|' && !escaped {
            if let Some(last) = marks.last() {
                spans.push(trimmed(last + 1, at));
            }
            marks.push(at);
        }
        escaped = c == '\\' && !escaped;
    }
    let rest = trimmed(marks.last().map_or(0, |last| last + 1), line.len());
    if line[rest.clone()].starts_with('#') {
        return (marks, spans, Some(rest.start));
    }
    if !rest.is_empty() {
        spans.push(rest);
    }
    (marks, spans, None)
}

/// A heading's name, and where in it its unit is: `inner (mm)` is `inner` in
/// `mm`. Brackets round anything but units are part of the name.
fn heading_parts(heading: &str) -> (&str, Option<Range<usize>>) {
    if let Some(open) = heading.strip_suffix(')').and_then(|rest| rest.rfind('(')) {
        let unit = open + 1..heading.len() - 1;
        let name = heading[..open].trim_end();
        if !name.is_empty() && is_unit(&parse_expr(&heading[unit.clone()])) {
            return (name, Some(unit));
        }
    }
    (heading, None)
}

/// Whether an expression has the form of a unit: names, multiplied, divided
/// and raised to powers. Which names are units is not asked: to Calcium an
/// unknown one is as good a unit as any.
fn is_unit(expr: &Expr) -> bool {
    fn shape(expr: &Expr) -> bool {
        match expr {
            Expr::Var(_) => true,
            Expr::Num(..) => expr.is_one(),
            Expr::Mul(items) => items.iter().all(shape),
            Expr::Pow(base, power) => shape(base) && matches!(**power, Expr::Num(..)),
            _ => false,
        }
    }
    shape(expr) && !expr.is_one()
}

fn unescaped(cell: &str) -> String {
    cell.replace("\\|", "|")
}

/// A name as it is looked up: in quotes or not, it is the same.
fn text(name: &str) -> String {
    let name = unescaped(name);
    match name
        .strip_prefix('"')
        .and_then(|name| name.strip_suffix('"'))
    {
        Some(inside) => inside.to_string(),
        None => name,
    }
}

#[cfg(test)]
mod tests {
    use crate::doc::{TokenClass, completions, evaluate, line_info, tokens};

    const SIZES: &str = "\
sizes = # AS568
  | dash | inner (mm)  | use               |
  | :--- | ----------: | - |
  | 010  | 6.07 ± 0.13 | small, for grease | # the common one
  # The next has no use.
  | 110  | 9.19 ± 0.13 |                   |
  | 1/4\" | 0.25 inch   | \"a \\| in it\"
";

    fn answers(source: &str) -> Vec<String> {
        evaluate(source)
            .answers
            .into_iter()
            .map(|answer| answer.text)
            .collect()
    }

    /// The reference has what a table answers; this is what it does not.
    #[test]
    fn a_lookup_that_finds_nothing_says_what_there_is() {
        let asked = [
            (
                "sizes[999, \"inner\"]",
                "there is no 999 in sizes: it has 010, 110, 1/4\"",
            ),
            (
                "sizes[110, \"use\"]",
                "there is no use in sizes[110]: it has dash, inner",
            ),
            // A mistake in a cell is that cell's alone.
            (
                "sizes[010, \"use\"]",
                "unexpected trailing input in \"small, for grease\"",
            ),
            ("sizes[010, \"inner\"]", "(6.07 ± 0.13) mm"),
            (
                "sizes[1/4, \"inner\"]",
                "there is no 0.25 in sizes: it has 010, 110, 1/4\"",
            ),
            ("sizes[\"1/4\\\"\", \"use\"]", "\"a | in it\""),
            (
                "sizes[3 mm]",
                "sizes is looked up by a text or a number, not by 3 mm",
            ),
            // Not known yet, and not everything in the table.
            ("sizes[size, \"inner\"]", "sizes[size, \"inner\"]"),
            (
                "{\"1\": 2, \"01\": 3}[1]",
                "1 could be \"1\" or \"01\" in the dictionary: ask for it in quotes",
            ),
        ];
        let source: String = asked
            .iter()
            .map(|(ask, _)| format!("    {ask} =>\n"))
            .collect();
        let expected: Vec<&str> = asked.iter().map(|(_, answer)| *answer).collect();
        assert_eq!(answers(&format!("{SIZES}\n{source}")), expected);
    }

    #[test]
    fn a_malformed_table_says_what_is_wrong_with_it() {
        let tables = [
            (
                "| a | b |\n | - |\n | 1 | 2 |",
                "the table has 2 columns and dashes for 1",
            ),
            (
                "| a | b |\n | - | - |\n | 1 | 2 | 3 |",
                "the row 1 has 3 cells for 2 columns",
            ),
            (
                "| a | b |\n | - | - |\n 1, 2",
                "every line of a table starts with a |",
            ),
            (
                "| a | b |\n | - | - |\n | 1 | 2 |\n | 1 | 3 |",
                "two rows are named 1",
            ),
            (
                "| a | a |\n | - | - |\n | 1 | 2 |",
                "two columns are named a",
            ),
            ("| a | b |\n | - | - |", "there is no 1 in t: it is empty"),
        ];
        for (table, why) in tables {
            assert_eq!(
                answers(&format!("t =\n {table}\nt[1, \"b\"] =>")),
                [why],
                "{table}"
            );
        }
        // Without its dashes it is a calculation, as ever.
        assert_eq!(answers("y =\n  |3 - 5|\ny =>"), ["2"]);
    }

    #[test]
    fn rows_are_uncertain_separately_and_a_cell_only_once() {
        let source = "t =
  | a | b (mm)   |
  | - | -------- |
  | 1 | 5 ± 0.3  |
  | 2 | 5 ± 0.3  |

row = t[1]
row[\"b\"] - t[1, \"b\"] =>
t[2, \"b\"] - t[1, \"b\"] =>
row =>";
        assert_eq!(
            answers(source),
            ["0", "(0 ± 0.42) mm", "{a: \"1\", b: (5 ± 0.3) mm}"]
        );
    }

    /// The names in a table are the texts they are looked up by, and a `#` in
    /// one is not a comment.
    #[test]
    fn a_table_is_colored_by_its_parts() {
        let source = "t =\n  | # of teeth | d (mm) |\n  | - | - |\n  | #7 | 2 wall | # drill";
        let words = |line: usize| -> Vec<(TokenClass, String)> {
            let text: Vec<char> = source.lines().nth(line).unwrap().chars().collect();
            tokens(source)[line]
                .iter()
                .filter(|span| span.class != TokenClass::Operator)
                .map(|span| {
                    (
                        span.class,
                        text[span.offset..span.offset + span.length]
                            .iter()
                            .collect(),
                    )
                })
                .collect()
        };
        let named = |class, text: &str| (class, text.to_string());
        assert_eq!(
            words(1),
            [
                named(TokenClass::Str, "# of teeth"),
                named(TokenClass::Str, "d"),
                named(TokenClass::Name, "mm")
            ]
        );
        assert_eq!(
            words(3),
            [
                named(TokenClass::Str, "#7"),
                named(TokenClass::Number, "2"),
                named(TokenClass::Name, "wall")
            ]
        );
        let comments: Vec<Option<usize>> =
            line_info(source).iter().map(|line| line.comment).collect();
        assert_eq!(comments, [None, None, None, Some(18)]);
        assert_eq!(
            completions(&format!("{source}\n\n"), 5, "t")[0].value,
            "1 row"
        );
    }
}
