use super::blocks::classify;
use super::*;

#[test]
fn tokens_classify_a_definition_line() {
    let spans = &tokens("    fuel price = 3.45 $/gallon # per AAA")[0];
    let classes: Vec<TokenClass> = spans.iter().map(|s| s.class).collect();
    assert_eq!(
        classes,
        vec![
            TokenClass::Definition, // fuel
            TokenClass::Definition, // price
            TokenClass::Operator,   // =
            TokenClass::Number,     // 3.45
            TokenClass::Name,       // $
            TokenClass::Operator,   // /
            TokenClass::Name,       // gallon
        ],
        "got {spans:?}"
    );
}

#[test]
fn every_word_of_a_multi_word_call_is_a_function() {
    let spans = &tokens("    plot(trap impedance(offset), 0..1)")[0];
    let classes: Vec<TokenClass> = spans.iter().map(|s| s.class).collect();
    assert_eq!(
        classes,
        vec![
            TokenClass::Function, // plot
            TokenClass::Operator, // (
            TokenClass::Function, // trap
            TokenClass::Function, // impedance
            TokenClass::Operator, // (
            TokenClass::Name,     // offset
            TokenClass::Operator, // )
            TokenClass::Operator, // ,
            TokenClass::Number,   // 0
            TokenClass::Operator, // ..
            TokenClass::Number,   // 1
            TokenClass::Operator, // )
        ],
        "got {spans:?}"
    );
}

#[test]
fn tokens_stop_at_the_arrow_and_skip_prose() {
    let spans = tokens("A sentence.\n    sqrt(9) in cm => 3 cm");
    assert!(spans[0].is_empty(), "prose takes no code colours");
    let classes: Vec<TokenClass> = spans[1].iter().map(|s| s.class).collect();
    assert_eq!(
        classes,
        vec![
            TokenClass::Function, // sqrt
            TokenClass::Operator, // (
            TokenClass::Number,   // 9
            TokenClass::Operator, // )
            TokenClass::Keyword,  // in
            TokenClass::Name,     // cm
            TokenClass::Operator, // =>
        ],
        "got {:?}",
        spans[1]
    );
}

#[test]
fn completions_carry_current_values() {
    let source = "    speed = 30 mph\n    distance = 60 miles\n";
    let all = completions(source, 2, "");
    let speed = all.iter().find(|c| c.name == "speed").expect("speed");
    assert!(speed.from_document);
    assert_eq!(speed.value, "30 mph");
    // Document names come before any prelude name.
    assert!(all[0].from_document && all[1].from_document);
    // Prelude names are offered too.
    assert!(all.iter().any(|c| c.name == "gallon" && !c.from_document));
}

#[test]
fn prelude_completions_carry_their_definitions_as_values() {
    let pi = completions("", 0, "pi");
    let pi = pi.iter().find(|c| c.name == "pi").expect("pi");
    assert!(!pi.value.is_empty(), "pi should show its value");
    let gallon = completions("", 0, "gallon");
    let gallon = gallon.iter().find(|c| c.name == "gallon").expect("gallon");
    assert!(!gallon.value.is_empty(), "gallon should show its meaning");
}

#[test]
fn completions_match_inner_words_and_respect_position() {
    let source = "    fuel price = 3.45\n\n    x = 1\n";
    // `pr` matches the second word of `fuel price`.
    let hits = completions(source, 3, "pr");
    assert!(hits.iter().any(|c| c.name == "fuel price"));
    // At line 0 nothing from the document is defined yet.
    assert!(
        completions(source, 0, "fu")
            .iter()
            .all(|c| !c.from_document)
    );
}

#[test]
fn classifies_prose_and_code() {
    assert_eq!(
        classify("Welcome to Calca - the text editor."),
        BlockKind::Prose
    );
    assert_eq!(classify("# Introduction"), BlockKind::Heading);
    assert_eq!(classify("    2 + 2           => 4"), BlockKind::Code);
    assert_eq!(classify("1 + 2 * 3   => 7"), BlockKind::Code);
    assert_eq!(classify("* [Finance][]"), BlockKind::Prose);
    assert_eq!(classify("[markdown]: http://example.com"), BlockKind::Prose);
}

