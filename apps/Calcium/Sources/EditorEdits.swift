import Foundation

enum MarkdownCommands {
    /// What Return should do about a Markdown list on the caret's line.
    enum ListAction {
        case `continue`(String)
        case terminate(NSRange)
        case none
    }

    private static let listContinuationRegex = try! NSRegularExpression(
        pattern: "^(\\s*)([-*>]|\\d+\\.)( +)")

    static func listContinuation(at caret: Int, in text: NSString, isProse: (Int) -> Bool) -> ListAction {
        let index = lineNumber(at: caret, in: text)
        var lineStart = 0
        var contentsEnd = 0
        text.getEngineLineStart(
            &lineStart, end: nil, contentsEnd: &contentsEnd,
            for: NSRange(location: caret, length: 0))
        let line = text.substring(
            with: NSRange(location: lineStart, length: contentsEnd - lineStart))
        let full = NSRange(location: 0, length: (line as NSString).length)
        guard let match = Self.listContinuationRegex.firstMatch(in: line, range: full),
              caret >= lineStart + match.range.length
        else { return .none }
        if match.range.length == full.length {
            // A bare marker such as "- " can parse as an operator. Keep
            // the list context supplied by the preceding prose item.
            if !isProse(index) {
                guard index > 0, isProse(index - 1) else { return .none }
                let previous = text.engineLineRanges()[index - 1]
                guard listContinuationRegex.firstMatch(in: text.substring(with: previous),
                    range: NSRange(location: 0, length: previous.length)) != nil
                else { return .none }
            }
            return .terminate(NSRange(location: lineStart, length: full.length))
        }
        guard isProse(index) else { return .none }
        let bullet = (line as NSString).substring(with: match.range(at: 2))
        let next = Int(bullet.dropLast()).flatMap { $0 < Int.max ? $0 : nil }.map { "\($0 + 1)." } ?? bullet
        let indent = (line as NSString).substring(with: match.range(at: 1))
        let gap = (line as NSString).substring(with: match.range(at: 3))
        return .continue(indent + next + gap)
    }

    /// Which line a character offset sits on, counting newlines before it.
    static func lineNumber(at location: Int, in text: NSString) -> Int {
        var lineStart = 0
        text.getEngineLineStart(
            &lineStart, end: nil, contentsEnd: nil,
            for: NSRange(location: min(location, text.length), length: 0))
        return text.substring(to: lineStart).components(separatedBy: "\n").count - 1
    }

    /// UTF-16 offset at which line `index` starts. Past the last real
    /// line — the caret after a trailing newline — it is the text's end.
    static func startOfLine(_ index: Int, in text: NSString) -> Int {
        let lines = text.engineLineRanges()
        return lines.indices.contains(index) ? lines[index].location : text.length
    }

    /// The identifier being typed at the caret: its range and text, or
    /// nil when the caret is not at the end of a word.
    static func wordPrefix(at caret: Int, in text: NSString) -> (NSRange, String)? {
        guard caret > 0, caret <= text.length else { return nil }
        let isWord = { (unit: unichar) -> Bool in
            guard let scalar = Unicode.Scalar(unit) else { return false }
            let ch = Character(scalar)
            return ch.isLetter || ch.isNumber || ch == "_"
        }
        // Mid-word completion would replace text the author can see to
        // the right of the caret; only offer at the word's end.
        if caret < text.length, isWord(text.character(at: caret)) { return nil }
        var start = caret
        while start > 0, isWord(text.character(at: start - 1)) {
            start -= 1
        }
        guard start < caret else { return nil }
        let word = text.substring(with: NSRange(location: start, length: caret - start))
        guard let first = word.first, first.isLetter || first == "_" else { return nil }
        return (NSRange(location: start, length: caret - start), word)
    }


    /// Sets, switches, or removes a `#` heading prefix. Only unindented
    /// lines: an indented `#` is a comment, Toggle Comment's territory.
    /// The same level again takes the heading off; blank lines pass.
    static func toggledHeading(_ line: String, level: Int) -> String? {
        guard let first = line.first, first != " ", first != "\t" else { return nil }
        let existing = line.prefix { $0 == "#" }
        let rest = line.dropFirst(existing.count).drop { $0 == " " }
        if existing.count == level { return String(rest) }
        return String(repeating: "#", count: level) + " " + rest
    }

    /// Adds or removes a leading `> `, at the very start even on an
    /// indented line: that is what reads as a quote, and a quoted
    /// calculation stops computing — which is what quoting is for.
    static func toggledQuote(_ line: String) -> String? {
        if line.hasPrefix("> ") { return String(line.dropFirst(2)) }
        if line.hasPrefix(">") { return String(line.dropFirst(1)) }
        return line.isEmpty ? nil : "> " + line
    }

