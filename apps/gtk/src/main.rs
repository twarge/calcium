//! The Linux editor: GTK 4 over the same engine, linked as a crate — no C
//! ABI, no JSON, the document layer's own types.
//!
//! The editing model is the Mac editor's, ported: answers live in the text
//! after each `=>`, spliced in as you type with the caret held still by the
//! same three-case adjustment; styling — prose, headings, comments, token
//! colours, inline Markdown — reapplies on every change from the engine's
//! own reports. Return steps over answers and continues list markers;
//! Ctrl+/ toggles comments, Ctrl+] and Ctrl+[ indent and outdent; Ctrl+O,
//! Ctrl+S open and save, answers materialised on disk.
//!
//! Not yet ported: completions, value scrubbing, prose spelling, per-file
//! view state, and the distraction-free chrome.

use calcium_core::doc::{self, BlockKind, TokenClass};
use gtk4 as gtk;
use gtk4::gio;
use gtk4::glib;
use gtk4::pango;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

fn main() -> glib::ExitCode {
    let app = gtk::Application::builder()
        .application_id("com.twarge.Calcium")
        .build();
    app.connect_activate(build_window);
    app.run()
}

struct Editor {
    buffer: gtk::TextBuffer,
    window: gtk::ApplicationWindow,
    /// True while our own splice edits run, so they are not mistaken for
    /// the user's and re-entered.
    splicing: Cell<bool>,
    /// One refresh per idle turn, however many change signals arrive.
    queued: Cell<bool>,
    // A deletion is valid only against its exact post-edit snapshot.
    pending_delete: Rc<RefCell<Option<(String, i32, i32)>>>,
    /// Shared with the file-dialog callbacks, which outlive the call.
    file: Rc<RefCell<Option<std::path::PathBuf>>>,
    /// The document as last opened or saved, answers stripped. Comparing
    /// the buffer against it — stripped the same way — is what "unsaved
    /// changes" means: answers come and go by themselves and are not edits.
    saved: Rc<RefCell<String>>,
}

fn build_window(app: &gtk::Application) {
    let buffer = gtk::TextBuffer::new(None);
    buffer.set_enable_undo(true);
    make_tags(&buffer);

    let view = gtk::TextView::with_buffer(&buffer);
    view.set_wrap_mode(gtk::WrapMode::WordChar);
    view.set_left_margin(16);
    view.set_right_margin(16);
    view.set_top_margin(14);
    view.set_bottom_margin(14);
    view.set_monospace(true);

    // Fira Code when installed; the family list falls back gracefully.
    let css = gtk::CssProvider::new();
    css.load_from_data("textview { font-family: \"Fira Code\", monospace; font-size: 12pt; }");
    gtk::style_context_add_provider_for_display(
        &gtk::gdk::Display::default().expect("display"),
        &css,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );

    let scroll = gtk::ScrolledWindow::builder().child(&view).build();

    let open_button = gtk::Button::from_icon_name("document-open-symbolic");
    open_button.set_tooltip_text(Some("Open (Ctrl+O)"));
    let save_button = gtk::Button::from_icon_name("document-save-symbolic");
    save_button.set_tooltip_text(Some("Save (Ctrl+S)"));
    let header = gtk::HeaderBar::new();
    // Native window controls where the platform has them — on macOS the
    // header bar gets real traffic lights (GTK 4.18+). Set by name so the
    // binding needs no 4.18 feature gate; absent property, nothing happens.
    if header.has_property("use-native-controls") {
        header.set_property("use-native-controls", true);
    }
    header.pack_start(&open_button);
    header.pack_start(&save_button);

    let window = gtk::ApplicationWindow::builder()
        .application(app)
        .title("Calcium")
        .default_width(900)
        .default_height(620)
        .child(&scroll)
        .build();
    window.set_titlebar(Some(&header));

    let editor = Rc::new(Editor {
        buffer: buffer.clone(),
        window: window.clone(),
        splicing: Cell::new(false),
        queued: Cell::new(false),
        pending_delete: Rc::default(),
        file: Rc::new(RefCell::new(None)),
        saved: Rc::new(RefCell::new(doc::strip_answers(STARTER))),
    });

    let ed = editor.clone();
    buffer.connect_delete_range(move |buffer, from, to| {
        if ed.splicing.get() {
            return;
        }
        let removed = buffer.text(from, to, true);
        // Finding an arrow parses the document, so first rule out the
        // deletions that hold no part of one.
        *ed.pending_delete.borrow_mut() = if removed.contains(['=', '>', '⇒']) {
            arrow_deletion(&ed.text(), from.offset(), to.offset())
        } else {
            None
        };
    });

    let ed = editor.clone();
    buffer.connect_changed(move |_| {
        if ed.splicing.get() || ed.queued.replace(true) {
            return;
        }
        let ed = ed.clone();
        glib::idle_add_local_once(move || {
            ed.queued.set(false);
            ed.refresh();
        });
    });

    let ed = editor.clone();
    open_button.connect_clicked(move |_| ed.open());
    let ed = editor.clone();
    save_button.connect_clicked(move |_| ed.save());

    let keys = gtk::EventControllerKey::new();
    let ed = editor.clone();
    keys.connect_key_pressed(move |_, key, _, state| ed.key_pressed(key, state));
    view.add_controller(keys);

    // Closing with unsaved changes asks first. The request is declined
    // while the question is up; "Discard" then destroys the window, which
    // does not ask again.
    let ed = editor.clone();
    window.connect_close_request(move |window| {
        if !ed.is_dirty() {
            return glib::Propagation::Proceed;
        }
        let window = window.clone();
        ed.confirm_discard(move || window.destroy());
        glib::Propagation::Stop
    });

    buffer.set_text(STARTER);
    window.present();
    view.grab_focus();
}