#[test]
fn an_indented_hash_line_is_a_comment_not_a_heading() {
    // What Toggle Comment produces for a whole statement: code, with the
    // comment starting at the `#`, and no heading anywhere in sight.
    assert_eq!(classify("    # fuel price = 3.45"), BlockKind::Code);
    let info = line_info("    # fuel price = 3.45");
    assert_eq!(info[0].kind, BlockKind::Code);
    assert_eq!(info[0].comment, Some(4));
    assert_eq!(info[0].heading_level, None);
}

#[test]
fn a_unit_quantity_of_one_keeps_its_digit() {
    let document = evaluate("    x = 1 kHz\n    x =>\n    y = 2 kHz\n    y =>\n");
    assert_eq!(document.answers[0].text, "1 kHz");
    assert_eq!(document.answers[1].text, "2 kHz");
    // Mixed exponents too: the 1 sits against the numerator.
    let document = evaluate("    n = 1 nA/sqrt(Hz)\n    n =>\n");
    assert_eq!(document.answers[0].text, "1 nA/sqrt(Hz)");
}

#[test]
fn conversions_do_not_double_their_one() {
    let document = evaluate("    1 J in N*m =>\n    1 N in kg*m/s^2 =>\n");
    assert_eq!(document.answers[0].text, "1 N*m");
    assert_eq!(document.answers[1].text, "1 kg*m/s^2");
}

#[test]
fn fences_read_raw_and_span_blank_lines() {
    let source = "```typst\n#import \"@preview/zap:0.6.0\"\n\nx = 1\n```\nAfter.\n";
    let blocks = split_blocks(source);
    assert_eq!(blocks[0].kind, BlockKind::Raw);
    assert_eq!(blocks[0].lines.len(), 5);
    assert_eq!(blocks[1].kind, BlockKind::Prose);
    assert_eq!(line_kinds(source)[..5], [BlockKind::Raw; 5]);
    // Nothing in a fence evaluates: no answers, no definitions.
    assert!(evaluate(source).answers.is_empty());
}

#[test]
fn an_unclosed_fence_runs_to_the_end_of_the_document() {
    let blocks = split_blocks("```typst\nx = 1 => 1\n");
    assert_eq!(blocks.len(), 1);
    assert_eq!(blocks[0].kind, BlockKind::Raw);
    assert!(evaluate("```typst\nx = 1 => 1\n").answers.is_empty());
}

#[test]
fn a_longer_fence_holds_until_its_own_length_closes_it() {
    let blocks = split_blocks("````typst\n```\nstill inside\n````\nOut.\n");
    assert_eq!(blocks[0].kind, BlockKind::Raw);
    assert_eq!(blocks[0].lines.len(), 4);
    assert_eq!(blocks[1].kind, BlockKind::Prose);
}

#[test]
fn strip_answers_leaves_fence_arrows_alone() {
    // Typst writes lambdas with `=>`; stripping one would eat its body.
    let source = "```typst\n#let f = (x) => x + 1\n```\n    2 + 2 => 4\n";
    let stripped = strip_answers(source);
    assert!(stripped.contains("(x) => x + 1"), "got:\n{stripped}");
    assert!(stripped.contains("2 + 2 =>\n"), "got:\n{stripped}");
}

#[test]
fn joins_indented_continuations_into_one_block() {
    let source = "    job total = callout +\n      (parts + labour) * hours\n\n    hours = 6";
    let blocks = split_blocks(source);
    assert_eq!(blocks.len(), 2);
    assert_eq!(blocks[0].lines.len(), 2);
    assert_eq!(blocks[1].lines.len(), 1);
}

