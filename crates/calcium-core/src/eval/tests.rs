use super::*;
use crate::parser::parse_expr;

fn env() -> Env {
    Env::with_prelude()
}

fn e(env: &Env, src: &str) -> String {
    render(&env.eval(&parse_expr(src)))
}

fn run(lines: &[&str]) -> (Env, String) {
    let mut env = Env::with_prelude();
    let mut last = String::new();
    for line in lines {
        for statement in parse_line(line) {
            match statement.stmt {
                Stmt::Define { name, params, body } => env.define(&name, params, body),
                Stmt::Expr(expr) => last = render(&env.eval(&expr)),
                Stmt::Equation { lhs, rhs } => env.push_equation(lhs, rhs),
                _ => {}
            }
        }
    }
    (env, last)
}

#[test]
fn substitutes_definitions() {
    let (_, out) = run(&["stamp = $0.73", "budget = $50", "budget/stamp"]);
    assert_eq!(out, "68.4932");
}

#[test]
fn definitions_are_lazy_so_later_edits_flow_through() {
    // The behaviour that forces definitions to stay unevaluated: redefining
    // an input changes an answer defined before it.
    let (_, before) = run(&["rate = $10", "total = 3 * rate", "total"]);
    assert_eq!(before, "$30");
    let (_, after) = run(&["rate = $10", "total = 3 * rate", "rate = $20", "total"]);
    assert_eq!(after, "$60");
}

#[test]
fn self_reference_declares_a_free_symbol() {
    // `r = r` and `A => A` must not hang.
    let (_, out) = run(&["r = r", "r"]);
    assert_eq!(out, "r");
    let (_, out) = run(&["v = i * r", "r = r", "v"]);
    assert_eq!(out, "i*r");
}

#[test]
fn calls_functions_positionally_and_by_name() {
    let (_, out) = run(&["energy(m, v) = m*v^2/2", "energy(4, 3)"]);
    assert_eq!(out, "18");
    let (_, out) = run(&["energy(m, v) = m*v^2/2", "energy(v=3, m=4)"]);
    assert_eq!(out, "18");
}

#[test]
fn definitions_become_functions_with_implicit_parameters() {
    let lerp = "mix = low + fraction * (high - low)";
    let (_, out) = run(&[lerp, "mix(fraction = 0)"]);
    assert_eq!(out, "low");
    let (_, out) = run(&[lerp, "mix(fraction = 1)"]);
    assert_eq!(out, "high");
    let (_, out) = run(&[lerp, "mix(fraction = 0.8)"]);
    assert_eq!(out, "0.8 high + 0.2 low");
}

#[test]
fn named_arguments_may_bind_any_free_variable() {
    let (_, out) = run(&["y(x) = m*x + b", "y(10, m=2, b=103)"]);
    assert_eq!(out, "123");
    // Terms are sorted by key with the constant last, so a result is the
    // same every time it is recomputed.
    let (_, out) = run(&["y(x) = m*x + b", "y(10)"]);
    assert_eq!(out, "b + 10 m");
}

#[test]
fn units_stay_symbolic_until_a_conversion_forces_them() {
    let env = env();
    // Unlike terms do not collapse into seconds.
    assert_eq!(e(&env, "4 weeks + 6 days"), "6 days + 4 weeks");
    // But a conversion expands everything.
    assert_eq!(e(&env, "100 ft in m"), "30.48 m");
    assert_eq!(e(&env, "100 yards in m"), "91.44 m");
    assert_eq!(e(&env, "6 tablespoons in cups"), "0.375 cups");
}

#[test]
fn uncertainty_propagates_by_first_order_analysis() {
    let (env, _) = run(&["m = 2 ± 1", "a = 10 ± 0.3", "b = 7 ± 0.4"]);
    let u = |src: &str| render(&env.eval_uncertain(&parse_expr(src)).unwrap());
    assert_eq!(u("m"), "2 ± 1");
    assert_eq!(u("m + 3"), "5 ± 1");
    // First-order, not interval: sigma is 2·m·σ, and the centre is exact.
    assert_eq!(u("m^2"), "4 ± 4");
    // Independent errors add in quadrature: sqrt(0.3² + 0.4²) = 0.5.
    assert_eq!(u("a + b"), "17 ± 0.5");
    assert_eq!(u("a*b"), "70 ± 4.5");
    // Correlation through a shared variable cancels exactly.
    assert_eq!(u("m - m"), "0");
    // And partially: a/(a+b) is not the independent-quotient formula.
    assert_eq!(u("a/(a + b)"), "0.588 ± 0.016");
}

