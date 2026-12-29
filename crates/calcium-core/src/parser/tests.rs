use super::*;
use crate::format::render;

/// Round-trips through the formatter, which is the clearest way to assert
/// on tree shape without writing out the whole structure.
fn p(src: &str) -> String {
    render(&parse_expr(src))
}

#[test]
fn implicit_multiplication_binds_tighter_than_explicit() {
    // The single most consequential precedence rule in the language.
    assert_eq!(p("2x/3y"), p("(2*x)/(3*y)"));
    assert_eq!(p("2*x/3*y"), p("((2*x)/3)*y"));
    assert_ne!(p("2x/3y"), p("2*x/3*y"));
}

#[test]
fn in_is_conversion_only_when_something_follows() {
    // Inches, because nothing can follow.
    assert_eq!(p("5 ft + 4 in"), p("5*ft + 4*in"));
    assert_eq!(p("(5 ft + 4 in)"), p("5*ft + 4*in"));
    // Conversion, because a unit follows.
    assert!(matches!(parse_expr("100 ft in m"), Expr::Convert(..)));
    assert!(matches!(parse_expr("expenses in $/mo"), Expr::Convert(..)));
    // Lowest precedence: the whole quotient converts, not just `time`.
    assert!(matches!(
        parse_expr("distance / time in miles/hour"),
        Expr::Convert(..)
    ));
}

#[test]
fn let_value_is_not_swallowed_by_conversion() {
    // `let x = point[0] in ...`: the `in` closes the binding even though a
    // primary follows it.
    let e = parse_expr("let x = point[0] in x + 1");
    assert!(matches!(e, Expr::Let(..)), "got {e:?}");
}

#[test]
fn merges_multiword_identifiers() {
    assert_eq!(parse_expr("mass of earth"), Expr::var("mass of earth"));
    assert_eq!(
        parse_expr("cost of trip(gas mileage=x)"),
        Expr::Call(
            "cost of trip".to_string(),
            vec![Arg::named("gas mileage", Expr::var("x"))]
        )
    );
    // A number then a word is multiplication, not a name.
    assert_eq!(p("10 m"), p("10*m"));
}

#[test]
fn symbols_do_not_glue_to_names() {
    assert_eq!(p("$350"), p("350*$"));
    assert_eq!(p("60°"), p("60*°"));
    assert_eq!(p("80%"), p("80*%"));
}

#[test]
fn division_and_juxtaposition_in_unit_expressions() {
    assert_eq!(p("-9.8m/s/s"), p("((-9.8*m)/s)/s"));
    assert_eq!(p("$100,000/12 month"), p("100000*$/(12*month)"));
    assert_eq!(p("6.25 height/cm"), p("(6.25*height)/cm"));
}

#[test]
fn parses_matrices_and_indexing() {
    assert_eq!(
        parse_expr("[1, 2; 3, 4]"),
        Expr::Matrix(vec![vec![n(1), n(2)], vec![n(3), n(4)]])
    );
    assert_eq!(
        parse_expr("[1, 2, 3]"),
        Expr::Matrix(vec![vec![n(1), n(2), n(3)]])
    );
    assert!(matches!(parse_expr("mat[0,0]"), Expr::Index(..)));
    assert!(matches!(
        parse_expr("big matrix[0..1, 1..2]"),
        Expr::Index(..)
    ));
    assert!(matches!(parse_expr("[1, 2; 3, 4]^T"), Expr::Transpose(_)));
}

#[test]
fn pipes_are_absolute_value_in_prefix_position_and_or_in_infix() {
    assert!(matches!(parse_expr("|-4|"), Expr::Abs(_)));
    assert!(matches!(parse_expr("|point a - point b|"), Expr::Abs(_)));
    // Nested pipes inside an abs must not read as bitwise-or.
    assert_eq!(p("|foo|^2 + |bar|^2"), p("|foo|^2 + |bar|^2"));
    assert!(matches!(parse_expr("|foo|^2"), Expr::Pow(..)));
    assert!(matches!(parse_expr("a || b"), Expr::Logic(LogicOp::Or, ..)));
    assert!(matches!(parse_expr("||vec||"), Expr::Norm(_, None)));
    assert!(matches!(parse_expr("||vec||1"), Expr::Norm(_, Some(_))));
}

#[test]
fn one_over_two_i_is_a_reciprocal_not_a_half() {
    // `im(z) = 1/2i*(z - conj(z))` only gives the right answer if this
    // parses as 1/(2i).
    assert_eq!(p("1/2i"), p("1/(2*i)"));
}

#[test]
fn parses_if_and_let() {
    assert!(matches!(
        parse_expr("if v < 0 then -v else v"),
        Expr::If(..)
    ));
    // else-if chains nest in the else branch.
    let chained = parse_expr("if a then 1 else if b then 2 else 3");
    match chained {
        Expr::If(_, _, otherwise) => assert!(matches!(*otherwise, Expr::If(..))),
        other => panic!("expected nested if, got {other:?}"),
    }
}

