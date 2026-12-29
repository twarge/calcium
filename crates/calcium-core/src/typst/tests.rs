use super::*;

#[test]
fn calculations_become_equations_with_answers_folded_in() {
    let out = to_typst("    x = 2 + 3 => 5\n");
    assert!(out.contains("$ x = 2 + 3 = 5 $"), "got:\n{out}");
}

#[test]
fn symbols_section_renames_and_typesets_as_a_table() {
    let source = "    threshold current = 50 mA\n    operating current = threshold current + 3 mA => 53 mA\n\n## Symbols\n\n    operating current  # I\n    threshold current  # I_\"th\"\n";
    let out = to_typst(source);
    assert!(
        out.contains("I &= I_\"th\" + #qty[3][mA] = #qty[53][mA]"),
        "got:\n{out}"
    );
    assert!(out.contains("== Symbols"), "got:\n{out}");
    assert!(
        out.contains("[$I_\"th\"$], [threshold current]"),
        "got:\n{out}"
    );
    // The mapping lines themselves do not become equations.
    assert!(!out.contains("$ I $"), "got:\n{out}");
}

#[test]
fn units_use_fancy_units_and_unmapped_names_become_text() {
    let out = to_typst("    laser power = 2 mW\n");
    assert!(
        out.contains("$ \"laser power\" = #qty[2][mW] $"),
        "got:\n{out}"
    );
    assert!(
        out.contains("#import \"@preview/fancy-units:0.1.1\": fancy-units-configure, unit, qty"),
        "got:\n{out}"
    );
    assert!(out.contains("per-mode: \"slash\""), "got:\n{out}");
}

#[test]
fn prefixed_units_are_recognized() {
    let out = to_typst("    c = 31.6 pW\n");
    assert!(out.contains("#qty[31.6][pW]"), "got:\n{out}");
}

#[test]
fn per_root_hertz_becomes_a_slash_with_a_decimal_exponent() {
    let out = to_typst("    a = 31.6144 pW/sqrt(Hz)\n    b = 1 nA/sqrt(Hz)\n    c = 1/sqrt(Hz)\n");
    assert!(out.contains("#qty[31.6144][pW / Hz^0.5]"), "got:\n{out}");
    assert!(out.contains("#qty[1][nA / Hz^0.5]"), "got:\n{out}");
    assert!(out.contains("c &= #unit[1 / Hz^0.5]"), "got:\n{out}");
}

#[test]
fn degrees_sit_tight_against_their_number() {
    let out = to_typst("    a = 45°\n");
    assert!(out.contains("a = 45#unit[°]"), "got:\n{out}");
}

#[test]
fn declared_units_join_fancy_units_markup() {
    let out = to_typst(
        "    @unit = burrito\n    burrito length = 1 ft / burrito\n    burrito cost = 8 USD / burrito\n",
    );
    assert!(out.contains("#qty[1][ft / burrito]"), "got:\n{out}");
    assert!(out.contains("#qty[8][USD / burrito]"), "got:\n{out}");
}

#[test]
fn a_declared_unit_reads_as_a_unit_even_when_the_document_defines_it() {
    let out = to_typst("    @unit = firkin\n    firkin = 90 lb\n    load = 2 firkin\n");
    assert!(out.contains("#unit[firkin] &= #qty[90][lb]"), "got:\n{out}");
    assert!(out.contains("\"load\" &= #qty[2][firkin]"), "got:\n{out}");
}

#[test]
fn division_becomes_a_fraction_and_sqrt_survives() {
    let out = to_typst("    y = sqrt(4*a*b)/(2*a)\n");
    assert!(out.contains("y = sqrt(4 a b)/(2 a)"), "got:\n{out}");
}

#[test]
fn scientific_notation_typesets_as_a_power_of_ten() {
    let out = to_typst("    photon = 2.5e-19 J\n");
    assert!(out.contains("#qty[2.5e-19][J]"), "got:\n{out}");
}

#[test]
fn conversions_vanish_from_the_typeset_form() {
    let out = to_typst("    speed = 60 mph in m/s => 26.8224 m/s\n");
    assert!(
        out.contains("\"speed\" = #qty[60][mph] = #qty[26.8224][m / s]"),
        "got:\n{out}"
    );
}

