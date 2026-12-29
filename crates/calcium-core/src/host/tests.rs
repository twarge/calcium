use super::*;

fn fit() -> Workspace {
    let mut workspace = Workspace::new(&[]);
    workspace
        .read("peg diameter = 5 mm\nclearance = 0.1 mm\nhole diameter = peg diameter + 2 clearance =>\n", None)
        .unwrap();
    workspace
}

#[test]
fn a_scope_inside_another_overrides_it_and_what_follows_from_it() {
    let mut workspace = fit();
    let part = workspace
        .read("peg diameter = 8 mm\nhole diameter =>\n", Some(0))
        .unwrap();
    let report = workspace.report(part).unwrap();
    assert_eq!(report.names[0].shadows, Some(Shadow::Outer));
    assert_eq!(report.answers[0].text, "8.2 mm");
    assert_eq!(
        report.inherited,
        vec![
            Inherited {
                name: "clearance".into(),
                value: "0.1 mm".into()
            },
            Inherited {
                name: "hole diameter".into(),
                value: "8.2 mm".into()
            },
        ]
    );
    let numbers: Vec<_> = [0, part]
        .iter()
        .map(|&scope| {
            workspace.calculations(scope, &[("hole diameter", "mm")])[0]
                .value
                .clone()
        })
        .collect();
    assert_eq!(numbers, vec![Ok(5.2), Ok(8.2)]);
    assert_eq!(
        workspace.read("x = 1", Some(7)).unwrap_err(),
        "A scope's parent comes before it."
    );
}

#[test]
fn a_calculation_carries_what_its_values_may_be_out_by() {
    let mut workspace = Workspace::new(&[]);
    workspace
        .read(
            "wall = 5 ± 0.1 mm\nbore = 0.25 ±[+0.001, -0.0] in\ngap = 2 mm\nrod = 254 mm ± 1 mm\n",
            None,
        )
        .unwrap();
    let asks = [
        ("wall", "mm"),
        ("2 wall + gap", "mm"),
        ("bore", "mm"),
        ("20 mm - bore", "mm"),
        ("gap", "mm"),
        ("wall - wall", "mm"),
        ("3 ±[+0.5, -0.25]", ""),
        ("3 ±[+0.5, +0.25]", ""),
        ("rod in inch", "mm"),
    ];
    let said = workspace.calculations(0, &asks);
    let near = |place: usize, value: f64, uncertainty: Option<(f64, f64)>| {
        let close = |a: f64, b: f64| (a - b).abs() < 1e-9;
        assert!(
            close(*said[place].value.as_ref().unwrap(), value),
            "{}: {:?}",
            asks[place].0,
            said[place].value
        );
        match (said[place].uncertainty, uncertainty) {
            (Some(is), Some(wanted)) => assert!(
                close(is.0, wanted.0) && close(is.1, wanted.1),
                "{}: {is:?}",
                asks[place].0
            ),
            (is, wanted) => assert_eq!(is, wanted, "{}", asks[place].0),
        }
    };
    near(0, 5.0, Some((0.1, 0.1)));
    near(1, 12.0, Some((0.2, 0.2)));
    // In the unit asked for, each side its own; and the centre is the
    // number, not the answer rounded to what it may be out by.
    near(2, 6.35, Some((0.0254, 0.0)));
    near(3, 13.65, Some((0.0, 0.0254)));
    near(4, 2.0, None);
    near(5, 0.0, None);
    near(6, 3.0, Some((0.5, 0.25)));
    near(8, 254.0, Some((1.0, 1.0)));
    assert_eq!(
        workspace.written_out(0, "rod in inch"),
        Ok("(10 ± 0.039) inch".into())
    );
    assert!(
        said[7]
            .value
            .as_ref()
            .unwrap_err()
            .starts_with("an uncertainty is one size")
    );
}