#[test]
fn parses_definitions_and_equations() {
    let stmts = parse_line("y(x) = m*x + b");
    assert!(matches!(
        &stmts[0].stmt,
        Stmt::Define { name, params: Some(p), .. } if name == "y" && p == &["x"]
    ));

    let stmts = parse_line("stamp = $0.73");
    assert!(matches!(&stmts[0].stmt, Stmt::Define { name, params: None, .. } if name == "stamp"));

    // A compound left side is an equation to be solved, not a definition.
    let stmts = parse_line("12x + 13y = 163");
    assert!(matches!(&stmts[0].stmt, Stmt::Equation { .. }));

    let stmts = parse_line("coefficients * xy = solution");
    assert!(matches!(&stmts[0].stmt, Stmt::Equation { .. }));

    let stmts = parse_line("expenses +=");
    assert!(matches!(&stmts[0].stmt, Stmt::SumDefine { name } if name == "expenses"));
}

#[test]
fn discards_stale_results_after_the_arrow() {
    // The answer is always recomputed, so whatever sits after `=>` is
    // skipped — including a `;` inside a matrix result.
    let stmts = parse_line("2 + 2           => 4");
    assert_eq!(stmts.len(), 1);
    assert!(stmts[0].arrow);
    assert_eq!(stmts[0].stmt, Stmt::Expr(Expr::Add(vec![n(2), n(2)])));

    let stmts = parse_line("[1, 2; 3, 4]^T => [1, 3; 2, 4]");
    assert_eq!(stmts.len(), 1);
    assert!(stmts[0].arrow);
}

#[test]
fn splits_semicolon_separated_statements() {
    let stmts = parse_line("gap(a, b) = abs(a - b); gap(10, 12) => 2; gap(10, 11) => 1");
    assert_eq!(stmts.len(), 3);
    assert!(matches!(&stmts[0].stmt, Stmt::Define { name, .. } if name == "gap"));
    assert!(stmts[1].arrow && stmts[2].arrow);
}

#[test]
fn parses_directives() {
    let stmts = parse_line("@precision = 8");
    assert!(
        matches!(&stmts[0].stmt, Stmt::Directive { name, value: Some(_) } if name == "@precision")
    );
    let stmts = parse_line("@fr-FR");
    assert!(matches!(&stmts[0].stmt, Stmt::Directive { name, value: None } if name == "@fr-FR"));
}

#[test]
fn implicit_parameters_follow_order_of_appearance() {
    // A definition with no parameter list takes its variables in order of
    // first appearance, so `low + fraction*(high - low)` gets
    // (low, fraction, high).
    let body = parse_expr("low + fraction * (high - low)");
    assert_eq!(body.free_vars(), vec!["low", "fraction", "high"]);
}

#[test]
fn let_bound_names_are_not_free() {
    let body = parse_expr("let x = point[0] in x * ca");
    assert_eq!(body.free_vars(), vec!["point", "ca"]);
}

#[test]
fn depth_capped_nesting_is_an_error_not_a_stack_overflow() {
    // A stack overflow aborts the whole process — catch_unwind at the FFI
    // cannot stop it — so the parser has to bound itself. 65,536 levels
    // used to kill an 8 MiB stack; ~150 sufficed on a 512 KiB thread.
    let deep = format!("{}1{}", "(".repeat(65_536), ")".repeat(65_536));
    assert!(matches!(parse_expr(&deep), Expr::Error(_)));
    assert!(matches!(parse_expr(&"(".repeat(65_536)), Expr::Error(_)));
    // `-` chains and `^` towers recurse through `unary`, not `expr`.
    let minus = format!("{}1", "-".repeat(65_536));
    assert!(p(&minus).contains("nested too deeply"), "got {}", p(&minus));
    let towers = "2^".repeat(65_536) + "2";
    assert!(
        p(&towers).contains("nested too deeply"),
        "got {}",
        p(&towers)
    );
    // Nesting a person could plausibly write is untouched. A paren level
    // burns two depth units, so 50 levels uses 100 of the 128.
    let fine = format!("{}1{}", "(".repeat(50), ")".repeat(50));
    assert_eq!(p(&fine), "1");
}
#[test]
fn a_ragged_matrix_is_an_error_not_a_panic() {
    // The half-typed state of `[1, 2; 3, 4]`. Downstream code indexes
    // every row by the width of the first.
    for src in [
        "|[1, 2; 3]|",
        "[1, 2; 3]^T",
        "[1, 2; 3] * [1, 2; 3, 4]",
        "[1, 2; 3] + [1, 2; 3, 4]",
    ] {
        let text = crate::doc::rewrite(&format!("    {src} =>"));
        assert!(text.contains("matrix rows differ in length"), "{text}");
    }
}

#[test]
fn empty_matrices_and_extreme_exponents_do_not_panic() {
    for src in [
        "[] * [1, 2]",
        "[1, 2] * []",
        "[] + []",
        "[] == []",
        "1.0e-65535",
        "1.0e-70000 * 2.0",
    ] {
        crate::doc::rewrite(&format!("    {src} =>"));
    }
    crate::doc::rewrite("    [] * x = [1]\n    x =>");
}