#[test]
fn adjacent_calculations_align_and_separated_ones_do_not() {
    let out = to_typst("    a = 1\n    b = 2\n\n    c = 3\n");
    assert!(out.contains("$ a &= 1 \\\n  b &= 2 $"), "got:\n{out}");
    assert!(out.contains("$ c = 3 $"), "got:\n{out}");
}

#[test]
fn headings_and_prose_translate_and_escape() {
    let source = "# Title\n\nCosts $5 at 50/60 Hz #tagged.\n";
    let out = to_typst(source);
    assert!(out.contains("= Title"), "got:\n{out}");
    assert!(
        out.contains("Costs \\$5 at 50/60 Hz \\#tagged."),
        "got:\n{out}"
    );
}

#[test]
fn functions_keep_their_parameters() {
    let source = "    quiet limit(power, slope) = sqrt(2*power)/slope\n\n## Symbols\n\n    quiet limit  # i_\"max\"\n    power        # P\n    slope        # eta\n";
    let out = to_typst(source);
    assert!(
        out.contains("i_\"max\" (P, eta) = sqrt(2 P)/eta"),
        "got:\n{out}"
    );
}

#[test]
fn a_documents_own_name_outranks_a_prelude_unit() {
    let out = to_typst("    T = 125\n    y = 2*T => 250\n");
    assert!(out.contains("y &= 2 T = 250"), "got:\n{out}");
}

#[test]
fn uncertainties_typeset_with_the_plus_minus_symbol() {
    let out = to_typst("    q = 2 ± 1\n    q + 3 => 5 ± 1\n");
    assert!(out.contains("q + 3 &= 5 plus.minus 1"), "got:\n{out}");
}

#[test]
fn two_sided_uncertainties_typeset_one_side_above_the_other() {
    let out = to_typst("    q = 2 ±[+1, -0.5]\n    q + 3 => 5 ±[+1, -0.5]\n");
    assert!(out.contains("q + 3 &= 5^(+1)_(-0.5)"), "got:\n{out}");
}

#[test]
fn grouped_numbers_stay_whole_in_math_mode() {
    let out = to_typst("    n = 2^10 => 1,024\n");
    assert!(out.contains("= \"1,024\""), "got:\n{out}");
}

#[test]
fn grouped_coefficients_stay_beside_a_unit_call() {
    // fancy-units' number grammar has no group separators, so a grouped
    // coefficient keeps the quoted-number-and-#unit form.
    let out = to_typst("    f = 1500 Hz\n");
    assert!(out.contains("\"1,500\" thin #unit[Hz]"), "got:\n{out}");
}

#[test]
fn a_parenthesized_sum_in_a_fraction_takes_one_pair_of_parens() {
    let out = to_typst("    y = a/(a + b)\n");
    assert!(out.contains("y = a/(a + b)"), "got:\n{out}");
    assert!(!out.contains("(("), "got:\n{out}");
}

#[test]
fn wrapped_prose_with_operators_stays_prose() {
    // A hard-wrapped paragraph line that carries a hyphen or `=` reads as
    // code to the classifier, but must typeset as the prose it is.
    let source = "The transfer is flat, so a ripple δI becomes δP = η·δI. The floor\nunder everything is the shot-noise of the light itself, and that is\nthe requirement.\n";
    let out = to_typst(source);
    assert!(!out.contains("error"), "got:\n{out}");
    assert!(!out.contains("$"), "got:\n{out}");
    // The paragraph flows back together rather than splitting per line.
    assert!(
        out.contains("δP = η·δI. The floor\nunder everything"),
        "got:\n{out}"
    );
}

#[test]
fn unindented_definitions_still_typeset_as_equations() {
    let out = to_typst("T = 125 degC\nye = 2*pi*2.8024 MHz/gauss\n");
    assert!(out.contains("T &= #qty[125][degC]"), "got:\n{out}");
    assert!(
        out.contains("\"ye\" &= (2 pi dot 2.8024 thin #unit[MHz])/#unit[gauss]"),
        "got:\n{out}"
    );
}

#[test]
fn typst_fences_splice_verbatim_with_the_value_dictionary() {
    let source = "    x = 2 mW\n\n```typst\n#calcium.at(\"x\")\n```\n";
    let out = to_typst(source);
    assert!(
        out.contains("#let calcium = (\n  \"x\": $#qty[2][mW]$,\n)"),
        "got:\n{out}"
    );
    // The body splices in bare: no fence markers survive.
    assert!(out.contains("\n\n#calcium.at(\"x\")\n"), "got:\n{out}");
    assert!(!out.contains("```"), "got:\n{out}");
}

