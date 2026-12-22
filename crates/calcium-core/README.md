# calcium-core

[Calcium](https://github.com/twarge/calcium) evaluates calculations in
Markdown. Write `2 + 2 =>` and the engine supplies the answer after the
arrow. Change a definition and re-evaluate to update dependent answers.

- **Units are algebra.** `88 mph in km/hour`, `40 miles/gallon in
  furlongs/hogshead`, units you define yourself (`giraffes = 900 kg`), and
  unknown units that cancel dimensionally.
- **Exact arithmetic** on rationals, with complex numbers, radix literals,
  and affine temperature conversions (`350 degF in degC`).
- **Symbolic solving**: `330 m = 1/2 * g * t^2` then `t =>` answers in
  seconds.
- **Editor services.** The lexer and evaluator supply line classifications,
  token spans and completions with current values.

## Evaluate a document

```rust
use calcium_core::doc;

let source = "    speed = 88 mph in km/hour =>";
let answers = doc::evaluate(source).answers;
assert_eq!(answers[0].text, "141.6223 km/hour");

// The document with answers written in after each `=>`:
let on_disk = doc::rewrite(source);
```

## Embed Calcium in an application

Use `host::Workspace` to supply measurements from your model and evaluate
documents in nested scopes. Here the part overrides `peg diameter` and
inherits `clearance` from its parent.

You can request answers and completions in either scope. For application
fields, the engine evaluates expressions in the requested units, reports
uncertainty and flags unknown names and circular references. Pass both
documents and field expressions to `host::rename` to keep them in sync.

```rust
use calcium_core::host::{self, Supplied, Workspace};

let measured = [Supplied { names: vec!["volume of Peg".into()], value: Ok("1963.5 mm^3".into()) }];
let mut workspace = Workspace::new(&measured);
let document = workspace.read("    peg diameter = 5 mm\n    clearance = 0.1 mm\n", None).unwrap();
let part = workspace.read("    peg diameter = 8 mm\n    peg diameter + 2 clearance =>\n", Some(document)).unwrap();
assert_eq!(workspace.report(part).unwrap().answers[0].text, "8.2 mm");

// A field's calculation, as a number of millimetres in the part:
let fields = workspace.calculations(part, &[("peg diameter / 2", "mm")]);
assert_eq!(fields[0].value, Ok(4.0));

// Renamed in the documents and in the fields alike:
let renamed = host::rename("peg diameter", "pin size",
    &["    peg diameter = 5 mm\n".into()], &["peg diameter / 2".into()]).unwrap();
assert_eq!(renamed.expressions[0], "pin size / 2");
```

The document functions take strings and return structured results. Only
`host::Workspace` retains document scopes between calls. The macOS/iOS apps consume it over a C ABI, the web demo
over WebAssembly, and the GTK app links this crate directly.

Licensed Apache-2.0.