#[test]
fn what_a_symbolic_calculator_lets_pass_is_caught() {
    let mut workspace = Workspace::new(&[]);
    let text = "a = b + 1 mm\nb = a + 1 mm\nwide = peg diamter * 2\nm = 3\nplug in depth = 4 mm\nhole in inch =>\n";
    workspace.read(text, None).unwrap();
    let report = workspace.report(0).unwrap();
    let named = |name: &str| report.names.iter().find(|n| n.name == name).unwrap();
    assert!(
        named("a")
            .error
            .as_deref()
            .unwrap()
            .ends_with("is worked out from itself.")
    );
    assert_eq!(
        named("wide").error.as_deref(),
        Some("There is no value named peg diamter.")
    );
    assert_eq!(named("m").shadows, Some(Shadow::Builtin));
    // `plug in depth` defines nothing; `hole in inch =>` asks for a conversion.
    assert_eq!(
        report.problems.iter().map(|p| p.line).collect::<Vec<_>>(),
        vec![4]
    );
    let asked = workspace.calculations(
        0,
        &[
            ("peg diamter", "mm"),
            ("peg diameter = 6 mm", "mm"),
            ("1/0", ""),
        ],
    );
    assert_eq!(
        asked[0].value,
        Err("There is no value named peg diamter.".into())
    );
    assert!(
        asked[1]
            .value
            .as_ref()
            .unwrap_err()
            .starts_with("that would define peg diameter")
    );
    assert!(asked[2].value.is_err());
}

#[test]
fn supplied_names_are_read_and_said_where_they_are_reached() {
    let supplied = [
        Supplied {
            names: vec!["volume of Peg".into()],
            value: Ok("1963.5 mm^3".into()),
        },
        Supplied {
            names: vec!["height of Plug in".into(), "height of PlugIn".into()],
            value: Ok("25 mm".into()),
        },
        Supplied {
            names: vec!["mass of Plate".into()],
            value: Err("Plate has no material.".into()),
        },
        Supplied {
            names: vec!["mm".into()],
            value: Ok("1 mm".into()),
        },
    ];
    let mut workspace = Workspace::new(&supplied);
    let names: Vec<&str> = workspace
        .supplied()
        .iter()
        .map(|s| s.name.as_str())
        .collect();
    assert_eq!(
        names,
        ["volume of Peg", "height of PlugIn", "mass of Plate"]
    );
    assert_eq!(workspace.supplied()[0].value, Ok("1,963.5 mm^3".into()));
    workspace
        .read(
            "tall = 2 height of PlugIn\nheavy = mass of Plate + 1 g\nwall = 2 mm\n",
            None,
        )
        .unwrap();
    workspace.read("volume of Peg = 7 mm^3\n", Some(0)).unwrap();
    let report = workspace.report(0).unwrap();
    assert_eq!(report.names[0].value, "50 mm");
    assert_eq!(report.names[0].uses, vec!["height of PlugIn".to_string()]);
    assert_eq!(
        report.names[1].error.as_deref(),
        Some("Plate has no material.")
    );
    assert!(report.inherited.is_empty());
    let asked = workspace.calculations(0, &[("tall + wall", "mm"), ("wall", "mm")]);
    assert_eq!(asked[0].value, Ok(52.0));
    assert_eq!(asked[0].supplied.as_deref(), Some("height of PlugIn"));
    assert_eq!(asked[1].supplied, None);
    // A scope that says the name for itself has a value of its own.
    assert_eq!(
        workspace.report(1).unwrap().names[0].shadows,
        Some(Shadow::Supplied)
    );
    assert_eq!(
        workspace.calculations(1, &[("volume of Peg / 1 mm^2", "mm")])[0].supplied,
        None
    );
    assert_eq!(
        workspace.written_out(0, "volume of Peg in cm^3"),
        Ok("1.9635 cm^3".into())
    );
    assert_eq!(
        workspace.written_out(0, "mass of Plate"),
        Err("Plate has no material.".into())
    );
}