#[test]
fn uncertainty_carries_units_and_conversions() {
    // No parentheses needed: `±` fuses number-to-number before the
    // unit applies, so the sigma is in millamps too.
    let (env, _) = run(&["current = 50 ± 1 mA", "R = 2 kΩ"]);
    let u = |src: &str| render(&env.eval_uncertain(&parse_expr(src)).unwrap());
    assert_eq!(u("current"), "(50 ± 1) mA");
    assert_eq!(u("current in A"), "(0.05 ± 0.001) A");
    assert_eq!(u("current * R in V"), "(100 ± 2) V");
}

#[test]
fn an_uncertainty_converts_however_its_units_are_written() {
    let (env, _) = run(&[
        "rod = 20 mm ± 0.1 mm",
        "slot = 1 inch ± 0.1 mm",
        "bush = 20 mm ±[+0.1 mm, -50 um]",
        "worn(x) = x ± 0.1 mm",
        "a = 3 ± 0.1 m",
        "b = 6 ± 0.1 m",
        "warm = 20 degC ± 0.5 degC",
    ]);
    let u = |src: &str| render(&env.eval_uncertain(&parse_expr(src)).unwrap());
    // It reads as it is written, and converts with its error.
    assert_eq!(u("slot + rod"), "(inch + 20 mm) ± 0.1414 mm");
    assert_eq!(u("(slot + rod) in mm"), "(45.4 ± 0.14) mm");
    assert_eq!(u("bush in um"), "(20,000 ±[+100, -50]) um");
    assert_eq!(u("0 mm ± 0.1 mm in um"), "(0 ± 100) um");
    // One measurement inside a conversion and out of it.
    assert_eq!(u("(rod in mm) - rod"), "0");
    assert_eq!(u("worn(20 mm) + (worn(20 mm) in mm)"), "(40 ± 0.2) mm");
    // The units need not cancel as the formula is written.
    assert_eq!(u("slot^2 in mm^2"), "(645.2 ± 5.1) mm^2");
    assert_eq!(u("1/(1/a + 1/b) in cm"), "(200 ± 4.6) cm");
    assert_eq!(u("(warm + 30 degC)/2 in K"), "(298.15 ± 0.25) K");
    // What is no such quantity is told of by its value.
    assert_eq!(u("rod in kg"), "error: cannot convert 0.02 m to kg");
    assert_eq!(
        u("a^2 + b in cm"),
        "error: cannot convert 6 m + 9 m^2 to 0.01 m"
    );
}

#[test]
fn plus_minus_binds_tighter_than_multiplication_and_powers() {
    let env = env();
    let u = |src: &str| render(&env.eval_uncertain(&parse_expr(src)).unwrap());
    assert_eq!(u("4 * 2 ± 0.1"), "8 ± 0.4");
    assert_eq!(u("2 ± 0.1 mm"), "(2 ± 0.1) mm");
    assert_eq!(u("2 ± 0.1 ^ 2"), "4 ± 0.4");
}

#[test]
fn an_uncertainty_may_be_more_one_way_than_the_other() {
    let (env, _) = run(&["w = 5 ±[+0.1, -0.0] mm", "g = 3 ± 0.2 mm", "x = 12"]);
    let u = |src: &str| render(&env.eval_uncertain(&parse_expr(src)).unwrap());
    assert_eq!(u("1 ±[+0.1, -0.0]"), "1 ±[+0.1, -0]");
    // The signs say which side is which, and the same both ways is
    // the one size.
    assert_eq!(u("1 ±[-0.05, +0.1] mm"), "(1 ±[+0.1, -0.05]) mm");
    assert_eq!(u("1 ±[+0.1, -0.1]"), "1 ± 0.1");
    // Fused with its number like the one size, and unfused after a name.
    assert_eq!(u("4 * 2 ±[+0.1, -0.2]"), "8 ±[+0.4, -0.8]");
    assert_eq!(u("x ±[+0.1, -0.2]"), "12 ±[+0.1, -0.2]");
    // Each side goes where the result goes: over stays over through a
    // rising function and turns under through a falling one.
    assert_eq!(u("2 w"), "(10 ±[+0.2, -0]) mm");
    assert_eq!(u("10 mm - w"), "(5 ±[+0, -0.1]) mm");
    assert_eq!(u("w in inch"), "(0.1969 ±[+0.0039, -0]) inch");
    // The sides are summed apart, each in quadrature.
    assert_eq!(u("w + g"), "(8 ±[+0.22, -0.2]) mm");
    // Correlations survive as they do for the one size.
    assert_eq!(u("w - w"), "0");
    // Neither two sides over nor anything but two is an uncertainty.
    for wrong in ["1 ±[+0.1, +0.2]", "1 ±[0.1]", "1 ±[1, 2; 3, 4]"] {
        let said = render(&env.eval(&parse_expr(wrong)));
        assert!(
            said.contains("an uncertainty is one size"),
            "{wrong}: {said}"
        );
    }
}

