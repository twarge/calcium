# Calcium

<p style="text-align:center;">
  <a href="https://apps.apple.com/us/app/calcium-text-calculator/id6795935652?mt=12">
    <img class="appstore-badge" alt="Download Calcium on the App Store" src="https://twarge.com/img/app-store-badge.svg">
  </a>
</p>

<!-- site: docs/site/demo.html -->

Calcium is a text calculator. Type `100 ft in m =>` and the answer appears after the arrow. Change the distance and Calcium updates the answer as you type. It saves the whole line in plain Markdown, so you can read it in any editor. Calcium also opens Calca’s `.calca` files.

- **Units.** Convert with `in` (`100 ft in m`) or define a unit yourself (`Helen = 1000 ships`). Even unknown units cancel in a ratio.
- **Arithmetic and algebra.** Calcium keeps fractions exact, simplifies symbolic expressions, handles complex numbers and solves equations for an unknown. It propagates uncertainty, whether symmetric (`±`) or asymmetric (`±[+0.1, -0.05]`).
- **Plots.** Type `plot(sin(t), 0..2pi)` to draw a chart just below the line.
- **Editing.** Use Markdown headings, emphasis and links alongside calculations. Completions show each name’s current value. On iPhone, calculator keys sit above the keyboard.

On the Mac, Option-drag a number to scrub its value. Preview files with Quick Look or choose **Compute Calcium** from another app’s Services menu. You can also export to Typst or typeset a PDF with [Typeset](https://twarge.com/typeset/).

Shortcuts can evaluate text or convert it to Typst. On devices with Apple Intelligence, type `mass of earth = #?` to ask for the value on device.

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

Calcium requires macOS 27, iOS 27 or iPadOS 27 or later. The same engine also runs as a command-line tool, [`calcium`](https://github.com/twarge/calcium/tree/main/crates/calcium-cli), and in a [GTK editor for Linux](https://github.com/twarge/calcium/tree/main/apps/gtk).

To build Calcium or work on it, see [docs/development.md](https://github.com/twarge/calcium/blob/main/docs/development.md).
