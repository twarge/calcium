# calcium-cli

Use [Calcium](https://github.com/twarge/calcium) from the command line to
evaluate calculations in Markdown. Write `2 + 2 =>` and `calcium run`
prints the line with the answer after the arrow.

## Install

Install the `calcium` binary with Cargo.

```bash
cargo install calcium-cli
```

## Use

```bash
calcium run doc.calcium      # print the document with every => answered
calcium check doc.calcium    # recompute answers, report what disagrees
calcium kinds doc.calcium    # how each line reads: heading, prose, code
```

To update a document, write the output of `run` to a separate file and
review it before replacing the original. Redirecting output to the input
file can truncate it before Calcium reads it.

Use `check` to compare saved answers with fresh results. It reports each
mismatch and a final pass count. Each populated answer is checked separately,
including multiple statements on one line. A wrong or missing result exits
with status 1. Empty answer slots are skipped. If a calculation gets skipped, use
`kinds` to see how Calcium classified the line. Indent it to force a
calculation.

## Example

```
    fuel = 12 gallon
    range = fuel * 32 miles/gallon in km => 617.9881 km

    walking speed = 1 mph
    walking speed in furlongs/fortnight => 2,688 furlongs/fortnight
```

Calcium cancels units algebraically, keeps fractions exact and solves equations symbolically.
The engine is [calcium-core](https://crates.io/crates/calcium-core);
the macOS/iOS apps and the web demo are in the
[repository](https://github.com/twarge/calcium). Apache-2.0.