#[test]
fn unfused_plus_minus_reads_like_addition() {
    let (env, _) = run(&["x = 12", "dx = 0.25"]);
    let u = |src: &str| render(&env.eval_uncertain(&parse_expr(src)).unwrap());
    assert_eq!(u("x ± dx"), "12 ± 0.25");
    // Like `+`, the product to the left is the centre and the term to
    // the right is the sigma.
    assert_eq!(u("2*x ± dx"), "24 ± 0.25");
    assert_eq!(u("x ± dx/2"), "12 ± 0.13");
}

#[test]
fn certain_expressions_take_the_ordinary_path() {
    let (env, _) = run(&["x = 4"]);
    assert!(env.eval_uncertain(&parse_expr("x + 1")).is_none());
    assert!(env.eval_uncertain(&parse_expr("100 ft in m")).is_none());
}

#[test]
fn intervals_convert_scale_and_pass_through_monotone_functions() {
    let env = env();
    // Endpoint-wise conversion, scaling, and inversion.
    assert_eq!(e(&env, "(100..200) cm in m"), "(1..2)*m");
    assert_eq!(e(&env, "(1..3) * 30 mA"), "(30..90)*mA");
    assert_eq!(e(&env, "(2..4)^-1"), "0.25..0.5");
    // Monotone functions act on the endpoints; sqrt keeps exactness.
    assert_eq!(e(&env, "sqrt(1..4)"), "1..2");
    assert_eq!(e(&env, "log10(10..1000)"), "1..3");
    // A negative-reaching interval has no real square root; stay put.
    assert_eq!(e(&env, "sqrt(-4..4)"), "sqrt(-4..4)");
}

#[test]
fn converts_compound_units() {
    let env = env();
    assert_eq!(e(&env, "12 V * 2 A in kW"), "0.024 kW");
    assert_eq!(e(&env, "42 mph in kmph"), "67.5924 kmph");
    let (_, out) = run(&[
        "distance = 3.1 miles",
        "time = 27 minutes",
        "distance / time in miles/hour",
    ]);
    assert_eq!(out, "6.8889 miles/hour");
}

#[test]
fn applies_si_prefixes_without_enumerating_them() {
    let env = env();
    assert_eq!(e(&env, "123,456.789012 W in kW"), "123.4568 kW");
    assert_eq!(e(&env, "123,456.789012 W in MW"), "0.1235 MW");
    assert_eq!(e(&env, "123,456.789012 W in mW"), "123,456,789.012 mW");
    assert_eq!(e(&env, "123,456.789012 W in µW"), "123,456,789,012 µW");
}

#[test]
fn user_defined_units_work_like_built_in_ones() {
    let (_, out) = run(&["sacks = 25 kg", "1 tonne in sacks"]);
    assert_eq!(out, "40 sacks");
}

#[test]
fn converts_to_percent_and_radix() {
    let env = env();
    assert_eq!(e(&env, "21/45 in %"), "46.6667%");
    assert_eq!(e(&env, "200 in hex"), "0xC8");
    assert_eq!(e(&env, "200 in octal"), "0o310");
    assert_eq!(e(&env, "200 in binary"), "0b11001000");
}

#[test]
fn tracks_units_through_a_physics_model() {
    let (_, out) = run(&[
        "x(t) = 1/2 * a * t^2 + v0*t + x0",
        "a = -9.8m/s/s",
        "v0 = 100m/s",
        "x0 = 490m",
        "x(10s)",
    ]);
    assert_eq!(out, "1,000 m");
}

#[test]
fn spreadsheet_style_accumulation() {
    let (_, out) = run(&[
        "job total = callout + (parts + labour) * hours",
        "hours   = 6",
        "callout = $80",
        "parts   = $45",
        "labour  = $65",
        "job total",
    ]);
    assert_eq!(out, "$740");
}

#[test]
fn currency_conversion() {
    let env = env();
    assert!(e(&env, "$20 in eur").ends_with("eur") || e(&env, "$20 in eur").ends_with('€'));
    let (_, out) = run(&["$33 in ¥"]);
    assert!(out.contains('¥'), "expected a yen result, got {out}");
}

#[test]
fn a_recursion_whose_guard_cannot_resolve_runs_out_of_fuel() {
    // `nn` for `n` — one typo'd character in the base case, so the guard
    // never resolves and *both* recursive calls expand. MAX_CALLS bounds
    // the depth, but a two-branch recursion doubles per level: the
    // symbolic result is exponential, and only the fuel budget stands
    // between a typo and a frozen editor. This test finishing at all is
    // the regression check.
    let source = "fib(n) = if nn < 2 then n else fib(n - 1) + fib(n - 2)\nfib(30) =>";
    let document = crate::doc::evaluate(source);
    assert_eq!(document.answers.len(), 1);
    assert!(
        document.answers[0].is_error,
        "got {:?}",
        document.answers[0]
    );
    assert_eq!(document.answers[0].text, FUEL_ERROR);
}