#[test]
fn evaluates_a_document_and_writes_answers_back() {
    let source = "    x = 2\n    x + 3 => stale";
    let output = rewrite(source);
    assert!(output.ends_with("=> 5"), "got {output:?}");
}

#[test]
fn summing_definitions_accumulate_the_block_below() {
    let source = "\
expenses +=

  rent  = 750
  utils = 200

expenses => 0";
    let document = evaluate(source);
    assert_eq!(document.answers.last().unwrap().text, "950");
}

#[test]
fn strips_and_restores_answers() {
    let source = "    x = 2\n    x + 3 => 5\nProse mentioning `=>` stays put.";
    let stripped = strip_answers(source);
    assert_eq!(
        stripped,
        "    x = 2\n    x + 3 =>\nProse mentioning `=>` stays put."
    );
    // Round trip: stripping then rewriting reproduces the answers.
    assert_eq!(rewrite(&stripped), source);
}

#[test]
fn stripping_is_idempotent_and_keeps_trailing_newline() {
    let source = "    1 + 1 => 2\n";
    let once = strip_answers(source);
    assert_eq!(once, "    1 + 1 =>\n");
    assert_eq!(strip_answers(&once), once);
}

#[test]
fn an_autocomplete_request_is_code_despite_its_question_mark() {
    let info = line_info("speed of light = #?");
    assert_eq!(info[0].kind, BlockKind::Code);
    assert_eq!(info[0].query, Some(17));
}

#[test]
fn redefinitions_are_marked_where_they_happen() {
    let source = [
        "    price = 3",    // fresh: unmarked
        "    price = 4",    // redefines the document's own name
        "    T = 125 degC", // shadows the tesla
        "    fresh = T",    // uses, does not define: unmarked
    ]
    .join("\n");
    let info = line_info(&source);
    assert_eq!(info[0].redefines, None);
    assert_eq!(info[1].redefines, Some((4, 5)));
    assert_eq!(info[2].redefines, Some((4, 1)));
    assert_eq!(info[3].redefines, None);
}

#[test]
fn overwriting_a_built_in_unit_is_marked_with_any_prefix() {
    for name in ["m", "s", "km", "kPa", "ms", "GB", "kilometers", "µm", "pi"] {
        let info = line_info(&format!("    {name} = 3"));
        assert_eq!(
            info[0].redefines,
            Some((4, name.encode_utf16().count())),
            "{name}"
        );
        assert!(info[0].overwrites.is_some(), "{name}");
    }
    // Not units, however they begin.
    for name in ["mass", "kapples", "peg", "speed", "cost"] {
        assert_eq!(
            line_info(&format!("    {name} = 3"))[0].redefines,
            None,
            "{name}"
        );
    }
}

#[test]
fn an_overwritten_unit_is_named_in_full() {
    let env = Env::with_prelude();
    for (name, word) in [
        ("m", "meter"),
        ("s", "second"),
        ("T", "tesla"),
        ("ft", "foot"),
        ("feet", "foot"),
        ("lb", "pound"),
        ("hr", "hour"),
        ("hp", "horsepower"),
        ("degC", "celsius"),
        ("metres", "meter"),
        ("gamma", "nanotesla"),
        ("km", "kilometer"),
        ("kilometers", "kilometer"),
        ("kPa", "kilopascal"),
        ("µm", "micrometer"),
        ("kΩ", "kiloohm"),
        ("pin", "picoinch"),
        ("h", "planck constant"),
    ] {
        assert_eq!(env.spelled_out(name).as_deref(), Some(word), "{name}");
    }
    // Words already, or with no other word in the prelude.
    for name in [
        "meter",
        "ohm",
        "inch",
        "hour",
        "kilometer",
        "mph",
        "pi",
        "kg",
        "mass",
    ] {
        assert_eq!(env.spelled_out(name), None, "{name}");
    }

    // Only the line that takes the unit away says so.
    let info = line_info("    m = 2 kg\n    m = 3 kg\n    e = 1\n    span = 2 m");
    assert_eq!(
        info[0].overwrites.as_deref(),
        Some("“m” no longer means meter below this line")
    );
    assert!(info[1].redefines.is_some() && info[1].overwrites.is_none());
    assert_eq!(
        info[2].overwrites.as_deref(),
        Some("“e” no longer has its built-in value below this line")
    );
    assert_eq!(
        info[3].overwrites.as_deref(),
        Some("“span” is no longer the built-in unit below this line")
    );
}