impl Editor {
    // MARK: The core loop

    fn text(&self) -> String {
        self.buffer
            .text(&self.buffer.start_iter(), &self.buffer.end_iter(), true)
            .to_string()
    }

    fn caret(&self) -> i32 {
        self.buffer.iter_at_mark(&self.buffer.get_insert()).offset()
    }

    /// Evaluate, splice the answers into the text, restyle. The engine
    /// ignores whatever already follows a `=>`, so the buffer goes over
    /// as-is.
    fn refresh(&self) {
        let text = self.text();
        let text = match self.pending_delete.take() {
            Some((snapshot, from, to)) if snapshot == text => {
                self.splicing.set(true);
                self.buffer.delete(
                    &mut self.buffer.iter_at_offset(from),
                    &mut self.buffer.iter_at_offset(to),
                );
                self.splicing.set(false);
                self.text()
            }
            _ => text,
        };
        let answers = doc::evaluate(&text).answers;

        // Work in character offsets, the buffer's own coordinate.
        let lines: Vec<(i32, String)> = line_table(&text);
        let mut edits: Vec<(i32, i32, String)> = Vec::new();

        for answer in &answers {
            let Some((start, body)) = lines.get(answer.line) else {
                continue;
            };
            // The engine's own range for this answer, in bytes of the line
            // — never a search for `=>`, which a string literal can hold
            // and a second statement can repeat.
            let (from_byte, to_byte) = answer.span;
            let Some(existing) = body.get(from_byte..to_byte) else {
                continue;
            };
            let from = start + body[..from_byte].chars().count() as i32;
            let to = from + existing.chars().count() as i32;
            let replacement = if answer.text.is_empty() {
                String::new()
            } else {
                format!(" {}", answer.text)
            };
            if existing != replacement {
                edits.push((from, to, replacement));
            }
        }
        let mut caret = self.caret();
        let mut anchor = self
            .buffer
            .iter_at_mark(&self.buffer.selection_bound())
            .offset();
        let selected = anchor != caret;
        if !edits.is_empty() {
            self.splicing.set(true);
            // Answers are not the author's edits; keep them off the stack.
            self.buffer.begin_irreversible_action();
            edits.sort_by_key(|edit| std::cmp::Reverse(edit.0));
            for (from, to, replacement) in &edits {
                let mut start = self.buffer.iter_at_offset(*from);
                let mut end = self.buffer.iter_at_offset(*to);
                self.buffer.delete(&mut start, &mut end);
                let mut at = self.buffer.iter_at_offset(*from);
                self.buffer.insert(&mut at, replacement);
                let len = replacement.chars().count() as i32;
                caret = adjust(caret, *from, *to, len, selected);
                anchor = adjust(anchor, *from, *to, len, selected);
            }
            self.buffer.end_irreversible_action();
            let total = self.buffer.char_count();
            self.buffer.select_range(
                &self.buffer.iter_at_offset(caret.clamp(0, total)),
                &self.buffer.iter_at_offset(anchor.clamp(0, total)),
            );
            self.splicing.set(false);
        }

        self.restyle(&answers);
    }

