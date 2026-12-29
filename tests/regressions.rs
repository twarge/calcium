use calcium_core::{check::check_source, doc};

fn answer(expr: &str) -> String {
    doc::evaluate(&format!("    {expr} =>"))
        .answers
        .remove(0)
        .text
}

#[test]
fn distinct_exact_terms_survive_default_rounding() {
    assert_ne!(answer("(x + 1/3)/(x + 33333/100000)"), "1");
    assert_ne!(answer("sin(x + 1.00001) - sin(x + 1.00002)"), "0");
    assert_eq!(answer("(x + 1/3)/(x + 2/6)"), "1");
}

#[test]
fn powers_respect_domains() {
    assert_ne!(answer("sqrt(x^2)"), "x");
    assert_ne!(answer("sqrt(x*y)"), "sqrt(x) sqrt(y)");
    assert_eq!(answer("(-1..2)^2"), "0..4");
    assert_eq!(answer("(-2..3)^4"), "0..81");
    assert_eq!(answer("(-2..3)^3"), "-8..27");
    assert_eq!(answer("(-2..-1)^-2"), "0.25..1");
    assert_eq!(answer("(-1..1)^-1"), "1/(-1..1)");
    for infinite in ["sqrt(-Infinity)", "sqrt(-1/0)"] {
        assert_eq!(answer(infinite), "Infinity*i");
    }
    assert_eq!(answer("(-1/0)^3"), "-Infinity");
}

#[test]
fn roots_give_up_what_is_never_negative() {
    for (expr, root) in [
        ("sqrt(4x)", "2*sqrt(x)"),
        ("sqrt(-4x)", "2*sqrt(-x)"),
        ("sqrt(2x)", "sqrt(2 x)"),
        ("sqrt(9 m^2*x^2)", "3 m*sqrt(x^2)"),
        ("sqrt(-4 m^2)", "2i*m"),
        ("(-8 m^3)^(1/3)", "(-8 m^3)^0.3333"),
        ("sqrt((1..4) m^2) in cm", "(100..200)*cm"),
        ("sqrt((-1..4) m^2)", "sqrt(-1..4)*m"),
        ("sqrt(5 s*y)", "sqrt(5 y)*sqrt(s)"),
        ("sqrt((9 ± 1) m^2) in cm", "(300 ± 17) cm"),
        ("|[3 m, 4 m]|", "5*|m|"),
        ("|[2a, 0]|", "2*|a|"),
        ("|[a, b]|", "sqrt(|a|^2 + |b|^2)"),
    ] {
        assert_eq!(answer(expr), root, "{expr}");
    }
    // Exact where the root is not, so that squaring it gives it back.
    assert_eq!(answer("sqrt(2x)^2 == 2x"), "true");
}

#[test]
fn decimal_exponents_collect_however_they_are_written() {
    assert_eq!(answer("x^1.5 + x*x^0.5"), "2 x^1.5");
    assert_eq!(answer("der(x^2.5, x) - 2.5*x^1.5"), "0");
    assert_eq!(answer("x^1.5 == x*x^0.5"), "true");
    assert_eq!(answer("x^2.0 + x^2"), "2 x^2");
    assert_eq!(answer("h(1.5) - h(3/2)"), "0");
}

#[test]
fn uncertainty_needs_no_declared_unit() {
    let source = "    cost = 5 apples ± 1 apples
    2*cost =>
    3 hr * (25 gadgets/hr ± 5 gadgets/hr) =>
    (5 widgets ± 0.1 widgets)*(3 widgets ± 0.1 widgets) =>
    4 apples ±[+1 apples, -2 apples] =>";
    let answers: Vec<String> = doc::evaluate(source)
        .answers
        .into_iter()
        .map(|answer| answer.text)
        .collect();
    assert_eq!(
        answers,
        [
            "(10 ± 2) apples",
            "(75 ± 15) gadgets",
            "(15 ± 0.58) widgets^2",
            "(4 ±[+1, -2]) apples",
        ]
    );
}

#[test]
fn indeterminate_products_are_undefined() {
    for expr in ["0/0", "0 * Infinity", "0 * (1/0)", "Infinity/Infinity"] {
        assert_eq!(answer(expr), "NaN", "{expr}");
    }
}

#[test]
fn implicit_unit_coefficient_is_one() {
    assert_eq!(answer("min(2 m/s, 1 m/s)"), "1 m/s");
    assert_eq!(answer("max(1 m/s, 2 m/s)"), "2 m/s");
}