    /// If the line is indented and stays one, comments or uncomments it.
    /// Unindented lines are left alone: a leading `#` there is a heading.
    static func toggledComment(_ line: String) -> String? {
        let indent = String(line.prefix { $0 == " " || $0 == "\t" })
        guard !indent.isEmpty, indent.count < line.count else { return nil }
        let rest = String(line.dropFirst(indent.count))
        if rest.hasPrefix("# ") { return indent + String(rest.dropFirst(2)) }
        if rest.hasPrefix("#") { return indent + String(rest.dropFirst(1)) }
        return indent + "# " + rest
    }

    /// Where a text offset lands after per-line rewrites: the same
    /// column relative to the text that moved, so an indent carries the
    /// caret four columns right, and an outdent that removes the very
    /// space the caret sat in pins it to the line start.
    static func carried(
        _ offset: Int, span: NSRange, from old: [String], to new: [String]
    ) -> Int {
        var oldStart = span.location
        var newStart = span.location
        for (before, after) in zip(old, new) {
            let oldLength = (before as NSString).length
            let newLength = (after as NSString).length
            if offset <= oldStart + oldLength {
                let column = offset - oldStart + newLength - oldLength
                return newStart + min(max(column, 0), newLength)
            }
            oldStart += oldLength + 1
            newStart += newLength + 1
        }
        return newStart
    }

    static func transform(
        _ text: NSString, selection: NSRange, selectBlock: Bool,
        using transform: (String) -> String?
    ) -> (range: NSRange, replacement: String, selection: NSRange)? {
        let span = text.engineLineRange(for: selection)
        let block = text.substring(with: span)
        let endsWithNewline = block.hasSuffix("\n")
        var lines = block.components(separatedBy: "\n")
        if endsWithNewline { lines.removeLast() }
        let rewritten = lines.map { transform($0) ?? $0 }
        var replacement = rewritten.joined(separator: "\n")
        if endsWithNewline { replacement.append("\n") }
        guard replacement != block else { return nil }
        if selectBlock {
            let kept = replacement.utf16.count - (endsWithNewline ? 1 : 0)
            return (span, replacement, NSRange(location: span.location, length: max(0, kept)))
        }
        let start = carried(selection.location, span: span, from: lines, to: rewritten)
        let end = carried(NSMaxRange(selection), span: span, from: lines, to: rewritten)
        return (span, replacement, NSRange(location: start, length: max(0, end - start)))
    }
}

enum AnswerSplicer {
    typealias Edit = (range: NSRange, replacement: String)

    /// Return skips an answer only when the caret is inside that slot.
    static func returnDestination(
        at caret: Int, in source: String, slots: (String) -> [AnswerSlot]
    ) -> Int? {
        let text = source as NSString
        guard caret >= 0, caret <= text.length else { return nil }
        let index = MarkdownCommands.lineNumber(at: caret, in: text)
        let lines = text.engineLineRanges()
        guard lines.indices.contains(index) else { return nil }
        let line = lines[index]
        let column = caret - line.location
        guard slots(source).contains(where: {
            $0.line == index && $0.start <= column && column < $0.end
        }) else { return nil }
        return NSMaxRange(line)
    }

    /// A deletion that takes an arrow, or part of one, takes the rest of its
    /// answer too: left behind, that would read as the author's own text. Nil
    /// for any other, including one that already reaches the answer's end.
    /// Whole-line replacements, pasted prose and document loads never consult
    /// a previous answer.
    static func deletion(
        _ range: NSRange, in source: String, slots: (String) -> [AnswerSlot]
    ) -> NSRange? {
        let text = source as NSString
        // Asking for the slots parses the document, so first rule out the
        // deletions that hold no part of an arrow.
        guard range.length > 0, range.location <= text.length - range.length,
              text.rangeOfCharacter(from: CharacterSet(charactersIn: "=>⇒"), range: range)
                  .location != NSNotFound else { return nil }
        let lines = text.engineLineRanges()
        for slot in slots(source) where lines.indices.contains(slot.line) && slot.end > slot.start {
            let line = lines[slot.line]
            let end = line.location + slot.end
            guard slot.end <= line.length, range.location < line.location + slot.start,
                  NSMaxRange(range) > line.location + slot.arrow, NSMaxRange(range) < end
            else { continue }
            return NSRange(location: range.location, length: end - range.location)
        }
        return nil
    }