    /// Tags only, never characters.
    fn restyle(&self, answers: &[doc::Answer]) {
        let text = self.text();
        self.buffer
            .remove_all_tags(&self.buffer.start_iter(), &self.buffer.end_iter());
        let parsed = doc::ParsedDocument::parse(&text);
        let info = parsed.line_info();
        let tokens = parsed.tokens();
        // Where the answers sit in the text as it is now, after the splice:
        // parsed afresh, and paired in order with what was just evaluated.
        let mut answer_spans: HashMap<usize, Vec<(usize, usize, bool)>> = HashMap::new();
        for (slot, answer) in parsed.slots().zip(answers) {
            if slot.line == answer.line {
                answer_spans.entry(slot.line).or_default().push((
                    slot.start,
                    slot.end,
                    answer.is_error,
                ));
            }
        }

        for (index, line) in text.lines().enumerate() {
            let Some(meta) = info.get(index) else {
                continue;
            };
            let chars = line.chars().count() as i32;
            match meta.kind {
                BlockKind::Heading => {
                    let tag = match meta.heading_level.unwrap_or(1) {
                        0 | 1 => "h1",
                        2 => "h2",
                        _ => "h3",
                    };
                    self.tag_line(tag, index, 0, chars, line);
                }
                BlockKind::Prose => {
                    self.tag_line("prose", index, 0, chars, line);
                    self.style_markdown(index, line);
                }
                BlockKind::Code => {
                    if let Some(spans) = tokens.get(index) {
                        for span in spans {
                            let name = match span.class {
                                TokenClass::Number => "num",
                                TokenClass::Str => "str",
                                TokenClass::Operator => "op",
                                TokenClass::Keyword | TokenClass::Directive => "kw",
                                TokenClass::Function => "fn",
                                TokenClass::Definition => "def",
                                TokenClass::Name => continue,
                            };
                            self.tag_utf16(
                                name,
                                index,
                                span.offset,
                                span.offset + span.length,
                                line,
                            );
                        }
                    }
                    if let Some(comment) = meta.comment {
                        self.tag_utf16("comment", index, comment, utf16_len(line), line);
                    }
                    if let Some((at, len)) = meta.redefines {
                        let tag = match meta.overwrites {
                            Some(_) => "overwrite",
                            None => "redef",
                        };
                        self.tag_utf16(tag, index, at, at + len, line);
                    }
                    for &(from, to, is_error) in answer_spans.get(&index).into_iter().flatten() {
                        let (Some(head), Some(body)) = (line.get(..from), line.get(from..to))
                        else {
                            continue;
                        };
                        let from = head.chars().count() as i32;
                        self.tag_line(
                            if is_error { "err" } else { "answer" },
                            index,
                            from,
                            from + body.chars().count() as i32,
                            line,
                        );
                    }
                }
                BlockKind::Raw => {
                    // A fence's verbatim markup: monospace, set back like a
                    // comment, no token colours — the engine does not read it.
                    self.tag_line("comment", index, 0, chars, line);
                }
            }
        }
    }

