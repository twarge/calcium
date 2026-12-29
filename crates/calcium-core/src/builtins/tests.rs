use super::*;
use crate::format::render;
use crate::parser::{parse_expr, parse_line};

fn run(lines: &[&str]) -> String {
    let mut env = Env::with_prelude();
    let mut last = String::new();
    for line in lines {
        for statement in parse_line(line) {
            match statement.stmt {
                Stmt::Define { name, params, body } => env.define(&name, params, body),
                Stmt::Expr(expr) => last = render(&env.eval(&expr)),
                _ => {}
            }
        }
    }
    last
}

fn e(src: &str) -> String {
    let env = Env::with_prelude();
    render(&env.eval(&parse_expr(src)))
}

#[test]
fn elementary_functions() {
    assert_eq!(e("sin(pi/6)"), "0.5");
    assert_eq!(e("floor(8/3)"), "2");
    assert_eq!(e("ceil(8/3)"), "3");
    assert_eq!(e("log(1000, 2)"), "9.9658");
    assert_eq!(e("2^ceil(log(1000, 2))"), "1,024");
    assert_eq!(e("sqrt(9)"), "3");
    assert_eq!(e("log10(1000)"), "3");
    assert_eq!(e("round(2.5)"), "2");
    assert_eq!(e("sign(-100)"), "-1");
}

#[test]
fn trigonometry_accepts_angles_with_units() {
    assert_eq!(e("cos(60°)"), "0.5");
    assert_eq!(e("cos(60 deg)"), "0.5");
    assert_eq!(e("cos(pi/3)"), "0.5");
    assert_eq!(e("atan2(10,10) in °"), "45°");
    assert_eq!(e("acos(0.5) in °"), "60°");
    assert_eq!(e("asin(0.5) in °"), "30°");
    assert_eq!(e("atan(-1) in °"), "-45°");
}

#[test]
fn complex_helpers() {
    assert_eq!(e("sqrt(-10000)"), "100i");
    assert_eq!(e("conj(3i)"), "-3i");
    assert_eq!(e("conj(2 + 3i)"), "-3i + 2");
    assert_eq!(e("re(3 + 5i)"), "3");
    assert_eq!(e("im(3 + 5i)"), "5");
}

#[test]
fn statistics_and_combinatorics() {
    assert_eq!(e("average(85, 92, 95)"), "90.6667");
    assert_eq!(e("mean([85, 92, 95])"), "90.6667");
    assert_eq!(e("choose(8, 3)"), "56");
    assert_eq!(e("nCr(52, 5)"), "2,598,960");
    assert_eq!(e("choose(8, -1)"), "0");
    assert_eq!(e("max(-11, 222, -1, 11)"), "222");
    assert_eq!(e("min([-1, 0, 2])"), "-1");
}

#[test]
fn matrix_operations() {
    assert_eq!(e("[1, 2; 3, 4]^-1"), "[-2, 1; 1.5, -0.5]");
    assert_eq!(e("|[1, 2; 3, 4]|"), "-2");
    assert_eq!(e("inv([1, 2; 3, 4])"), "[-2, 1; 1.5, -0.5]");
    assert_eq!(e("|[a, b; c, d]|"), "a*d - b*c");
    assert_eq!(e("dot([1, 0, 0], [0, 1, 0])"), "0");
    assert_eq!(e("cross([1, 0, 0], [0, 1, 0])"), "[0, 0, 1]");
    assert_eq!(e("dot([a, b], [c, d])"), "a*c + b*d");
    assert_eq!(e("|[1, 2, 3]|"), "3.7417");
    assert_eq!(e("len([1,2])"), "2");
}

#[test]
fn indexes_column_major() {
    let base = &["mat = [0, 1; 2, 3]"];
    assert_eq!(run(&[base[0], "mat[0,0]"]), "0");
    assert_eq!(run(&[base[0], "mat[1,1]"]), "3");
    assert_eq!(run(&[base[0], "mat[1,0]"]), "2");
    // Single-index reads run down the columns.
    assert_eq!(run(&[base[0], "mat[0]"]), "0");
    assert_eq!(run(&[base[0], "mat[1]"]), "2");
    assert_eq!(run(&[base[0], "mat[2]"]), "1");
}

#[test]
fn map_and_reduce() {
    assert_eq!(e("map(cos, [0, pi/4, pi/3])"), "[1, 0.7071, 0.5]");
    assert_eq!(e("map(10*x, [0, 1, 500])"), "[0, 10, 5,000]");
    assert_eq!(e("map(2x, 0..3)"), "[0, 2, 4, 6]");
    // The binder is the free variable, never the builtin being called.
    assert_eq!(e("map(cos(n*pi), 0..2)"), "[1, -1, 1]");
    assert_eq!(e("map(10*y + x, x = [1, 2], y = [3, 4])"), "[31, 42]");
    assert_eq!(e("reduce(acc + x, [1, 2, 3])"), "6");
    assert_eq!(e("reduce(g, [1, 2, 3])"), "g(g(1, 2), 3)");
    assert_eq!(e("filter(x > 0, [-2, -1, 0, 1, 2])"), "[1, 2]");
}

#[test]
fn calling_a_value_applies_its_result() {
    // A stored expression called positionally binds the result's
    // leftover variable: Calca's `t5 = taylor(f, ...)`, `t5(0.7)`.
    assert_eq!(run(&["f(x) = x^2", "t = taylor(f, x=0, 2)", "t(3)"]), "9");
    // A name the document defines is a value the body uses, not a
    // slot an argument may fill: the argument reaches `t`, not `gain`.
    assert_eq!(run(&["gain = 3", "g = gain * t", "g(5)"]), "15");
}

#[test]
fn sums_and_products() {
    assert_eq!(e("sum(x*x, x=1..5)"), "55");
    assert_eq!(e("sum([1, 2, 3])"), "6");
    assert_eq!(e("prod(x, 1..3)"), "6");
    assert_eq!(e("prod(x, [1, 2, 3])"), "6");
    assert_eq!(e("prod(x^2, [1, 2, 3])"), "36");
    assert_eq!(run(&["data = [10, 20, 30]", "sum(x, data)"]), "60");
    assert_eq!(run(&["sq(v) = v^2", "sum(sq, v=1..5)"]), "55");
}

#[test]
fn derivatives() {
    assert_eq!(e("der(x^2, x)"), "2 x");
    assert_eq!(e("∂(x^2, x)"), "2 x");
    let model = "fall(t) = 1/2*a*t^2 + v0*t + x0";
    assert_eq!(run(&[model, "der(fall, t)"]), "a*t + v0");
    assert_eq!(run(&[model, "der(fall, a)"]), "0.5 t^2");
    assert_eq!(run(&[model, "der(fall, t, 2)"]), "a");
}

#[test]
fn time_of_day_decomposes_seconds() {
    assert_eq!(e("tod(7980)"), "2 hr + 13 mins");
    assert_eq!(e("tod(7980s)"), "2 hr + 13 mins");
    assert_eq!(e("tod(-7980)"), "21 hr + 47 mins");
    assert_eq!(e("tod(-2 hours)"), "22 hr");
}