    static func edits(_ answers: [Answer], in text: NSString) -> [Edit] {
        let lines = text.engineLineRanges()
        return answers.compactMap { answer -> Edit? in
            guard lines.indices.contains(answer.line),
                  let range = answer.range(on: lines[answer.line]),
                  text.substring(with: range) != answer.replacement else { return nil }
            return (range, answer.replacement)
        }.sorted { $0.range.location > $1.range.location }
    }

    static func adjust(_ selection: NSRange, for edit: Edit) -> NSRange {
        let start = edit.range.location
        let end = NSMaxRange(edit.range)
        let length = edit.replacement.utf16.count
        func moved(_ offset: Int) -> Int {
            if offset <= start { return offset }
            if offset < end || (offset == end && selection.length == 0) {
                return start + min(offset - start, length)
            }
            return offset + length - edit.range.length
        }
        let lower = moved(selection.location)
        return NSRange(location: lower, length: moved(NSMaxRange(selection)) - lower)
    }
}

/// Keeps generated answers out of the way of native undo.
///
/// The text view's undo actions hold offsets into the text as it was when the
/// author made each edit. Answers written since would shift them, so an edit
/// may only be undone or redone in exactly that text. Two things see to it:
///
/// - What answers have changed since the last edit is taken back when an undo
///   or redo begins, and evaluated afresh when it ends.
/// - What they had changed by the time of an edit becomes an undo action of
///   its own, registered just before the edit's and in the same group. Undo
///   takes it back after the edit, and redo makes it again before the edit.
///
/// An edit that no answer has changed before registers nothing, so the text
/// view goes on merging a run of typing into one step.
@MainActor
final class AnswerHistory: NSObject {
    typealias Edit = AnswerSplicer.Edit

    /// Edits in the order to make them, and those that take them back.
    private struct Changes {
        var forward: [Edit] = []
        var backward: [Edit] = []
    }

    /// Writes edits into the text view, without registering them for undo.
    var apply: ([Edit]) -> Void = { _ in }
    /// An undo or redo is over, and the answers it left need evaluating.
    var settled: () -> Void = {}

    /// What answers have changed since the last edit of the author's.
    private var pending = Changes()
    private weak var manager: UndoManager?

    /// The text was replaced outright: nothing recorded is about it.
    func reset() {
        pending = Changes()
        manager?.removeAllActions(withTarget: self)
    }

    /// An edit of the author's is about to be made, and registered.
    func willEdit(_ manager: UndoManager?) {
        guard let manager, manager.isUndoRegistrationEnabled,
              !manager.isUndoing, !manager.isRedoing else { return }
        follow(manager)
        guard !pending.forward.isEmpty else { return }
        register(pending, with: manager)
        pending = Changes()
    }

    /// Answers are about to be written over `text`, last edit first.
    func record(_ edits: [Edit], in text: NSString) {
        pending.forward += edits
        for edit in edits {
            let range = NSRange(location: edit.range.location, length: edit.replacement.utf16.count)
            pending.backward.insert((range, text.substring(with: edit.range)), at: 0)
        }
    }

    private func register(_ changes: Changes, with manager: UndoManager) {
        // Keep the history alive for this action without retaining the view.
        manager.registerUndo(withTarget: self) { [self, weak manager] _ in
            MainActor.assumeIsolated {
                guard let manager else { return }
                register(changes, with: manager)
                apply(manager.isUndoing ? changes.backward : changes.forward)
            }
        }
    }

    private func follow(_ manager: UndoManager) {
        guard manager !== self.manager else { return }
        let center = NotificationCenter.default
        center.removeObserver(self)
        self.manager = manager
        for name in [Notification.Name.NSUndoManagerWillUndoChange, .NSUndoManagerWillRedoChange] {
            center.addObserver(self, selector: #selector(willReplay), name: name, object: manager)
        }
        for name in [Notification.Name.NSUndoManagerDidUndoChange, .NSUndoManagerDidRedoChange] {
            center.addObserver(self, selector: #selector(didReplay), name: name, object: manager)
        }
    }

    @objc private func willReplay(_ note: Notification) {
        guard isFollowed(note) else { return }
        let changes = pending.backward
        pending = Changes()
        if !changes.isEmpty { apply(changes) }
    }

    @objc private func didReplay(_ note: Notification) {
        if isFollowed(note) { settled() }
    }

    /// Notifications name their manager by address, which a new one can take
    /// over from one that is gone.
    private func isFollowed(_ note: Notification) -> Bool {
        manager != nil && note.object as? UndoManager === manager
    }
}