    /// Inline Markdown on a prose line, the Mac rules: marks visible but
    /// stepped back, emphasis not reaching inside code spans.
    fn style_markdown(&self, index: usize, line: &str) {
        use std::sync::OnceLock;
        static CODE: OnceLock<regex::Regex> = OnceLock::new();
        static BOLD: OnceLock<regex::Regex> = OnceLock::new();
        static ITALIC: OnceLock<regex::Regex> = OnceLock::new();
        static LINK: OnceLock<regex::Regex> = OnceLock::new();
        static MARKER: OnceLock<regex::Regex> = OnceLock::new();
        let code = CODE.get_or_init(|| regex::Regex::new(r"`[^`\n]+`").unwrap());
        let bold = BOLD.get_or_init(|| regex::Regex::new(r"\*\*[^*\n]+\*\*").unwrap());
        let italic = ITALIC
            .get_or_init(|| regex::Regex::new(r"(^|[\s(])(_[^_\n]+_)($|[\s).,;:!?])").unwrap());
        let link = LINK.get_or_init(|| regex::Regex::new(r"\[[^\]\n]+\]\([^)\s]+\)").unwrap());
        let marker = MARKER.get_or_init(|| regex::Regex::new(r"^\s*(?:[-*>]|\d+\.)\s").unwrap());

        let to_chars = |byte: usize| line[..byte].chars().count() as i32;
        if let Some(m) = marker.find(line) {
            self.tag_line("dim", index, to_chars(m.start()), to_chars(m.end()), line);
        }
        let mut code_spans: Vec<(usize, usize)> = Vec::new();
        for m in code.find_iter(line) {
            code_spans.push((m.start(), m.end()));
            self.tag_line("mono", index, to_chars(m.start()), to_chars(m.end()), line);
            self.tag_line(
                "dim",
                index,
                to_chars(m.start()),
                to_chars(m.start()) + 1,
                line,
            );
            self.tag_line("dim", index, to_chars(m.end()) - 1, to_chars(m.end()), line);
        }
        let outside = |s: usize, e: usize| !code_spans.iter().any(|(cs, ce)| s < *ce && e > *cs);
        for m in bold.find_iter(line) {
            if !outside(m.start(), m.end()) {
                continue;
            }
            self.tag_line("bold", index, to_chars(m.start()), to_chars(m.end()), line);
            self.tag_line(
                "dim",
                index,
                to_chars(m.start()),
                to_chars(m.start()) + 2,
                line,
            );
            self.tag_line("dim", index, to_chars(m.end()) - 2, to_chars(m.end()), line);
        }
        for c in italic.captures_iter(line) {
            let m = c.get(2).unwrap();
            if !outside(m.start(), m.end()) {
                continue;
            }
            self.tag_line(
                "italic",
                index,
                to_chars(m.start()),
                to_chars(m.end()),
                line,
            );
            self.tag_line(
                "dim",
                index,
                to_chars(m.start()),
                to_chars(m.start()) + 1,
                line,
            );
            self.tag_line("dim", index, to_chars(m.end()) - 1, to_chars(m.end()), line);
        }
        for m in link.find_iter(line) {
            if outside(m.start(), m.end()) {
                self.tag_line("link", index, to_chars(m.start()), to_chars(m.end()), line);
            }
        }
    }

    fn tag_line(&self, tag: &str, line: usize, from: i32, to: i32, body: &str) {
        let chars = body.chars().count() as i32;
        let (from, to) = (from.clamp(0, chars), to.clamp(0, chars));
        if from >= to {
            return;
        }
        let Some(start) = self.buffer.iter_at_line_offset(line as i32, from) else {
            return;
        };
        let Some(end) = self.buffer.iter_at_line_offset(line as i32, to) else {
            return;
        };
        self.buffer.apply_tag_by_name(tag, &start, &end);
    }

    /// The engine reports UTF-16 offsets — what Apple's text views count.
    /// GTK counts characters; convert against the line's own text.
    fn tag_utf16(&self, tag: &str, line_index: usize, from: usize, to: usize, line: &str) {
        self.tag_line(
            tag,
            line_index,
            utf16_to_chars(line, from),
            utf16_to_chars(line, to),
            line,
        );
    }

    // MARK: Keys

