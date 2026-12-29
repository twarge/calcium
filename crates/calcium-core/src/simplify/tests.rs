use super::*;
use crate::parser::parse_expr;

fn s(src: &str) -> String {
    render(&simplify(&parse_expr(src)))
}

#[test]
fn folds_arithmetic() {
    assert_eq!(s("1 + 2 * 3"), "7");
    assert_eq!(s("(1 + 2) * 3"), "9");
    assert_eq!(s("-22/7"), "-3.1429");
    assert_eq!(s("2^32 - 1"), "4,294,967,295");
    assert_eq!(s("2 mod 3"), "2");
    assert_eq!(s("12 mod 3"), "0");
}

#[test]
fn collects_like_terms() {
    assert_eq!(s("10 * (x + 0.5x)"), "15 x");
    assert_eq!(s("x + 2x + 4x"), "7 x");
    assert_eq!(s("2*(3 + x)"), "2 x + 6");
    assert_eq!(s("2(3 + x)"), "2 x + 6");
    assert_eq!(s("x - x"), "0");
}

#[test]
fn keeps_products_of_sums_factored() {
    // `prod(x + a, 1..3)` is documented to stay factored.
    assert_eq!(s("(a + 1)*(a + 2)*(a + 3)"), "(a + 1)*(a + 2)*(a + 3)");
}

#[test]
fn collects_powers_of_the_same_base() {
    assert_eq!(s("x^2 * x^3"), "x^5");
    assert_eq!(s("x * x^-1"), "1");
    assert_eq!(s("(x^2)^3"), "x^6");
    assert_eq!(s("2x/3y"), "0.6667 x/y");
    assert_eq!(s("2*x/3*y"), "0.6667 x*y");
}

#[test]
fn treats_i_as_a_symbol_with_one_rewrite_rule() {
    assert_eq!(s("i*i"), "-1");
    assert_eq!(s("i^2"), "-1");
    assert_eq!(s("i^43"), "-i");
    assert_eq!(s("(1+2i)*i"), "i - 2");
    assert_eq!(s("(5i)^2"), "-25");
    // The `sqrt` spelling is a builtin and is covered in eval; the power
    // form is what reaches the simplifier.
    assert_eq!(s("(-16)^0.5"), "4i");
}

#[test]
fn units_are_just_symbols_that_collect() {
    // The whole unit system rests on this: `weeks` and `days` are ordinary
    // symbols, so unlike terms simply stay apart.
    assert_eq!(s("4 weeks + 2 weeks + 4 weeks"), "10 weeks");
    assert_eq!(s("6 days + 60 days"), "66 days");
    assert_eq!(s("4 weeks + 6 days"), "6 days + 4 weeks");
    assert_eq!(s("(m/s)^2"), "m^2/s^2");
}

#[test]
fn applies_de_morgan() {
    assert_eq!(s("!(a && (b > 0))"), "!a || b <= 0");
    assert_eq!(s("!true"), "false");
}

#[test]
fn evaluates_logic_and_comparison() {
    assert_eq!(s("true && false"), "false");
    assert_eq!(s("1 && 1"), "1");
    assert_eq!(s("1 && 0"), "0");
    assert_eq!(s("2 < 3"), "true");
    assert_eq!(s("3 <= 3"), "true");
    assert_eq!(s("2 == 3"), "false");
}

#[test]
fn evaluates_bitwise_operations_in_the_input_radix() {
    assert_eq!(s("0b0101 | 0b1010"), "0b1111");
    assert_eq!(s("0b0101 & 0b1010"), "0");
    assert_eq!(s("0b0100 | 1"), "0b101");
    assert_eq!(s("0b0100 && 1"), "1");
}

#[test]
fn simplifies_absolute_value() {
    assert_eq!(s("|-4|"), "4");
    assert_eq!(s("|-x|"), "|x|");
    assert_eq!(s("abs(-4)"), "abs(-4)"); // resolved later, in eval
}

#[test]
fn multiplies_matrices() {
    assert_eq!(s("[1, 2, 3] * [1; 2; 3]"), "[14]");
    assert_eq!(s("[1, 2, 3] * 10"), "[10, 20, 30]");
    assert_eq!(s("[1, 6; 3, 8] + [5, 2; 7, 4]"), "[6, 8; 10, 12]");
    assert_eq!(s("[1, 2; 3, 4]^T"), "[1, 3; 2, 4]");
    assert_eq!(s("[1; 2; 3] * [1, 2, 3]"), "[1, 2, 3; 2, 4, 6; 3, 6, 9]");
}

#[test]
fn chooses_branches_of_a_known_condition() {
    assert_eq!(s("if 1 < 2 then 10 else 20"), "10");
    assert_eq!(s("if 3 < 2 then 10 else 20"), "20");
    // An unknown condition keeps both branches.
    assert_eq!(s("if x then 1 else 2"), "if x then 1 else 2");
}

#[test]
fn is_idempotent() {
    for src in [
        "10 * (x + 0.5x)",
        "2x/3y",
        "i^43",
        "4 weeks + 6 days",
        "[1, 2; 3, 4]",
        "(a + 1)*(a + 2)",
        "1/2*a*t^2 + v0*t + x0",
    ] {
        let once = simplify(&parse_expr(src));
        let twice = simplify(&once);
        assert_eq!(render(&once), render(&twice), "not idempotent: {src}");
    }
}