#[test]
fn a_scope_is_rewritten_with_its_own_answers() {
    let mut workspace = fit();
    workspace
        .read(
            "peg diameter = 8 mm\nhole diameter => 5.2 mm\r\npeg diameter * 2 =>\n",
            Some(0),
        )
        .unwrap();
    assert_eq!(
        workspace.rewrite(1).unwrap(),
        "peg diameter = 8 mm\nhole diameter => 8.2 mm\r\npeg diameter * 2 => 16 mm\n"
    );
    assert_eq!(
        workspace.rewrite(0).unwrap(),
        "peg diameter = 5 mm\nclearance = 0.1 mm\nhole diameter = peg diameter + 2 clearance => 5.2 mm\n"
    );
}

#[test]
fn completions_know_the_names_around_a_scope() {
    let mut workspace = Workspace::new(&[Supplied {
        names: vec!["volume of Peg".into()],
        value: Ok("2 mm^3".into()),
    }]);
    workspace
        .read("peg diameter = 5 mm\nclearance = 0.1 mm\n", None)
        .unwrap();
    workspace
        .read("pin = 2 mm\npeg length = 3 pin\n", Some(0))
        .unwrap();
    let offered = |line: usize, prefix: &str| -> Vec<(String, String)> {
        workspace
            .completions(1, line, prefix)
            .into_iter()
            .filter(|c| c.from_document)
            .map(|c| (c.name, c.value))
            .collect()
    };
    assert_eq!(
        offered(1, "p"),
        vec![
            ("pin".into(), "2 mm".into()),
            ("peg diameter".into(), "5 mm".into()),
            ("volume of Peg".into(), "2 mm^3".into())
        ]
    );
    assert_eq!(
        offered(2, "len"),
        vec![("peg length".into(), "6 mm".into())]
    );
    assert!(
        workspace
            .completions(1, 2, "inc")
            .iter()
            .any(|c| c.name == "inch" && !c.from_document)
    );
}

#[test]
fn the_name_at_a_place_is_the_whole_name() {
    let line = "hole diameter = 2 peg diameter + sqrt(clearance) => 5.2 mm # of the hole";
    assert_eq!(name_at(line, 0).as_deref(), Some("hole diameter"));
    assert_eq!(name_at(line, 7).as_deref(), Some("hole diameter"));
    assert_eq!(name_at(line, 13).as_deref(), Some("hole diameter"));
    assert_eq!(name_at(line, 22).as_deref(), Some("peg diameter"));
    assert_eq!(name_at(line, 16), None);
    assert_eq!(name_at(line, 34), None, "sqrt is a function");
    assert_eq!(name_at(line, 40).as_deref(), Some("clearance"));
    assert_eq!(name_at(line, 55), None, "the answer");
    assert_eq!(name_at(line, 66), None, "the comment");
    assert_eq!(name_at("⌀ size = 2 mm", 3).as_deref(), Some("size"));
    assert_eq!(name_at("hole in inch =>", 2).as_deref(), Some("hole"));
}

#[test]
fn a_name_is_changed_in_documents_and_calculations_alike() {
    let text = "# The peg diameter is what it is\npeg diameter = 5 mm\nbig peg diameter = 9 mm\nhole = peg diameter + 2 clearance => 5.2 mm\nnote = \"peg diameter\"\ntwice = 2 peg diameter # of the peg diameter\n";
    let expressions = [
        "peg diameter / 2",
        "2 peg diameter + big peg diameter",
        "sqrt(peg diameter/1 mm)",
        "clearance",
        "{not a calculation",
    ]
    .map(String::from);
    let renamed = rename(
        "peg diameter",
        "pin size",
        &[text.to_string()],
        &expressions,
    )
    .unwrap();
    assert_eq!(
        renamed.texts[0],
        "# The peg diameter is what it is\npin size = 5 mm\nbig peg diameter = 9 mm\nhole = pin size + 2 clearance => 5.2 mm\nnote = \"peg diameter\"\ntwice = 2 pin size # of the peg diameter\n"
    );
    assert_eq!(
        renamed.expressions,
        [
            "pin size / 2",
            "2 pin size + big peg diameter",
            "sqrt(pin size/1 mm)",
            "clearance",
            "{not a calculation"
        ]
    );
    let column = rename(
        "peg diameter",
        "stud",
        &["peg diameter  = 5 mm\nclearance     = 1 mm\n".into()],
        &[],
    )
    .unwrap();
    assert_eq!(
        column.texts[0],
        "stud          = 5 mm\nclearance     = 1 mm\n"
    );
    let refused = |to: &str| rename("peg diameter", to, &[text.to_string()], &[]).unwrap_err();
    assert_eq!(refused("mm"), "mm is a unit or a constant of Calcium's.");
    assert_eq!(
        refused("plug in depth"),
        "plug in depth cannot be the name of a value."
    );
    assert_eq!(refused(""), "Nothing cannot be the name of a value.");
}

