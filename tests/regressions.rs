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
