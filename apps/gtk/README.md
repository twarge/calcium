# Calcium for Linux

The GTK 4 editor links directly to the Rust engine and uses its document
types without going through the C ABI or JSON. It has its own workspace
so you can run the main workspace’s tests without installing GTK.

On Linux, install `libgtk-4-dev` (Debian/Ubuntu) or `gtk4-devel` (Fedora)
alongside the Rust toolchain. Then build and run the editor.

```bash
cd apps/gtk
cargo build --release
./target/release/calcium-gtk
```

For development on macOS, run these commands from `apps/gtk`.

```bash
brew install gtk4
# libffi is keg-only, and the sandbox SDK libraries lack .pc files;
# point pkg-config at libffi and provide stubs for zlib/expat/bzip2 if
# your environment does not already.
export PKG_CONFIG_PATH="$(brew --prefix libffi)/lib/pkgconfig"
cargo build
```

## Editing

The editor evaluates each edit and replaces the answer after each `=>`.
It uses the Mac editor’s three rules for adjusting the caret. Delete an
arrow to remove its answer. Automatic edits bypass the undo stack as
irreversible actions, so Ctrl+Z undoes your typing.

- Return skips the answer and continues list markers.
- Ctrl+/ toggles comments on indented lines. Ctrl+] and Ctrl+[ indent and outdent.
- Ctrl+O opens a file. Ctrl+S saves it with answers. On open, the editor
  strips saved answers before recomputing them.

The engine identifies prose (grey), heading levels (scaled by depth),
comments, token colours and redefinitions (underlined). Inline Markdown
covers bold, italic, code spans, links and list markers.

## Differences from the Apple editors

GTK always evaluates inline, even when a refresh takes more than half a
frame. It still lacks completions, value scrubbing, prose spelling,
per-document view state, pinch zoom and the distraction-free chrome.

## Flatpak

`com.twarge.Calcium.json` packages the editor for Flathub; `data/` holds
the desktop file, AppStream metainfo, and icon. Publishing, from Linux:

1. Push the repository and tag a release (the manifest names `v0.1.0`).
2. `python3 flatpak-cargo-generator.py Cargo.lock -o cargo-sources.json`
   (from flathub/flatpak-builder-tools) so the sandboxed build works
   offline.
3. Test: `flatpak-builder --user --install build-dir com.twarge.Calcium.json`
4. Submit: fork `flathub/flathub`, add the manifest plus
   `cargo-sources.json` on a new branch, open the PR.