#[test]
fn comments_are_found_on_calculations_only() {
    let source = [
        "    I = 3/2 # nuclear spin",
        "# A heading",
        "Prose with # in it.",
    ]
    .join("\n");
    let info = line_info(&source);
    assert_eq!(info[0].comment, Some(12));
    assert_eq!(info[1].kind, BlockKind::Heading);
    assert_eq!(info[1].comment, None);
    assert_eq!(info[2].kind, BlockKind::Prose);
    assert_eq!(info[2].comment, None);
}

#[test]
fn line_kinds_agree_with_how_lines_are_evaluated() {
    let source = [
        "# A heading",                // heading
        "",                           // blank
        "T = 125 degC",               // code: unindented, but assigns
        "ye = 2*pi*2.8024 MHz/gauss", // code
        "This is a sentence.",        // prose: ends with a full stop
        "    indented = 1",           // code by indentation
        "* a list item",              // prose
    ]
    .join("\n");
    assert_eq!(
        line_kinds(&source),
        vec![
            BlockKind::Heading,
            BlockKind::Prose,
            BlockKind::Code,
            BlockKind::Code,
            BlockKind::Prose,
            BlockKind::Code,
            BlockKind::Prose,
        ]
    );
}

#[test]
fn continuation_lines_name_their_block_start() {
    let source = [
        "    monthly payment",                    // block start
        "      = rate/(1 - (1 + rate)^(-n)) * f", // continuation
        "      => 1",                             // continuation
        "    x = 2",                              // its own block
    ]
    .join("\n");
    let starts: Vec<_> = line_info(&source).iter().map(|l| l.block_start).collect();
    assert_eq!(starts, vec![None, Some(0), Some(0), None]);
}

#[test]
fn a_stale_answer_cannot_break_its_own_line() {
    // Whatever is sitting after the `=>` is the previous answer, possibly
    // mid-edit. It must never be reported as the calculation's error.
    for source in ["    1+2=> 3'", "    1+2=> 3`x", "    1+2=> \"oops"] {
        let answers = evaluate(source).answers;
        assert_eq!(answers.len(), 1, "no answer for {source:?}");
        assert_eq!(answers[0].text, "3", "wrong answer for {source:?}");
        assert!(!answers[0].is_error, "flagged an error for {source:?}");
    }
}

#[test]
fn a_broken_line_still_answers_when_an_arrow_was_asked_for() {
    // Neither of these can be computed — one fails to tokenize, the other
    // to parse — but both asked for an answer, and silence would leave the
    // author with no idea why nothing happened.
    for source in ["    3 + . =>", "    1 + 2 * =>", "    5 m in kg =>"] {
        let answers = evaluate(source).answers;
        assert_eq!(answers.len(), 1, "no answer for {source:?}");
        assert!(answers[0].is_error, "not flagged as an error: {source:?}");
        assert!(!answers[0].text.is_empty(), "empty message for {source:?}");
    }
}

#[test]
fn sigfigs_directive_reads_decimal_points_as_precision() {
    let source = "    @sigfigs\n    2.0 * 3.11 => 0\n    2. * 3.11 => 0\n    1.5 + 2.50 => 0\n    2 * 3.11 => 0";
    let texts: Vec<String> = evaluate(source)
        .answers
        .iter()
        .map(|a| a.text.clone())
        .collect();
    // Two sig figs, one, tenths from the coarser addend — and an exact
    // integer imposes no limit at all.
    assert_eq!(texts, vec!["6.2", "6", "4.0", "6.22"]);
}