    fn key_pressed(&self, key: gtk::gdk::Key, state: gtk::gdk::ModifierType) -> glib::Propagation {
        let ctrl = state.contains(gtk::gdk::ModifierType::CONTROL_MASK);
        if ctrl {
            match key {
                gtk::gdk::Key::o => {
                    self.open();
                    return glib::Propagation::Stop;
                }
                gtk::gdk::Key::s => {
                    self.save();
                    return glib::Propagation::Stop;
                }
                gtk::gdk::Key::slash => {
                    self.transform_lines(toggled_comment);
                    return glib::Propagation::Stop;
                }
                gtk::gdk::Key::bracketright => {
                    self.transform_lines(|l| (!l.is_empty()).then(|| format!("    {l}")));
                    return glib::Propagation::Stop;
                }
                gtk::gdk::Key::bracketleft => {
                    self.transform_lines(outdented);
                    return glib::Propagation::Stop;
                }
                _ => {}
            }
        }
        if key == gtk::gdk::Key::Return && !ctrl {
            return self.return_pressed();
        }
        glib::Propagation::Proceed
    }

    /// Return steps over an answer rather than through it, and continues
    /// Markdown list markers — the Mac editor's rules.
    fn return_pressed(&self) -> glib::Propagation {
        let text = self.text();
        let caret = self.caret();
        let lines = line_table(&text);
        let parsed = doc::ParsedDocument::parse(&text);
        let info = parsed.line_info();
        let Some(index) = lines
            .iter()
            .position(|(s, b)| caret >= *s && caret <= s + b.chars().count() as i32)
        else {
            return glib::Propagation::Proceed;
        };
        let (start, body) = &lines[index];

        // Over the answer: caret between `=>` and line end moves to the end
        // first, then the newline lands there.
        for slot in parsed.slots().filter(|slot| slot.line == index) {
            let after_arrow = start + body[..slot.start].chars().count() as i32;
            let answer_end = start + body[..slot.end].chars().count() as i32;
            let line_end = start + body.chars().count() as i32;
            if caret >= after_arrow && caret < answer_end {
                self.buffer
                    .place_cursor(&self.buffer.iter_at_offset(line_end));
                self.buffer.insert_at_cursor("\n");
                return glib::Propagation::Stop;
            }
        }

        // List continuation on prose lines.
        if info.get(index).map(|m| m.kind) == Some(BlockKind::Prose) {
            let re = regex::Regex::new(r"^(\s*)([-*>]|\d+\.)( +)").unwrap();
            if let Some(c) = re.captures(body) {
                let marker_chars = body[..c.get(0).unwrap().end()].chars().count() as i32;
                if caret >= start + marker_chars {
                    if c.get(0).unwrap().end() == body.len() {
                        // Empty item: the marker goes, the newline does not.
                        let mut s = self.buffer.iter_at_offset(*start);
                        let mut e = self.buffer.iter_at_offset(start + marker_chars);
                        self.buffer.delete(&mut s, &mut e);
                        return glib::Propagation::Stop;
                    }
                    let bullet = c.get(2).unwrap().as_str();
                    let next = bullet
                        .strip_suffix('.')
                        .and_then(|n| n.parse::<u64>().ok())
                        .and_then(|n| n.checked_add(1))
                        .map(|n| format!("{n}."))
                        .unwrap_or_else(|| bullet.to_string());
                    let marker = format!("\n{}{}{}", &c[1], next, &c[3]);
                    self.buffer.insert_at_cursor(&marker);
                    return glib::Propagation::Stop;
                }
            }
        }
        glib::Propagation::Proceed
    }

