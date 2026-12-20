# calcium-core

The engine of [Calcium](https://github.com/twarge/calcium): Markdown
documents in which any line can be a calculation. Write `2 + 2 =>` and the
answer belongs after the arrow; change a definition and every dependent
answer follows.

- **Units are algebra.** `88 mph in km/hour`, `40 miles/gallon in
  furlongs/hogshead`, units you define yourself (`giraffes = 900 kg`), and
  unknown units that cancel dimensionally.
- **Exact arithmetic** on rationals, with complex numbers, radix literals,
  and affine temperature conversions (`350 degF in degC`).
- **Symbolic solving**: `330 m = 1/2 * g * t^2` then `t =>` answers in
  seconds.
- **Editor services**: line classification, token spans, and completions
  with current values, all reported by the same lexer and evaluator that
  compute the answers — an editor built on them cannot drift from the
  engine.
- **Calcium inside another application** (`host`): documents read inside
  one another, names the application supplies (what a model measures of
  itself), calculations it keeps in its own fields worked out in a
  document's scope with how far out each may be, the unknown and circular names a symbolic calculator
  lets pass caught, answers and completions as a scope has them, and a
  name renamed across every document and every field that uses it.

```rust
use calcium_core::doc;

let source = "    speed = 88 mph in km/hour =>";
let answers = doc::evaluate(source).answers;
assert_eq!(answers[0].text, "141.6223 km/hour");

// The document with answers written in after each `=>`:
let on_disk = doc::rewrite(source);
```

An application with documents of its own reads them into a workspace:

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

The interface is strings in, structures out; there is no state to hold
between calls, except a `host::Workspace` of documents read inside one
another. The macOS/iOS apps consume it over a C ABI, the web demo
over WebAssembly, and the GTK app links this crate directly.

Licensed Apache-2.0.