#[test]
fn other_fences_typeset_as_code_listings() {
    let source = "A listing:\n\n```python\nprint(1)\n```\n";
    let out = to_typst(source);
    assert!(out.contains("```python\nprint(1)\n```"), "got:\n{out}");
    assert!(!out.contains("#let calcium"), "got:\n{out}");
}

#[test]
fn documents_without_typst_fences_carry_no_dictionary() {
    let out = to_typst("    x = 2\n");
    assert!(!out.contains("#let calcium"), "got:\n{out}");
}

#[test]
fn dictionary_values_keep_a_unit_quantitys_one() {
    let source = "    f = 1 kHz\n\n```typst\n#calcium.at(\"f\")\n```\n";
    let out = to_typst(source);
    assert!(out.contains("\"f\": $#qty[1][kHz]$"), "got:\n{out}");
}

#[test]
fn the_dictionary_holds_final_values_and_skips_functions() {
    let source = "    f(x) = 2 x\n    y = 1\n    y = 3\n\n```typst\n#calcium.at(\"y\")\n```\n";
    let out = to_typst(source);
    assert!(out.contains("\"y\": $3$"), "got:\n{out}");
    assert!(!out.contains("\"f\""), "got:\n{out}");
    // One entry per name, even for the redefined.
    assert_eq!(out.matches("\"y\":").count(), 1, "got:\n{out}");
}

#[test]
fn plots_typeset_as_lilaq_diagrams() {
    let out = to_typst("    plot(sin(t), cos(t), 0..1)\n");
    assert!(
        out.contains("#import \"@preview/lilaq:0.6.0\" as lq"),
        "got:\n{out}"
    );
    assert!(
        out.contains("#align(center, lq.diagram(\n  xlabel: $t$,"),
        "got:\n{out}"
    );
    assert!(out.contains("label: $sin(t)$"), "got:\n{out}");
    assert!(out.contains("label: $cos(t)$"), "got:\n{out}");
    assert!(out.contains("mark: none"), "got:\n{out}");
    // The call itself does not also typeset as an equation.
    assert!(!out.contains("$ \"plot\""), "got:\n{out}");
}

#[test]
fn data_plots_keep_their_markers() {
    let out = to_typst("    plot([3, 1, 4])\n");
    assert!(out.contains("#align(center, lq.diagram("), "got:\n{out}");
    assert!(out.contains("(0, 1, 2)"), "got:\n{out}");
    assert!(out.contains("(3, 1, 4)"), "got:\n{out}");
    assert!(!out.contains("mark: none"), "got:\n{out}");
    assert!(!out.contains("xlabel"), "got:\n{out}");
}

#[test]
fn documents_without_plots_skip_the_lilaq_import() {
    let out = to_typst("    x = 2\n");
    assert!(!out.contains("lilaq"), "got:\n{out}");
}

#[test]
fn an_unplottable_plot_stays_an_equation() {
    let out = to_typst("    plot(\"words\")\n");
    assert!(!out.contains("lq.diagram"), "got:\n{out}");
    assert!(out.contains("\"plot\""), "got:\n{out}");
}

#[test]
fn symbols_sections_are_inert_to_evaluation() {
    // The same document with and without its symbols section computes
    // identically — the section is invisible to the engine.
    let body = "    x = 2\n    x + 1 => 3\n";
    let with = format!("{body}\n## Symbols\n\n    x  # X\n");
    let plain = doc::evaluate(body);
    let spec = doc::evaluate(&with);
    assert_eq!(plain.answers.len(), spec.answers.len());
    assert_eq!(plain.answers[0].text, spec.answers[0].text);
}

#[test]
fn a_table_is_typeset_as_one() {
    let typst = to_typst(
        "t =\n  | size | d_1 (mm) | note |\n  | - | - | - |\n  | M3 | 2 wall | as is |\n  | M4 | | |\n",
    );
    let table = "#figure(
  table(
    columns: 3,
    table.header([size], [d\\_1 (mm)], [note]),
    [M3], [$2 thin \"wall\"$], [$\"as is\"$],
    [M4], [], [],
  ),
  caption: [t],
)";
    assert!(typst.contains(table), "{typst}");
}
