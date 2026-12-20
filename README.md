# Calcium

<p style="text-align:center;">
  <a href="https://apps.apple.com/us/app/calcium-text-calculator/id6795935652?mt=12">
    <img class="appstore-badge" alt="Download Calcium on the App Store" src="https://twarge.com/img/app-store-badge.svg">
  </a>
</p>

<!-- site: docs/site/demo.html -->

- **Answers live in the text.** End a line with `=>` and the answer is written in after it as you type, and saved with the file. A document is plain Markdown, readable anywhere; Calcium opens Calca's `.calca` files too.
- **Units are arithmetic.** Convert with `in` (`100 ft in m`), define your own (`Helen = 1000 ships`), and let unknown ones cancel.
- **Exact numbers and algebra.** Rationals rather than floating point, symbolic simplification, complex numbers, equations solved for an unknown, and `±` uncertainty carried through, the same both ways or `±[+0.1, -0.05]`.
- **Plots** draw under their own line: `plot(sin(t), 0..2pi)`.
- **Prose is Markdown,** with headings, emphasis and links. Completions show each name's current value, and on iPhone, calculator keys sit above the keyboard.
- **On the Mac:** export to Typst, or typeset a PDF with [Typeset](https://twarge.com/typeset/); Compute Calcium in any app's Services menu; Quick Look previews; option-drag a number to scrub it.
- **Everywhere:** Shortcuts actions to evaluate text or convert it to Typst, and `mass of earth = #?` asks Apple Intelligence for the value, on device.

<div style="display:flex; flex-wrap:wrap; gap:1em; justify-content:center; align-items:flex-start; margin:1.5em 0;">
  <div style="flex:1 1 20em; max-width:30em;">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/Calcium-macOS-dark.avif">
      <img src="docs/screenshots/Calcium-macOS.avif" alt="Calcium on macOS: unit conversions, each answer written in after its arrow">
    </picture>
  </div>
  <div style="flex:1 1 13em; max-width:20em;">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/Calcium-Preferences-dark.avif">
      <img src="docs/screenshots/Calcium-Preferences.avif" alt="Calcium's Settings window on macOS">
    </picture>
  </div>
</div>

<div style="display:flex; flex-wrap:wrap; gap:1em; justify-content:center; align-items:flex-start; margin:1.5em 0;">
  <div style="flex:1 1 12em; max-width:16em;">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/Calcium-iPhone-dark.avif">
      <img src="docs/screenshots/Calcium-iPhone.avif" alt="The same document on iPhone">
    </picture>
  </div>
  <div style="flex:1 1 12em; max-width:16em;">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/Calcium-iPhone-Prefs-dark.avif">
      <img src="docs/screenshots/Calcium-iPhone-Prefs.avif" alt="Calcium's settings on iPhone, over the document">
    </picture>
  </div>
</div>

<div style="display:flex; flex-wrap:wrap; gap:1em; justify-content:center; align-items:flex-start; margin:1.5em 0;">
  <div style="flex:1 1 16em; max-width:24em;">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/Calcium-iPad-dark.avif">
      <img src="docs/screenshots/Calcium-iPad.avif" alt="The same document on iPad">
    </picture>
  </div>
  <div style="flex:1 1 16em; max-width:24em;">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/Calcium-iPad-Prefs-dark.avif">
      <img src="docs/screenshots/Calcium-iPad-Prefs.avif" alt="Calcium's settings on iPad, with the colour palette">
    </picture>
  </div>
</div>

Calcium needs macOS 27, or iOS and iPadOS 27, or later. The same engine also runs as a command-line tool, [`calcium`](https://github.com/twarge/calcium/tree/main/crates/calcium-cli), and in a [GTK editor for Linux](https://github.com/twarge/calcium/tree/main/apps/gtk).

To build Calcium or work on it, see [docs/development.md](https://github.com/twarge/calcium/blob/main/docs/development.md).