#[test]
fn sigfigs_defaults_off_and_the_directive_can_revoke_it() {
    let plain = evaluate("    2.0 * 3.11 => 0");
    assert_eq!(plain.answers[0].text, "6.22");
    let revoked = evaluate("    @sigfigs\n    @sigfigs = off\n    2.0 * 3.11 => 0");
    assert_eq!(revoked.answers[0].text, "6.22");
}

#[test]
fn explicit_uncertainty_survives_sigfigs_mode() {
    let document = evaluate("    @sigfigs\n    (2 ± 0.5) * 3.11 => 0");
    assert_eq!(document.answers[0].text, "6.2 ± 1.6");
}

#[test]
fn precision_directive_changes_output() {
    let source = "    @precision = 8\n    pi => 0";
    let document = evaluate(source);
    assert_eq!(document.answers[0].text, "3.14159265");
}

#[test]
fn grouping_directive_changes_output() {
    let source = "    @group = false\n    1234567890 => 0";
    let document = evaluate(source);
    assert_eq!(document.answers[0].text, "1234567890");
}

#[test]
fn unit_directive_declares_a_base_unit() {
    // A declared unit renders like a prelude one: a bare answer keeps
    // its coefficient of one instead of looking like a stray symbol.
    let document = evaluate("    @unit = burrito\n    burrito => 0");
    assert_eq!(document.answers[0].text, "1 burrito");
}

#[test]
fn a_declared_unit_with_a_body_converts_but_stays_symbolic() {
    // `firkin` is deliberately a prelude name (9 imperial gallons):
    // declaring it reclaims the name, so the redefinition stays a unit
    // instead of shadowing as a plain variable.
    let source =
        "    @unit = firkin\n    firkin = 90 lb\n    2 firkin => 0\n    2 firkin in kg => 0";
    let texts: Vec<String> = evaluate(source)
        .answers
        .iter()
        .map(|a| a.text.clone())
        .collect();
    assert_eq!(texts, vec!["2 firkin", "81.6466 kg"]);
}

#[test]
fn declaring_after_defining_upgrades_the_definition() {
    let source =
        "    firkin = 90 lb\n    @unit = firkin\n    2 firkin => 0\n    2 firkin in kg => 0";
    let texts: Vec<String> = evaluate(source)
        .answers
        .iter()
        .map(|a| a.text.clone())
        .collect();
    assert_eq!(texts, vec!["2 firkin", "81.6466 kg"]);
}

#[test]
fn one_unit_directive_declares_a_product_of_names() {
    let document = evaluate("    @unit = burrito * taco\n    taco => 0");
    assert_eq!(document.answers[0].text, "1 taco");
}
#[test]
fn an_arrow_inside_a_string_is_not_the_arrow() {
    let once = rewrite("    s = \"a => b\" =>");
    assert_eq!(once, "    s = \"a => b\" => \"a => b\"");
    assert_eq!(rewrite(&once), once);
    assert_eq!(strip_answers(&once), "    s = \"a => b\" =>");
}

#[test]
fn each_statement_on_a_line_keeps_its_own_answer() {
    let once = rewrite("    1+1 => ; 2+2 =>");
    assert_eq!(once, "    1+1 => 2; 2+2 => 4");
    assert_eq!(rewrite(&once), once);
    assert_eq!(
        rewrite("    a = 3; b = a*2 => 7; c = b + 1 =>"),
        "    a = 3; b = a*2 => 6; c = b + 1 => 7"
    );
    assert_eq!(strip_answers(&once), "    1+1 =>; 2+2 =>");
}

#[test]
fn a_comment_after_an_answer_survives() {
    assert_eq!(rewrite("    2+2 => 5 # note"), "    2+2 => 4 # note");
    assert_eq!(rewrite("    2+2 => # note"), "    2+2 => 4 # note");
    assert_eq!(strip_answers("    2+2 => 4 # note"), "    2+2 => # note");
}

