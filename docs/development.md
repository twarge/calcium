# Developing Calcium

The developer's notes: how Calcium is built and tested, how it works, and what
to know before changing it. The app's page, for people who use it, is
[README.md](../README.md).

A Markdown text editor where any line can be a calculation, recomputed as you
type. Write `2 + 2 =>` and the answer appears beside it — and is saved into the
file:

```
    distance   = 420 miles
    efficiency = 30 miles/gallon
    fuel price = 3.45 $/gallon

    fuel needed = distance / efficiency    => 14 gallon
    trip cost   = fuel needed * fuel price => $48.3
```

Change `efficiency` and every answer below it updates. The file is plain
Markdown, so it can be mailed, committed to git, or opened in any editor.

A Rust engine with a Swift document app on top. See
[Why Rust with a Swift UI](#why-rust-with-a-swift-ui) for where the split falls.

```
crates/calcium-core/    the engine — lexer, parser, simplifier, solver, units
crates/calcium-ffi/     C ABI: three functions over String -> String
crates/calcium-cli/     `calcium run` / `calcium check` / `calcium typst`
apps/Calcium/           the macOS app
corpus/                 hand-written test documents
tests/golden.rs         runs the corpus as a regression test
```

## Status

224 unit tests, plus 366 end-to-end expectations in `corpus/`, all passing.

| Document | Expectations |
|---|---|
| `corpus/tour.calcium` | 74 — a readable introduction to the language |
| `corpus/reference.calcium` | 219 — systematic, one section per feature |
| `corpus/worked.calcium` | 33 — realistic documents end to end |
| `corpus/uncertainty.calcium` | 40 — intervals, `±` error propagation, `@sigfigs` |

```bash
cargo install calcium-cli                             # the `calcium` binary
cargo test                                            # unit tests + the corpus
cargo run -p calcium-cli -- check corpus/*.calcium    # per-line report
cargo run -p calcium-cli -- run corpus/tour.calcium   # rewrite a document
cargo run -p calcium-cli -- typst doc.calcium         # convert to Typst markup
```

Because a document carries its own answers, any document is a test: `check`
recomputes every `=>` and reports what disagrees. That works on your own files
too, not just the corpus.

`typst` turns a document into Typst markup: prose stays prose, and every
calculation becomes a display equation with its freshly computed answer folded
in. Units typeset through the `fancy-units` package — `42.15 pA/Hz^0.5` — so
compiling the output needs that package fetched once from the Typst Universe.
A section headed `Symbols` maps the document's long names to typeset symbols
through ordinary trailing comments — `operating current  # I` — so the
section is invisible to evaluation and `check`, and typesets as a notation
table.

The corpus is written by hand rather than generated from this engine — a corpus
blessed from its own output would pass by construction and prove nothing.
Numeric answers were derived independently with exact `Fraction` arithmetic in
Python; algebraic ones by working out the algebra. Writing them that way
immediately turned up five real bugs: recursive functions never reached their
base case, `0xFF + 1` refused to add, products of sums like `(2 + 3i)*(2 - 3i)`
were left unexpanded, `tod` dropped coefficients of 1, and `x^-1` printed
instead of `1/x`.

It also caught the engine being *right* where a first-pass float calculation was
wrong: the mortgage total in `worked.calcium` differs in the fourth decimal
between exact rationals and floats, and the engine has the exact one.

## The app

Open `apps/Calcium.xcodeproj` and build, or equivalently `make mac` /
`make ios` — the same build either way: one Xcode project, whose
pre-build phase compiles the Rust engine.

A document-based app for macOS and iOS from a single target: `DocumentGroup`
with an `NSTextView` editor on the Mac and a `UITextView` editor on iOS, both
speaking the same in-text answer model to the same Rust engine. On the Mac it
has the find bar, Find menu and replace-all that TextEdit has. It opens
`.calcium` files and, as an alternate handler, `.calca` — and nothing else,
so the document browser and its recents are not flooded with every text file
on the system. The format is plain text; renaming a file to `.calcium` is
all it takes.

Preferences (⌘,) hold the default font size, the ligature toggle, and whether
the title bar hides. The editing preferences — prose face, ligatures,
completions, proofing, the starter text — follow the user between devices
through iCloud's key-value store; font size, title bar and colours stay with
the device. Zoom and cursor position are remembered *per document*, in
an extended attribute on the file — the TextEdit mechanism — because view state
belongs to the document but must not appear in it; a `.calcium` file is plain
text and stays that way.

Set in [Fira Code](https://github.com/tonsky/FiraCode) (SIL OFL 1.1, bundled in
`apps/Calcium/Resources/Fonts`), whose ligatures happen to line up with this
language exactly: `=>`, `!=`, `>=` and `<=` draw as ⇒, ≠, ⩾ and ⩽ — the symbols
those operators already mean. They are contextual alternates in a monospaced
face, so they take the same width as the characters they replace and the caret
still lands between them. Add `.ligature: 0` in `highlight` to turn them off.

**Answers live in the text**, written in after each `=>` as you type.
Type `1+2=>` and the answer appears *after* the caret, which stays where you
left it — so Return carries on to the next line, and typing carries on where
you were.

**Nothing is locked.** The caret goes anywhere, including past the answer, and
any edit is allowed. Backspacing into an answer deletes a character that is
immediately written back, so the visible effect is simply that the caret steps
left. Protecting the answer would take more machinery and read worse; letting it
be overwritten and restored gets the same result for free. Delete the `=>` and
its answer goes with it.

What that does demand is exact bookkeeping of the insertion point across a
splice. The boundaries in `adjust(_:for:)` are the whole design:

| Caret relative to the splice | Result |
|---|---|
| at or before it | unchanged — this is why the answer lands *after* the caret |
| inside, up to and including its far end | offset kept, clamped to the new length — this is why backspace reads as a step left |
| past it | shifted by the change in length |

Things that are easy to get wrong, each fixed because it broke in use:

- **Splices bypass the undo stack**, and the text view keeps its *own* undo
  manager. Sharing the window's means sharing it with SwiftUI's document
  binding, which this editor writes to on every keystroke; the two interleave
  and Cmd-Z silently does nothing.
- **Anything reasoning about where an answer sits reads the live text**, never a
  cached range. Cached ranges are one refresh out of date while you type.
- **The splice ends with `didChangeText()`.** Mutating the text storage directly
  bypasses the path that normally invalidates layout, so everything below the
  edit stops drawing until a scroll or a caret move brings it back.
- **Prose is coloured by asking the engine**, through `calcium_line_kinds`,
  rather than by a second heuristic in the editor. The rule is subtler than it
  looks — an unindented `T = 125 degC` is a calculation, an unindented sentence
  ending in a full stop is not — and a private copy of it drifts.
- **Recomputation is inline, with a measured escape hatch.** Answers are
  evaluated and spliced on the keystroke itself; the refresh times itself, and
  a document that measures over half a frame falls back to waiting for a pause
  in typing — as do input-method composition and undo, which a splice would
  disturb.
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
that *re*defines something — an earlier definition, or a built-in like the
tesla — carries a dotted orange underline, marked by the engine so the rule
matches what evaluation actually does. Pinch, or ⌘+/⌘−/⌘0, scales the type.
The title bar stays hidden until the pointer moves into it.

Code is coloured token by token — numbers, keywords, functions, the defined
name — through `calcium_tokens`, the engine's own lexer, so the colours can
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

`web/` is a static page — the same engine compiled to WebAssembly (~360 KB,
~130 KB gzipped), speaking the same C-string ABI over linear memory, with no
wasm-bindgen and no build tooling beyond cargo. The editor is a `<textarea>`
over a colour-rendered backdrop, running a JavaScript port of the Swift
coordinator's splice: answers written in after `=>` when typing pauses, caret
adjusted across every edit. Serve the directory from any static host and it
embeds in a page as an iframe or a div.

`./apps/deploy-web.sh` installs the demo into the twargeweb site: the wasm and
script into `source/calcium/`, Fira Code as woff2 (converted from the bundled
TTFs) into `source/fonts/firacode/` with its licence. The page itself —
`source/calcium/index.md`, the demo in a drawn Mac window — belongs to the site
repo; the script never overwrites it. That page's text now lives here as
[README.md](../README.md), and the demo window as
[docs/site/demo.html](site/demo.html), for twargeweb to harvest into the page.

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

Two observations shaped everything, and both remove machinery you would
otherwise expect to need.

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

The rest is conventional:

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
| [`doc`](../crates/calcium-core/src/doc.rs) | Blocks, prose-vs-code, writing answers back |

### Three things worth knowing before editing

**Definitions are stored unevaluated.** See the redefinition section of
`corpus/reference.calcium`: `scaled = base * 3` answers `30`, then `base` is
redefined and the *same* definition answers `60`. A definition is a closure over
names resolved at use site, never a value captured at definition site.

**The formatter is load-bearing, not cosmetic.** Answers are written *into* the
document as text, so whatever `format` prints is what the user edits and what
gets re-parsed. `render` must produce something `parse_expr` reads back to the
same tree; `tests/golden.rs` asserts this over every answer in the corpus.

**Two adjacent bare words are one identifier.** `mass of earth` is a single
name, which means a product of units needs an explicit `*`: `N = kg m/s^2` would
define `N` in terms of a variable literally named `kg m`.

### Grammar corners that are easy to get wrong

*Implicit multiplication binds tighter than explicit.* `2x/3y` is `(2x)/(3y)`,
but `2*x/3*y` is `((2*x)/3)*y`. This is a real precedence level.

*`in` is overloaded.* It is the conversion keyword in `100 ft in m` and the unit
*inches* in `5 ft + 4 in`. Resolved by lookahead: `in` converts only when
something that can begin an expression follows it.

*`|` is context-dependent.* Prefix it opens an absolute value, infix it is
bitwise or. `|foo|^2 + |bar|^2` needs the parser to know which position it is in.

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

**No offset units.** `degC` and `degF` cannot be expressed, because a unit here
is a *definition* and conversion is multiplication — there is nowhere to put the
+273.15. It is the one place the "a unit is just a definition" idea does not
reach. Kelvin works, since it scales from zero like everything else.

**The unit table is a table**, and will always be missing something. Adding a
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

**Plots follow Calca's format.** `plot(sin(5t * 2pi))` draws an expression in
its free variable over the default range −1..1; a range as the last argument
(`plot(sin(t), 0..2pi)`) or a named binding (`plot(x^2, x = 0..10)`) sets the
domain; several arguments are several series on one chart; an array plots
against its index and a two-column matrix is (x, y) data. Arrays steer the
sampling too, Calca's way: a trailing array gives the exact x coordinates, so
`plot(sin(x), [0, pi/4, pi/2])` evaluates at just those points and
`plot(ys, xs)` pairs two arrays into (x, y) data; a two-entry array in a swept
variable is a parametric curve — `plot([cos(t), sin(t)], 0..2pi)` draws the
circle. A range can also sit behind a name (`span = 0..10`, `plot(f, span)`)
or carry a unit — `plot(height of ball(t), 0..1.5s)` binds each sample as a
quantity, `t = 0.37s`, so a formula written for dimensioned time keeps its
dimensions. The engine samples —
the same environment, the same line-by-line evaluation — and hands finite
points to whoever is drawing: the Mac and iOS editors draw the chart inline
below the plot's own line, and `calcium typst` typesets it as a
[lilaq](https://lilaq.org) diagram. A sample that is not a real number — a
pole, a symbolic leftover — is a gap in the curve, not an error. The axis
names its unit — `t (s)` — everywhere the chart is drawn. On the Mac,
dragging a chart's bottom edge resizes every chart (one height, kept as a
preference), right-clicking one exports it as SVG or PDF, or its points as
CSV, and dragging the chart itself carries it out of the window as an SVG
file. A plain click on a chart still just places the caret.

**`#?` resolves on-device.** Write `mass of earth = #?` and, where Apple
Intelligence is available, the reply replaces the `#?` — through the ordinary
editing path, so it is the author's text and undo takes it back out. A line is
asked once; undoing the reply does not re-ask.

Headings are presentational only — they do not scope names. There is one
namespace, and a redefinition wins from that point down. That matches Calca,
whose own documents define `weight`, `r` and `n` under several headings each and
expect the latest value throughout.

## Why Rust with a Swift UI

The core is one pure function — `evaluate(documentText) -> [LineResult]`. String
in, a flat array of answers out. No object graph crosses the boundary, no
callbacks, no shared mutable state. That is the best case for a language split,
and it is why the usual regret about Rust cores (a chatty, stateful interface)
does not apply.

Three reasons, in order of weight:

1. **The FFI surface is tiny and pure.** It came out at three functions —
   evaluate, rewrite, strip — hand-written in
   [`calcium-ffi`](../crates/calcium-ffi/src/lib.rs) rather than generated, because
   a code generator would have added a build step, a version to keep in sync and
   a layer to debug through, in exchange for marshalling that fits on one
   screen. Answers cross as JSON and the cost is not measurable at document
   scale.
2. **Exact arithmetic.** A CAS needs exact rationals and bignums or
   simplification drifts. `num-rational` + `num-bigint` hand you this; in Swift
   you would be writing BigInt. This argument holds even without a Linux port.
3. **Portability compounds.** The same core gets Linux, WASM, a CLI, and
   Windows. Swift-on-Linux would buy only Linux, and SwiftUI does not cross the
   line either way — a Linux UI is a rewrite regardless.

## Next steps

- **Incremental evaluation.** `cargo run --release -p calcium-cli --example bench`
  reports the cost of re-evaluating a document from scratch: ~4 ms for the
  500-line reference. Fine for ordinary documents, but it scales worse than
  linearly, and a file several times longer would need either per-block caching
  or evaluation off the main thread before it kept up with typing.

  Two things are already done. The prelude is parsed once into a shared
  environment and cloned per evaluation — it is four hundred definitions that
  never change, and re-parsing them was a sixth of every keystroke. And the app
  links the *release* engine even in a Debug build, because unoptimised the
  engine is six times slower and the editor feels it; the Rust is exercised by
  `cargo test` rather than by stepping through it from Xcode.

## License

Apache License 2.0 — see [LICENSE](../LICENSE).

The bundled Fira Code fonts are not relicensed: they remain under the
[SIL Open Font License](../apps/Calcium/Resources/Fonts/LICENSE-FiraCode.txt),
which travels with them.