    /// Applies a per-line rewrite to every line the selection touches.
    fn transform_lines(&self, transform: fn(&str) -> Option<String>) {
        let (from, to) = match self.buffer.selection_bounds() {
            Some((s, e)) => (s.offset(), e.offset()),
            None => (self.caret(), self.caret()),
        };
        let text = self.text();
        let lines = line_table(&text);
        let mut replacement: Vec<String> = Vec::new();
        let mut span: Option<(i32, i32)> = None;
        for (start, body) in &lines {
            let end = start + body.chars().count() as i32;
            if end < from || *start > to {
                continue;
            }
            span = Some(match span {
                None => (*start, end),
                Some((s, _)) => (s, end),
            });
            replacement.push(transform(body).unwrap_or_else(|| body.clone()));
        }
        let Some((span_start, span_end)) = span else {
            return;
        };
        let replacement = replacement.join("\n");
        let mut s = self.buffer.iter_at_offset(span_start);
        let mut e = self.buffer.iter_at_offset(span_end);
        self.buffer.delete(&mut s, &mut e);
        let mut at = self.buffer.iter_at_offset(span_start);
        self.buffer.insert(&mut at, &replacement);
        self.buffer.select_range(
            &self.buffer.iter_at_offset(span_start),
            &self
                .buffer
                .iter_at_offset(span_start + replacement.chars().count() as i32),
        );
    }

    // MARK: Files

    /// Whether the buffer differs from what was last opened or saved.
    fn is_dirty(&self) -> bool {
        doc::strip_answers(&self.text()) != *self.saved.borrow()
    }

    /// Runs `then` at once if nothing is unsaved; otherwise asks, and runs
    /// it only if the user chooses to discard the changes.
    fn confirm_discard(&self, then: impl FnOnce() + 'static) {
        if !self.is_dirty() {
            then();
            return;
        }
        let dialog = gtk::AlertDialog::builder()
            .modal(true)
            .message("Discard unsaved changes?")
            .detail("This document has changes that have not been saved.")
            .buttons(["Cancel", "Discard"])
            .cancel_button(0)
            .default_button(0)
            .build();
        dialog.choose(Some(&self.window), gio::Cancellable::NONE, move |choice| {
            if matches!(choice, Ok(1)) {
                then();
            }
        });
    }

    fn open(&self) {
        let window = self.window.clone();
        let buffer = self.buffer.clone();
        let pending = self.pending_delete.clone();
        let this_file = self.file.clone();
        let saved = self.saved.clone();
        // Opening replaces the buffer, so unsaved changes are asked about
        // before the file dialog appears.
        self.confirm_discard(move || {
            let dialog = gtk::FileDialog::new();
            let parent = window.clone();
            dialog.open(Some(&parent), gio::Cancellable::NONE, move |result| {
                let Ok(file) = result else { return };
                let Some(path) = file.path() else { return };
                let contents = match std::fs::read_to_string(&path) {
                    Ok(contents) => contents,
                    Err(err) => {
                        report(&window, "The document could not be opened", &path, &err);
                        return;
                    }
                };
                // The buffer holds the document answer-free; the refresh that
                // set_text triggers writes fresh answers straight back in.
                let stripped = doc::strip_answers(&contents);
                buffer.set_text(&stripped);
                pending.take();
                *saved.borrow_mut() = stripped;
                *this_file.borrow_mut() = Some(path);
            });
        });
    }

    fn save(&self) {
        let existing = self.file.borrow().clone();
        if let Some(path) = existing {
            self.write_to(&path);
            return;
        }
        let dialog = gtk::FileDialog::new();
        dialog.set_initial_name(Some("Untitled.calcium"));
        let window = self.window.clone();
        let parent = self.window.clone();
        let text = self.text();
        let this_file = self.file.clone();
        let saved = self.saved.clone();
        dialog.save(Some(&parent), gio::Cancellable::NONE, move |result| {
            let Ok(file) = result else { return };
            let Some(path) = file.path() else { return };
            // The path becomes this document's only once the write worked:
            // adopting it regardless made every later save fail in silence.
            match save_document(&path, &text) {
                Ok(()) => {
                    *saved.borrow_mut() = doc::strip_answers(&text);
                    *this_file.borrow_mut() = Some(path);
                }
                Err(err) => report(&window, "The document could not be saved", &path, &err),
            }
        });
    }

    fn write_to(&self, path: &std::path::Path) {
        let text = self.text();
        match save_document(path, &text) {
            Ok(()) => *self.saved.borrow_mut() = doc::strip_answers(&text),
            Err(err) => report(&self.window, "The document could not be saved", path, &err),
        }
    }
}

