# Developing Calcium

Calcium recalculates Markdown as you type. Enter `2 + 2 =>` and the Swift
editor writes the Rust engine’s answer into the file. For a walkthrough,
see [README.md](../README.md). For the interface tradeoffs, see
[Why Rust with a Swift UI](#why-rust-with-a-swift-ui).

```
    distance   = 420 miles
    efficiency = 30 miles/gallon
    fuel price = 3.45 $/gallon

    fuel needed = distance / efficiency    => 14 gallon
    trip cost   = fuel needed * fuel price => $48.3
```

Change `efficiency` and every answer below it updates. The file is plain
Markdown, so it can be mailed, committed to git, or opened in any editor.

```
crates/calcium-core/    the engine — lexer, parser, simplifier, solver, units
crates/calcium-ffi/     C ABI: document and editor operations over C strings
crates/calcium-cli/     `calcium run` / `calcium check` / `calcium typst`
apps/Calcium/           the macOS and iOS app
corpus/                 hand-written test documents
tests/golden.rs         runs the corpus as a regression test
```

## Running the tests

The four corpus files contain 400 expected answers.

| Document | Expectations |
|---|---|
| `corpus/tour.calcium` | 74 — a readable introduction to the language |
| `corpus/reference.calcium` | 233 — systematic, one section per feature |
| `corpus/worked.calcium` | 33 — realistic documents end to end |
| `corpus/uncertainty.calcium` | 60 — intervals, `±` error propagation, one-sided and two-sided, `@sigfigs` |

```bash
cargo install calcium-cli                             # the `calcium` binary
cargo test --workspace                                # unit tests + the corpus
cargo run -p calcium-cli -- check corpus/*.calcium    # per-line report
cargo run -p calcium-cli -- run corpus/tour.calcium   # rewrite a document
cargo run -p calcium-cli -- typst doc.calcium         # convert to Typst markup
```

Run `check` to compare each populated answer with a fresh result. Each
statement on a line has its own slot. An error or missing result in a populated
slot fails the check. Blank slots are skipped. When adding corpus examples,
update the independently maintained counts in `tests/golden.rs`.

Swift, GTK and JavaScript use the selection cases in `tests/editor/selection.tsv`.
Run the relevant checks from the repository root.

```bash
swiftc apps/Calcium/Sources/Editor{Text,Edits}.swift tests/editor/main.swift -o /tmp/calcium-editor-tests
/tmp/calcium-editor-tests
swiftc -target arm64-apple-macos27.0 apps/Calcium/Sources/EditorSession.swift tests/editor/session.swift -o /tmp/calcium-session-tests
/tmp/calcium-session-tests
cargo test --manifest-path apps/gtk/Cargo.toml
node tests/editor/web.mjs
bash apps/build-web.sh && node tests/editor/wasm.mjs
```

On Apple Silicon with Xcode 27, run the native regression app in a logged-in
Mac session and on a booted iOS Simulator. The app hosts the production
editors with an in-memory binding. It drives the native text views and their
undo managers, including deferred evaluation and repeated undo and redo.

```bash
bash tests/editor/native.sh macos
rustup target add aarch64-apple-ios-sim
xcrun simctl list devices booted  # Set SIMULATOR_UDID to the selected device’s ID
bash tests/editor/native.sh ios "$SIMULATOR_UDID"
```

`typst` turns a document into Typst markup: prose stays prose, and every
calculation becomes a display equation with its freshly computed answer folded
in. Units typeset through the `fancy-units` package — `42.15 pA/Hz^0.5` — so
compiling the output needs that package fetched once from the Typst Universe.
A section headed `Symbols` maps the document's long names to typeset symbols
through ordinary trailing comments — `operating current  # I` — so the
section is invisible to evaluation and `check`, and typesets as a notation
table.

Derive expected answers independently. Generating them with Calcium would
preserve its mistakes. We used Python’s exact `Fraction` arithmetic for
numeric results and worked out the algebra by hand.

The first comparison exposed five bugs. Recursive functions never reached their
base case, `0xFF + 1` refused to add, products of sums like `(2 + 3i)*(2 - 3i)`
were left unexpanded, `tod` dropped coefficients of 1, and `x^-1` printed
instead of `1/x`.

It also caught the engine being *right* where a first-pass float calculation was
wrong: the mortgage total in `worked.calcium` differs in the fourth decimal
between exact rationals and floats, and the engine has the exact one.

## The app

Build the single macOS and iOS target in `apps/Calcium.xcodeproj`, or run
`make mac` or `make ios`. The Xcode pre-build phase compiles Rust.

`DocumentGroup` hosts an `NSTextView` on macOS and a `UITextView` on iOS.
The Mac editor supports TextEdit’s find bar, Find menu and replace-all.
Calcium registers for `.calcium` and as an alternate handler for `.calca`.
Registering for all plain text would fill the document browser and recents
with unrelated files. To open a plain text file, rename it to `.calcium`.

Preferences (⌘,) include default font size, ligatures and title bar visibility.
The storage location determines which settings follow you.

- iCloud’s key-value store syncs prose face, ligatures, completions,
  proofing and starter text.
- Font size, title bar visibility and colours stay on the device.
- Like TextEdit, Calcium saves zoom and cursor position in an extended
  attribute on each file. The Markdown stays plain text.

The editor uses [Fira Code](https://github.com/tonsky/FiraCode) (SIL OFL 1.1, bundled in
`apps/Calcium/Resources/Fonts`), whose ligatures happen to line up with this
language exactly: `=>`, `!=`, `>=` and `<=` draw as ⇒, ≠, ⩾ and ⩽ — the symbols
those operators already mean. They are contextual alternates in a monospaced
face, so they take the same width as the characters they replace and the caret
still lands between them. Add `.ligature: 0` in `highlight` to turn them off.

### Replacing answers without moving the caret

Type `1+2=>` and the answer appears after the caret. Keep typing at the
same position or press Return to move to the next line.

Answers remain editable. Backspace deletes a character and the next
evaluation restores it, so the caret appears to step left. This avoids
special handling for protected ranges. Deleting `=>` removes the answer.

When replacing text, `adjust(_:for:)` handles three cases.

| Caret relative to the splice | Result |
|---|---|
| at or before it | unchanged — this is why the answer lands *after* the caret |
| inside, up to and including its far end | offset kept, clamped to the new length — this is why backspace reads as a step left |
| past it | shifted by the change in length |

### Editor implementation notes

- **An edit is undone and redone in exactly the text it was made in.** The text
  view’s undo actions hold offsets into that text, and answers written since
  would shift them. `AnswerHistory` takes back what answers have changed since
  the last edit when an undo or redo begins, and evaluates afresh when it ends.
  When the author edits after answers have changed, those changes become an undo
  action of their own, registered just before the edit’s and in the same group.
  Otherwise nothing is registered, so a run of typing stays one step. AppKit uses
  the window’s undo manager. UIKit uses the text view’s manager and
  `replace(_:withText:)` because changing storage directly clears its history.
- **Anything reasoning about where an answer sits reads the live text**, never a
  cached range. Cached ranges are one refresh out of date while you type.
- **The AppKit splice ends with `didChangeText()`.** Mutating the text storage directly
  bypasses the path that normally invalidates layout, so everything below the
  edit stops drawing until a scroll or a caret move brings it back.
- **Prose is coloured by asking the engine**, through `calcium_syntax`,
  rather than by a second heuristic in the editor. The rule is subtler than it
  looks — an unindented `T = 125 degC` is a calculation, an unindented sentence
  ending in a full stop is not — and a private copy of it drifts.
- **Time each refresh.** Evaluate and splice on each keystroke. If a refresh
  takes more than half a frame, wait for a pause in typing. Also defer
  updates during input-method composition and undo to avoid interrupting them.
- **Every automatic substitution is off**, including the system's
  double-space-inserts-a-period, which has no per-view property and needs an
  app-domain default. In a prose editor a smart quote is a nicety; here it turns
  `3 +  =>` into `3 +. =>` and a string literal into a syntax error.
- **The title bar hides through SwiftUI, not AppKit.** The pointer is watched by
  a tracking *area* on the content view — an area is not a subview, so SwiftUI
  cannot reconcile it away — and the hide itself is `.toolbar(_:for:
  .windowToolbar)` toggled by value, which collapses the title bar through the
  system's own path. Two earlier attempts failed instructively: a tracking
  subview was silently removed by SwiftUI, and alpha-hiding the traffic lights
  broke ⌘W and ⌘M, because `performClose:` works by clicking the button it
  could no longer find. The working pattern follows Typeset, including the
  hysteresis and the debounced hide that stop the boundary strobing.

A line that cannot be computed still answers, in red, with the reason. A name
that *re*defines an earlier definition carries a dotted orange underline. One
that overwrites a built-in like the tesla, or any prefixed unit, carries a solid
one, and on the Mac hovering over it says what was lost. (GTK and the web page
draw the dotted line as a wavy one.) The engine marks both, and writes the
sentence, so the rule matches what evaluation actually does. Pinch, or
⌘+/⌘−/⌘0, scales the type. The title bar stays hidden until the pointer moves
into it.

Code is coloured token by token — numbers, keywords, functions, the defined
name — through `calcium_syntax`, the engine's own lexer, so the colours can
never disagree with evaluation. Typing a name offers completions with
*current values* (`calcium_completions`): a panel under the caret on the Mac,
a strip atop the iOS keypad. Prose gets inline Markdown — `**bold**`,
`_italic_`, `` `code` ``, live links — with the marks visible but stepped
back, and Return continues list markers. ⌘/ toggles comments, ⌘]/⌘[ indent
and outdent, an Outline menu jumps to headings, and option-dragging a number
scrubs its value while every dependent answer follows live. Spelling and
autocorrect, when enabled, check prose and comments and never calculations.

## The web demo

```bash
./apps/build-web.sh     # builds the wasm engine into web/
```

`web/` is a static page — the same engine compiled to WebAssembly (~430 KB,
~170 KB gzipped), speaking the same C-string ABI over linear memory, with no
wasm-bindgen and no build tooling beyond cargo. The editor is a `<textarea>`
over a colour-rendered backdrop, running a JavaScript port of the Swift
coordinator's splice: answers written in after `=>` when typing pauses, caret
adjusted across every edit. Serve the directory from any static host and it
embeds in a page as an iframe or a div.

The twarge.com page takes the demo from here: twargeweb's
`scripts/harvest-readmes.py` builds the wasm at the ref in its
`source/_data/readmes.yml` and copies `calcium_ffi.wasm`, `calcium.js`,
`engine.js` and `worker.js` into `source/calcium/`. It finds them by name, so
keep the `calcium-wasm` package, the `wasm-release` profile and the three
scripts in `web/`. The page's text is [README.md](../README.md), and its demo
window is [docs/site/demo.html](site/demo.html).

## Screenshots

```bash
make screenshots        # or Scripts/screenshots.sh [--no-build] [--install] [iphone] [ipad] [macos]
```

[`Scripts/screenshots.sh`](../Scripts/screenshots.sh) builds the app and
captures every screenshot README.md shows, in light and dark, on the iPhone,
the iPad and the Mac, from the same demo document
([`examples/showcase.calcium`](../examples/showcase.calcium)). `make
screenshots` converts the changed ones to AVIF in `docs/screenshots/`. Launch
arguments put the app in a known state for them, and only with
`-ScreenshotMode YES`: see
[`ScreenshotMode.swift`](../apps/Calcium/Sources/ScreenshotMode.swift). The
simulator shots run in a simulator of their own, side by side with other work;
the Mac shots bring a copy of the app to the front for a few seconds each, so
leave the Mac alone while they run, unlocked. The shared parts are in
`Scripts/screenshots/`, copied unchanged from the other Twarge apps.

## Architecture

**A unit is just a definition.** Units are defined in the language itself —
`ft = 3048 m / 10000`, `N = kg*m/s^2` — so dimensional analysis is not a
subsystem, it is ordinary symbolic algebra over symbols that happen to name
units. [`prelude.calcium`](../crates/calcium-core/src/prelude.calcium) is an
ordinary document, parsed at startup like any other.

The one twist: prelude definitions are **opaque** in normal expressions and
expand only under an `in` conversion. That is what makes `4 days + 3 weeks` keep
two unlike terms instead of collapsing to seconds, while `in days` still
converts. Definitions a *document* makes always expand.

**Complex numbers are the same trick.** `i` is an ordinary symbol plus one
rewrite, `i^2 -> -1`. That single rule gives `i*i => -1`, `i^43 => -i` and
`(1 + 2i)*i => i - 2` from the machinery that already collects units.

### Document and expression identity

`doc::ParsedDocument` holds one revision of the source, its blocks, statements
and answer slots. The editors read line metadata, tokens and answer positions
from this snapshot. The C interface exposes them together as `calcium_syntax`.
Evaluation consumes the snapshot. Typst reuses the same statements and slots
when it lays out equations.

The simplifier collects terms by structural equality. Display precision only
affects rendering. Indeterminate numeric operations such as `0/0`,
`0 * Infinity` and `Infinity/Infinity` yield `NaN`. Principal roots of unknown
symbols stay symbolic. What is known never to be negative comes out of a root:
numbers, absolute values, intervals, and unit scales, which the evaluator
knows. `sqrt(4 m^2)` is `2 m`, `sqrt(4x)` is `2*sqrt(x)`, and `sqrt(x^2)`
stays as it is.

### Engine modules

| Module | Role |
|---|---|
| [`num`](../crates/calcium-core/src/num.rs) | Exact `BigRational`, falling back to `f64` only when an operation leaves the rationals |
| [`lexer`](../crates/calcium-core/src/lexer.rs) | Tokens, including comma-grouped numbers and the Unicode operator set |
| [`parser`](../crates/calcium-core/src/parser.rs) | Recursive descent |
| [`simplify`](../crates/calcium-core/src/simplify.rs) | Canonical sum-of-products; collects like terms |
| [`eval`](../crates/calcium-core/src/eval.rs) | Environment, substitution, `in` conversion |
| [`builtins`](../crates/calcium-core/src/builtins.rs) | Standard library, including symbolic differentiation |
| [`solve`](../crates/calcium-core/src/solve.rs) | Linear, quadratic, and matrix equations |
| [`format`](../crates/calcium-core/src/format.rs) | Expressions back to source text |
| [`table`](../crates/calcium-core/src/table.rs) | Markdown tables under a name, read into dictionaries |
| [`doc`](../crates/calcium-core/src/doc.rs) | Blocks, prose-vs-code, writing answers back |

### Name resolution and formatting

**Definitions are stored unevaluated.** See the redefinition section of
`corpus/reference.calcium`: `scaled = base * 3` answers `30`, then `base` is
redefined and the *same* definition answers `60`. A definition is a closure over
names resolved at use site, never a value captured at definition site.

**Formatted answers must round-trip.** Answers are written *into* the
document as text, so whatever `format` prints is what the user edits and what
gets re-parsed. `render` must produce something `parse_expr` reads back to the
same tree; `tests/golden.rs` asserts this over every answer in the corpus.

**Two adjacent bare words are one identifier.** `mass of earth` is a single
name, which means a product of units needs an explicit `*`: `N = kg m/s^2` would
define `N` in terms of a variable literally named `kg m`.

### Parsing rules

*Implicit multiplication binds tighter than explicit.* `2x/3y` is `(2x)/(3y)`,
but `2*x/3*y` is `((2*x)/3)*y`. This is a real precedence level.

*`in` is overloaded.* It is the conversion keyword in `100 ft in m` and the unit
*inches* in `5 ft + 4 in`. Resolved by lookahead: `in` converts only when
something that can begin an expression follows it.

*`|` is context-dependent.* Prefix it opens an absolute value, infix it is
bitwise or. `|foo|^2 + |bar|^2` needs the parser to know which position it is in.

*A table is read by its lines.* A name and its `=` with a Markdown table
indented below is one definition, of a dictionary of rows. Every other
definition is its lines joined, and joined, a row has no end. The line of
dashes is what makes it a table: `|a - b|` alone below an `=` is an absolute
value. A cell stays unevaluated like any definition, and `sizes[210, "inner"]`
works out that cell and no other.

## Known limitations

**`i` is the imaginary unit.** Anything using `i` for electric current will
misbehave, because solving `v = i*r` for `r` gives `v/i`, which reduces under
`i^2 = -1`. Any other name for current works.

**Single-letter names are mostly spoken for.** `[A, B, C]` picks up ampere,
byte and coulomb, and `h` is Planck's constant. A document's own definition
always wins — `h = 3` shadows the prelude — but a name left *undefined* silently
becomes the unit or constant rather than staying a free symbol, which is how a
stray `6.6261e-34` turns up in an answer. Two distinct unit symbols also do not
compare unequal, so `if x == B` stays symbolic.

Shadowing stops at the table's edge, though: prelude bodies resolve against the
prelude, so `T = 125 degC` in a document leaves `gauss = T/10000` and the `fT`
prefix meaning tesla. See the Shadowing section of `corpus/reference.calcium`.

**A name cannot contain the word `in`,** which is reserved for conversions —
`items in cart` parses as a conversion of `items`.

**Culture-specific number input.** `@fr-FR` output is correct (`3 141,59`) but
the lexer only *reads* invariant-culture numbers, so `beta = 12 000,62` fails.

**Currency rates** are a fixed snapshot and belong behind a refresh mechanism
before anyone relies on them for money.

**Temperature differences.** `in` applies zero-point offsets for `degC`
and `degF`. Kelvin scales from absolute zero. Outside a conversion, the
algebra only tracks degree sizes. It cannot distinguish a difference from
a reading, so `(30 degC - 20 degC) in K` gives `283.15 K` instead of `10 K`.

## Extending the prelude

Adding a
unit is one line in
[`prelude.calcium`](../crates/calcium-core/src/prelude.calcium); SI prefixes are
applied programmatically in both symbol and spelled-out form, so defining `T`
gives `nT`, `mT`, `kT` and `nanotesla` for free — and `parsec` gives you
`attoparsec`.

Physical constants live there too, mostly spelled out in words rather than
symbols: `e` is Euler's number, and `k` and `R` are far too useful as variables
to spend on Boltzmann and the gas constant. So it is `boltzmann constant`,
`speed of light`, `bohr magneton`. `h` is the exception — in physics it is
Planck's constant and very little else, and the henry keeps the capital `H`. The prelude switches
between the two kinds with a `#!constants` / `#!units` marker, because a
constant must fold into arithmetic wherever it appears while a unit must stay
symbolic until an `in` conversion asks otherwise.

## Plots

Calcium follows Calca’s plot syntax. `plot(sin(5t * 2pi))` sweeps the
free variable from −1 to 1. Pass several expressions to overlay series.

- Set the domain with `plot(sin(t), 0..2pi)` or bind the variable explicitly
  with `plot(x^2, x = 0..10)`. You can reuse a range with `span = 0..10`
  and `plot(f, span)`.
- In `plot(height of ball(t), 0..1.5s)`, each sample carries units
  (for example, `t = 0.37s`). The axis reads `t (s)`.
- An array plots against its index. A two-column matrix supplies (x, y)
  pairs. In `plot(ys, xs)`, the last array supplies the x coordinates.
- `plot(sin(x), [0, pi/4, pi/2])` samples only the listed points.
- A two-entry array with a swept parameter defines a parametric curve.
  `plot([cos(t), sin(t)], 0..2pi)` draws a circle.

The engine samples in the document’s evaluation environment and passes
finite points to the renderer. The Mac and iOS editors draw inline below
the plot line. `calcium typst` produces a [lilaq](https://lilaq.org) diagram.
A sample that is not a real number — a
pole, a symbolic leftover — is a gap in the curve, not an error.
On the Mac, click a chart to place the caret. Drag its bottom edge to
resize all charts. Calcium saves one height in preferences. Right-click
to export SVG, PDF or CSV data, or drag the chart out as an SVG file.

## On-device lookup

With Apple Intelligence available, `mass of earth = #?` replaces `#?`
with the on-device reply through the usual editing path. Undo removes
the reply without asking again. Calcium asks once per line.

## Document scope

Headings are presentational only — they do not scope names. There is one
namespace, and a redefinition wins from that point down. That matches Calca,
whose own documents define `weight`, `r` and `n` under several headings each and
expect the latest value throughout.

## Why Rust with a Swift UI

The Swift editor sends document text to Rust and gets a list of answers
back. This keeps evaluation stateless across the boundary. A design that
required callbacks or shared mutable objects would be harder to maintain.

1. **Interface.** [`calcium-ffi`](../crates/calcium-ffi/src/lib.rs) exposes
   evaluation, rewriting, stripping and editor queries over a hand-written
   C ABI. Answers cross as JSON. At document scale the measured cost was
   negligible. Generating bindings would add a build step and a tool
   version to maintain for relatively little marshalling code.
2. **Exact arithmetic.** Symbolic simplification depends on exact rational
   arithmetic. Rust’s `num-rational` and `num-bigint` saved us implementing
   arbitrary-precision integers in Swift.
3. **Portability.** The CLI, GTK editor and WebAssembly demo share the
   engine. A Windows port could reuse it too. Swift runs on Linux, but
   the SwiftUI editor would still need a replacement.

## Next steps

- **Incremental evaluation.** Run `cargo run --release -p calcium-cli --example bench`
  to measure a full pass over the reference document. The Apple editors defer
  expensive passes and keep only the latest waiting revision. The web page
  coalesces requests while its worker is busy. Both still evaluate the full
  source. A future block cache would need to invalidate dependent definitions
  when inputs, directives or units change.

## License

Apache License 2.0 — see [LICENSE](../LICENSE).

The bundled Fira Code fonts are not relicensed: they remain under the
[SIL Open Font License](../apps/Calcium/Resources/Fonts/LICENSE-FiraCode.txt),
which travels with them.