#[test]
fn the_unicode_arrow_is_answered_too() {
    assert_eq!(rewrite("    3+3 ⇒ 7"), "    3+3 ⇒ 6");
    assert_eq!(rewrite("3+3 ⇒"), "3+3 ⇒ 6");
}

#[test]
fn answer_spans_count_utf16_and_follow_continuation_lines() {
    let answers = evaluate("    \"🚀\" => old\n    x = 1\n      + 2 =>   \n").answers;
    // `    "🚀" =>` is 4 + 1 + 2 + 1 + 1 + 2 = 11 UTF-16 units.
    assert_eq!((answers[0].line, answers[0].span_utf16), (0, (11, 15)));
    // The arrow is on the continuation line; trailing blanks belong to
    // the answer.
    assert_eq!((answers[1].line, answers[1].span), (2, (12, 15)));
}

/// The answer text of a one-line document.
fn answer(line: &str) -> String {
    evaluate(&format!("    {line} =>")).answers[0].text.clone()
}

/// Runs on a main-thread-sized stack. Evaluation recurses to its depth
/// cap by design, and unoptimised frames at that depth outgrow the
/// 2 MiB a test thread gets; optimised, as the apps build the engine,
/// the same documents fit a 512 KiB thread.
fn on_a_full_stack<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::Builder::new()
        .stack_size(16 << 20)
        .spawn(work)
        .unwrap()
        .join()
        .unwrap()
}

#[test]
fn min_is_the_minute_and_still_the_function() {
    assert_eq!(answer("90 km / (45 min) in km/hr"), "120 km/hr");
    assert_eq!(answer("2 hr in min"), "120 min");
    assert_eq!(answer("min(3, 4)"), "3");
    assert_eq!(answer("min([5, 2, 9])"), "2");
}

#[test]
fn min_and_max_compare_quantities_across_units() {
    assert_eq!(answer("min(2 min, 90 s)"), "90 s");
    assert_eq!(answer("max(2 min, 90 s)"), "2 min");
    assert_eq!(answer("max(1 km, 500 m, 2 mi)"), "2 mi");
    assert_eq!(answer("min([3 ft, 1 m, 30 in])"), "30 in");
    assert_eq!(answer("max(-2 kg, -3 kg)"), "-2 kg");
    assert_eq!(answer("max(60 mph, 100 km/hr)"), "100 km/hr");
    // Nothing to compare: different dimensions, or an unknown.
    assert_eq!(answer("min(2 m, 3 s)"), "min(2 m, 3 s)");
    assert_eq!(answer("min(2 x, 3 x)"), "min(2 x, 3 x)");
    // And an uncomparable call is left standing even where the
    // document gives the solver something to say about `min`.
    let answers = evaluate("    t = 5 min\n    min(t, 200 s) =>\n    min(3, 2 m) =>").answers;
    assert_eq!(answers[0].text, "200 s");
    assert_eq!(answers[1].text, "min(3, 2 m)");
}

#[test]
fn unbounded_numeric_work_is_refused_not_attempted() {
    assert!(answer("choose(10^9, 5*10^8)").contains("too large"));
    assert_eq!(answer("choose(52, 5)"), "2,598,960");
    assert_eq!(answer("(9^4096)^4096"), "Infinity");
    assert_eq!(answer("sum(x, x = 1..10^10)"), "sum(x, x = 1..10^10)");
    assert_eq!(answer("sum(x, x = 1..1000)"), "500,500");
    assert!(answer("der(x^2, x, 10^10)").contains("order above"));
    assert!(answer("taylor(sin(x), x=0, 10^8)").contains("order above"));
}

#[test]
fn a_runaway_plot_stops_after_a_few_dry_samples() {
    let started = std::time::Instant::now();
    on_a_full_stack(|| {
        evaluate(
            "    fib(n) = if nn < 2 then n else fib(n - 1) + fib(n - 2)\n    plot(fib(x), x = 0..30)\n",
        )
    });
    // 256 full tanks took minutes; a handful takes well under this
    // even unoptimised.
    assert!(started.elapsed() < std::time::Duration::from_secs(60));
}