#[test]
fn error_flags_include_nested_errors() {
    for expr in ["1..[1,2;3]", "[1,2;3] < 2"] {
        let doc = doc::evaluate(&format!("    {expr} =>"));
        assert!(doc.answers[0].is_error);
        assert_eq!(doc.answers[0].text, "matrix rows differ in length");
    }
}

#[test]
fn check_uses_each_populated_slot() {
    let report = check_source("    2+2 => 4; 3+3 => 999\n    1+1 => ; 2+3 => 5", false);
    assert_eq!((report.exact, report.wrong), (2, 1));
}

#[test]
fn rewrite_preserves_non_answer_text() {
    let text = "🧮 Notes\n    2+2 => 999; 3+3 ⇒ 5 # note\n    \"a => b\" =>";
    let once = doc::rewrite(text);
    assert_eq!(doc::rewrite(&once), once);
    assert_eq!(doc::strip_answers(text), doc::strip_answers(&once));
}

#[test]
fn an_invalid_line_keeps_what_its_author_wrote() {
    // Indented prose that mentions the arrow.
    let prose = "    - Pay attention to the `=>` symbol, everything to its right is replaced
    1. Open the menu: View => Zoom in
    Don't click Edit => Preferences yet
    step 1: open the valve => water, slowly
    3 apples, 2 pears => lunch for two
    3 apples, 2 pears => 5 fruits
    items 1, 2 => 3
    2, 3 => 🧮
    - a point that goes on, =>
      over a second line";
    assert_eq!(doc::rewrite(prose), prose);
    assert_eq!(doc::strip_answers(prose), prose);

    // A calculation is still told what is wrong with it, once.
    for (line, told) in [
        ("    a + b) =>", "    a + b) => unexpected input"),
        ("    2 + 3) => 5", "    2 + 3) => unexpected input"),
        ("    , a =>", "    , a => unexpected Comma"),
    ] {
        assert_eq!(doc::rewrite(line), told);
        assert_eq!(doc::rewrite(told), told);
        assert_eq!(
            doc::strip_answers(told),
            doc::strip_answers(line).trim_end()
        );
    }
    assert_eq!(
        doc::rewrite("    2 + 3 => unexpected input"),
        "    2 + 3 => 5"
    );
}

#[test]
fn invalid_saved_calculations_fail_checking() {
    assert_eq!(check_source("    1 < 2 < 3 => 99", false).missing, 1);
    assert_eq!(
        check_source("    [1,2;3] => matrix rows differ in length", false).missing,
        1
    );
}

#[test]
fn simplifying_then_substituting_agrees_with_direct_evaluation() {
    use calcium_core::{ast::Expr, eval::Env, parser::parse_expr};
    for input in [
        "sqrt(x^2) + x",
        "sqrt(x * y)",
        "(x + 1/3)/(x + 33333/100000)",
        "sin(x + 1.00001) - sin(x + 1.00002)",
    ] {
        let original = parse_expr(input);
        let symbolic = Env::with_prelude().eval(&original);
        for x in [-3, -1, 0, 2, 5] {
            let mut env = Env::with_prelude();
            env.define("x", None, Expr::num(x));
            env.define("y", None, Expr::num(-2));
            assert_eq!(env.eval(&symbolic), env.eval(&original), "{input}, x={x}");
        }
    }
    // The same for what a root gives up, to the last bit of a float.
    for input in ["sqrt(4*x*y)", "sqrt(-9*x)", "sqrt(4*x^2)", "sqrt(5*x*|y|)"] {
        let symbolic = answer(input);
        for x in [-3, -1, 2, 5] {
            let at = |expr: &str| {
                let source = format!("    x = {x}\n    y = -2\n    {expr} =>");
                doc::evaluate(&source).answers[0].text.clone()
            };
            assert_eq!(at(&symbolic), at(input), "{input}, x={x}");
        }
    }
}

#[test]
fn structural_keys_distinguish_close_rationals_and_normalize_float_integers() {
    use calcium_core::num::Num;
    use std::collections::HashSet;
    let values = HashSet::from([
        Num::one(),
        Num::Flt(1.0),
        Num::ratio(1, 3),
        Num::Flt(1.0 / 3.0),
        Num::Flt(f64::NAN),
        Num::Flt(-f64::NAN),
    ]);
    assert_eq!(values.len(), 4);
}