/// Tells the user a file operation failed, and why. A save that fails
/// without a word reads as a save that worked.
fn report(
    window: &gtk::ApplicationWindow,
    message: &str,
    path: &std::path::Path,
    err: &impl std::fmt::Display,
) {
    gtk::AlertDialog::builder()
        .modal(true)
        .message(message)
        .detail(format!("{}: {err}", path.display()))
        .build()
        .show(Some(window));
}

/// Use GIO's safe replacement path and retain the existing file's metadata.
fn save_document(path: &std::path::Path, text: &str) -> Result<(), glib::Error> {
    gio::File::for_path(path)
        .replace_contents(
            materialized(text).as_bytes(),
            None,
            false,
            gio::FileCreateFlags::NONE,
            gio::Cancellable::NONE,
        )
        .map(|_| ())
}

/// A deletion that takes an arrow, or part of one, takes the rest of its
/// answer too: left behind, that would read as the author's own text. If a
/// paste or another edit follows, the snapshot no longer matches.
fn arrow_deletion(text: &str, from: i32, to: i32) -> Option<(String, i32, i32)> {
    let lines = line_table(text);
    for slot in doc::answer_slot_list(text) {
        let (offset, line) = lines.get(slot.line)?;
        let at = |byte| offset + line[..byte].chars().count() as i32;
        if slot.end > slot.start
            && from < at(slot.start)
            && to > at(slot.arrow)
            && to < at(slot.end)
        {
            let snapshot = text
                .chars()
                .take(from as usize)
                .chain(text.chars().skip(to as usize))
                .collect();
            return Some((snapshot, from, from + at(slot.end) - to));
        }
    }
    None
}

/// On disk a document carries its answers, and ends with a newline.
fn materialized(text: &str) -> String {
    let mut on_disk = doc::rewrite(text);
    if !on_disk.is_empty() && !on_disk.ends_with('\n') {
        on_disk.push('\n');
    }
    on_disk
}

/// Each line's starting character offset and body.
fn line_table(text: &str) -> Vec<(i32, String)> {
    let mut lines = Vec::new();
    let mut offset: i32 = 0;
    for line in text.split('\n') {
        lines.push((offset, line.to_string()));
        offset += line.chars().count() as i32 + 1;
    }
    lines
}

/// The caret across one splice: at or before the edit, unchanged — the
/// answer lands after it; inside, clamped — backspace reads as a step left;
/// past it, shifted.
fn adjust(caret: i32, from: i32, to: i32, new_len: i32, selected: bool) -> i32 {
    if caret <= from {
        caret
    } else if caret < to || (!selected && caret == to) {
        from + (caret - from).min(new_len)
    } else {
        caret + new_len - (to - from)
    }
}

fn utf16_len(line: &str) -> usize {
    line.encode_utf16().count()
}

/// UTF-16 offset (the engine's coordinate) to character offset (GTK's).
fn utf16_to_chars(line: &str, target: usize) -> i32 {
    let mut units = 0;
    for (count, c) in line.chars().enumerate() {
        if units >= target {
            return count as i32;
        }
        units += c.len_utf16();
    }
    line.chars().count() as i32
}

fn toggled_comment(line: &str) -> Option<String> {
    let indent: String = line
        .chars()
        .take_while(|c| *c == ' ' || *c == '\t')
        .collect();
    if indent.is_empty() || indent.chars().count() == line.chars().count() {
        return None;
    }
    let rest = &line[indent.len()..];
    if let Some(stripped) = rest.strip_prefix("# ") {
        Some(format!("{indent}{stripped}"))
    } else if let Some(stripped) = rest.strip_prefix('#') {
        Some(format!("{indent}{stripped}"))
    } else {
        Some(format!("{indent}# {rest}"))
    }
}

fn outdented(line: &str) -> Option<String> {
    if let Some(rest) = line.strip_prefix('\t') {
        return Some(rest.to_string());
    }
    let spaces = line.chars().take_while(|c| *c == ' ').count().min(4);
    (spaces > 0).then(|| line[spaces..].to_string())
}