#[test]
fn long_chains_are_an_error_not_a_stack_overflow() {
    for op in [" mod 5", " | 1", " & 1", " || a", " && a", " in m", "[0]"] {
        let text = answer(&format!("1{}", op.repeat(20_000)));
        assert_eq!(text, "nested too deeply", "{op}");
    }
    assert!(answer("reduce(g, 1..20000)").contains("too many items"));
    assert_eq!(answer("reduce(g, [1, 2, 3])"), "g(g(1, 2), 3)");
    assert_eq!(answer("7 mod 5 mod 3"), "2");
}

#[test]
fn a_definition_chain_past_the_depth_cap_is_an_error() {
    let mut source = String::from("    b0 = 100\n");
    for i in 1..=300 {
        source.push_str(&format!("    b{i} = b{} + {i}\n", i - 1));
    }
    source.push_str("    b300 =>\n    b100 =>\n");
    let answers = on_a_full_stack(move || evaluate(&source).answers);
    assert!(answers[0].is_error, "{}", answers[0].text);
    assert_eq!(answers[1].text, "5,150");
}

#[test]
fn large_numeric_determinants_are_exact() {
    // Independently, by exact Fraction elimination in Python.
    let m = "[7, -3, 2, 0, 1, 4, -2, 5; 1, 6, -4, 3, 0, 2, 8, -1; -5, 2, 9, 1, 3, -6, 0, 4; \
             2, 0, 1, -8, 5, 3, 7, -2; 4, -1, 0, 6, -9, 1, 2, 3; 0, 5, -7, 2, 4, 8, -3, 1; \
             3, 8, 6, -4, 2, 0, 5, -7; -2, 4, 3, 5, -1, 7, 1, 6]";
    assert_eq!(answer(&format!("|{m}|")), "14,504,256");
    assert_eq!(answer("|[a, b; c, d]|"), "a*d - b*c");
    assert_eq!(answer("|[1 m, 2 m; 3 m, 4 m]|"), "-2 m^2");
}

#[test]
fn exact_numbers_beyond_f64_still_print() {
    assert_eq!(answer("10^400"), "1e400");
    assert_eq!(answer("1/10^400"), "1e-400");
    assert_eq!(answer("-10^400 / 3"), "-3.3333e399");
    assert_eq!(answer("1e99999999999999999999"), "Infinity");
    assert_eq!(answer("1.5e-9223372036854775807"), "0");
}

#[test]
fn a_comment_ends_at_its_own_line_of_a_continued_statement() {
    assert_eq!(
        rewrite("    y = 1 # one\n      + 2\n    y =>"),
        "    y = 1 # one\n      + 2\n    y => 3"
    );
    assert_eq!(
        rewrite("    w = 4 # c\n      * 2 => 1 # d"),
        "    w = 4 # c\n      * 2 => 8 # d"
    );
}

#[test]
fn stripping_sees_through_whatever_answers_are_written() {
    // What an editor's "unsaved changes" test rests on: the stripped
    // text is the same before and after answers are spliced in.
    let source = "# Title\n\nSome prose about `=>` here.\n\n    a = 3; b = a*2 => ; c = b + 1 =>\n    s = \"x => y\" => stale # note\n    m = [1, 2; 3, 4] =>   \n    |m| ⇒\n    total = a\n      + b => 0\n";
    // `rewrite` stands in for the splice; it alone drops the final
    // newline, which is put back for the comparison.
    let spliced = |text: &str| rewrite(text) + "\n";
    let bare = strip_answers(source);
    assert_eq!(strip_answers(&spliced(source)), bare);
    assert_eq!(strip_answers(&spliced(&bare)), bare);
    assert_eq!(strip_answers(&bare), bare);
}