#[test]
fn a_number_is_set_in_its_definitions_own_unit() {
    let text = "peg diameter   = 5 mm   # across\nthick = 0.2 in\nturn = -30 deg\ncount = 4\nhole = peg diameter + 1 mm\n";
    let line = |set: Result<String, String>, at: usize| {
        set.unwrap().split('\n').nth(at).unwrap().to_string()
    };
    assert_eq!(
        line(set_number(text, 0, 7.5, "mm"), 0),
        "peg diameter   = 7.5 mm   # across"
    );
    assert_eq!(line(set_number(text, 1, 7.62, "mm"), 1), "thick = 0.3 in");
    assert_eq!(line(set_number(text, 2, -15.0, "deg"), 2), "turn = -15 deg");
    assert_eq!(line(set_number(text, 3, 6.0, ""), 3), "count = 6");
    // What it may be out by stays, and its unit is still the unit.
    let measured = "wall = 5 ± 0.1 mm\nbore = 0.25 ±[+0.001, -0.0] in  # reamed\n";
    assert_eq!(
        line(set_number(measured, 0, 6.0, "mm"), 0),
        "wall = 6 ± 0.1 mm"
    );
    assert_eq!(
        line(set_number(measured, 1, 12.7, "mm"), 1),
        "bore = 0.5 ±[+0.001, -0.0] in  # reamed"
    );
    assert_eq!(
        set_number(text, 4, 6.0, "mm").unwrap_err(),
        "The value is not a plain number."
    );
}

/// A long table is read again in every scope inside its own, so it is told
/// by its length, and only what it says of names is worked out.
#[test]
fn a_table_is_a_value_like_another() {
    let sizes = "wall = 2 mm\nsizes =\n  | kind | wall (mm) | of (wall) |\n  | - | - | - |\n  | wall | 2 wall | 3 |\n";
    let mut workspace = Workspace::new(&[]);
    let outer = workspace.read(sizes, None).unwrap();
    let inner = workspace
        .read("wall = 5 mm\na = sizes[\"wall\", \"wall\"]\nb = sizes[M3, \"wall\"] + sizes[M3, \"of\"]", Some(outer))
        .unwrap();
    let table = &workspace.report(outer).unwrap().names[1];
    assert_eq!((table.value.as_str(), &table.error), ("1 row", &None));
    assert_eq!(table.uses, ["wall"]);
    let names = &workspace.report(inner).unwrap().names;
    assert_eq!((names[1].value.as_str(), &names[1].error), ("10 mm", &None));
    assert_eq!(
        names[2].error.as_deref(),
        Some("There is no value named M3.")
    );

    let wrong = workspace
        .read("t =\n  | a | b |\n  | - | - |\n  | 1 | 2 waal |", None)
        .unwrap();
    let wrong = &workspace.report(wrong).unwrap().names[0];
    assert_eq!(
        wrong.error.as_deref(),
        Some("There is no value named waal.")
    );

    // The names of its rows and columns are texts, and stay.
    let renamed = rename("wall", "side", &[sizes.to_string()], &[]).unwrap();
    assert_eq!(
        renamed.texts[0],
        "side = 2 mm\nsizes =\n  | kind | wall (mm) | of (side) |\n  | - | - | - |\n  | wall | 2 side | 3 |\n"
    );
}