fn make_tags(buffer: &gtk::TextBuffer) {
    let tag = |name: &str| {
        let t = gtk::TextTag::new(Some(name));
        buffer.tag_table().add(&t);
        t
    };
    // Mid-tone colours that read on both light and dark themes.
    let prose = tag("prose");
    prose.set_foreground(Some("#8b8b90"));
    for (name, scale) in [("h1", 1.6), ("h2", 1.35), ("h3", 1.15)] {
        let t = tag(name);
        t.set_scale(scale);
        t.set_weight(700);
    }
    tag("comment").set_foreground(Some("#6d87a5"));
    tag("answer").set_foreground(Some("#8b8b90"));
    tag("err").set_foreground(Some("#e05252"));
    tag("num").set_foreground(Some("#3f8fe8"));
    tag("str").set_foreground(Some("#b08040"));
    tag("kw").set_foreground(Some("#a86ae0"));
    tag("fn").set_foreground(Some("#e0609f"));
    tag("def").set_foreground(Some("#2aa79a"));
    tag("op").set_foreground(Some("#8b8b90"));
    // A name taken over: wavy for the document's own, solid for a built-in.
    for (name, underline) in [
        ("redef", pango::Underline::Error),
        ("overwrite", pango::Underline::Single),
    ] {
        let t = tag(name);
        t.set_underline(underline);
        t.set_underline_rgba(Some(&gtk::gdk::RGBA::new(0.9, 0.54, 0.0, 1.0)));
    }
    tag("bold").set_weight(700);
    tag("italic").set_style(pango::Style::Italic);
    tag("mono").set_family(Some("Fira Code, monospace"));
    tag("dim").set_foreground(Some("#a0a0a4"));
    tag("link").set_foreground(Some("#3f8fe8"));
}

const STARTER: &str = r#"# Calcium

Write math expressions and use `=>` to see the answer.

    1 + 2 =>

Odd units!

    walking speed = 1 mph
    walking speed in furlongs/fortnight
        =>

_Unknown_ units **cancel**!

    burrito length = 1 ft / burrito
    burrito cost = 8 USD / burrito
    1 mile / burrito length * burrito cost in kEUR =>
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_fixtures() {
        for row in include_str!("../../../tests/editor/selection.tsv")
            .lines()
            .filter(|l| !l.starts_with('#'))
        {
            let n: Vec<i32> = row.split_whitespace().map(|s| s.parse().unwrap()).collect();
            let moved = |p| adjust(p, n[0], n[1], n[2], n[3] != n[4]);
            assert_eq!((moved(n[3]), moved(n[4])), (n[5], n[6]));
        }
    }

    #[test]
    fn arrow_removal_is_local_to_the_actual_edit() {
        assert_eq!(
            arrow_deletion("🧮\n2+2 => 4; 3+3 ⇒ 6", 7, 8),
            Some(("🧮\n2+2 = 4; 3+3 ⇒ 6".into(), 7, 9))
        );
        // Any deletion that takes the arrow, however much else it takes.
        for (from, to, kept) in [
            (2, 6, "2+ 4"),
            (4, 7, "2+2 4"),
            (0, 6, " 4"),
            (4, 5, "2+2 > 4"),
        ] {
            let end = from + 8 - to;
            assert_eq!(
                arrow_deletion("2+2 => 4", from, to),
                Some((kept.into(), from, end))
            );
        }
        assert!(arrow_deletion("2+2 => 4", 0, 8).is_none());
        assert!(arrow_deletion("2+2 => 4", 0, 4).is_none());
        assert!(arrow_deletion("2+2 =>", 4, 5).is_none());
        assert!(arrow_deletion("Chapter 4", 7, 8).is_none());
    }

    #[test]
    fn save_replaces_an_existing_document() {
        let path =
            std::env::temp_dir().join(format!("calcium-save-{}.calcium", std::process::id()));
        std::fs::File::create_new(&path).unwrap();
        save_document(&path, "2+2 => 999").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "2+2 => 4\n");
        std::fs::remove_file(path).unwrap();
    }
}
