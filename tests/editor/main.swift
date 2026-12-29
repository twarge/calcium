import Foundation

let fixtures = try String(contentsOfFile: "tests/editor/selection.tsv", encoding: .utf8)
for row in fixtures.split(separator: "\n") where !row.hasPrefix("#") {
    let n = row.split(separator: " ").map { Int($0)! }
    let selection = NSRange(location: n[3], length: n[4] - n[3])
    let edit = (NSRange(location: n[0], length: n[1] - n[0]), String(repeating: "x", count: n[2]))
    let moved = AnswerSplicer.adjust(selection, for: edit)
    precondition(moved.location == n[5] && NSMaxRange(moved) == n[6])
}

let source = "🧮\n2+2 => 4; 3+3 ⇒ 6"
let slots = { (_: String) in [AnswerSlot(line: 1, arrow: 4, start: 6, end: 8),
                               AnswerSlot(line: 1, arrow: 14, start: 15, end: 17)] }
precondition(AnswerSplicer.deletion(NSRange(location: 8, length: 1), in: source, slots: slots)
    == NSRange(location: 8, length: 3))
precondition(AnswerSplicer.deletion(NSRange(location: 17, length: 1), in: source, slots: slots)
    == NSRange(location: 17, length: 3))
// Any deletion that takes an arrow takes its answer, however much else it takes:
// `2 =>`, `=> ` with the space, `=` alone, and from one answer into the next arrow.
for (from, to, end) in [(5, 9, 11), (7, 10, 11), (7, 8, 11), (10, 18, 20)] {
    precondition(AnswerSplicer.deletion(NSRange(location: from, length: to - from), in: source, slots: slots)
        == NSRange(location: from, length: end - from))
}
precondition(AnswerSplicer.deletion(NSRange(location: 3, length: 8), in: source, slots: slots) == nil)
precondition(AnswerSplicer.deletion(NSRange(location: 3, length: 4), in: source, slots: slots) == nil)
precondition(AnswerSplicer.deletion(NSRange(location: 4, length: 1), in: "2+2 =>",
    slots: { _ in [AnswerSlot(line: 0, arrow: 4, start: 6, end: 6)] }) == nil)
precondition(AnswerSplicer.deletion(NSRange(location: 7, length: 1), in: "Chapter 4", slots: slots) == nil)
let answers = [Answer(line: 1, text: "444", error: false, start: 6, end: 8),
               Answer(line: 1, text: "66", error: false, start: 15, end: 17)]
let buffer = NSMutableString(string: source)
for edit in AnswerSplicer.edits(answers, in: buffer) {
    buffer.replaceCharacters(in: edit.range, with: edit.replacement)
}
precondition(buffer as String == "🧮\n2+2 => 444; 3+3 ⇒ 66")
precondition(MarkdownCommands.toggledComment("    x") == "    # x")
precondition(MarkdownCommands.toggledHeading("## A", level: 1) == "# A")
precondition(MarkdownCommands.toggledQuote("> x") == "x")
precondition(AnswerSplicer.returnDestination(at: 9, in: source, slots: slots) == 20)
precondition(AnswerSplicer.returnDestination(at: 13, in: source, slots: slots) == nil)
let item = "\(Int.max). item"
if case .continue(let marker) = MarkdownCommands.listContinuation(
    at: item.utf16.count, in: item as NSString, isProse: { _ in true }) {
    precondition(marker == "\(Int.max). ")
} else { preconditionFailure() }

/// A text view reduced to what matters here. It registers each edit by its
/// offsets and merges a run of typing, and an answer ahead of the typed text
/// keeps changing length.
@MainActor
final class Pad: NSObject {
    private final class Run {
        var range: NSRange
        init(_ range: NSRange) { self.range = range }
    }

    let undo = UndoManager()
    private let text = NSMutableString(string: "=> 0\n")
    private let history = AnswerHistory()
    private var run: Run?
    /// The typed text after each step that undo should stop at.
    private var steps = [""]
    private var step = 0

    private var start: Int { text.range(of: "\n").location + 1 }
    var typed: String { text.substring(from: start) }

    override init() {
        super.init()
        undo.groupsByEvent = false
        history.apply = { [unowned self] in write($0) }
    }

    private func write(_ edits: [AnswerSplicer.Edit]) {
        run = nil
        for edit in edits { text.replaceCharacters(in: edit.range, with: edit.replacement) }
    }

    func evaluate() {
        let old = NSRange(location: 2, length: start - 3)
        let answer = " " + String(repeating: "7", count: typed.utf16.count * 3 % 11)
        guard text.substring(with: old) != answer else { return }
        history.record([(old, answer)], in: text)
        write([(old, answer)])
    }

    func type(_ character: String, at offset: Int) {
        let range = NSRange(location: start + offset, length: 0)
        if let run, NSMaxRange(run.range) == range.location {
            // Merged into the last step: no group is open, so registering
            // anything here would raise.
            history.willEdit(undo)
            text.replaceCharacters(in: range, with: character)
            run.range.length += 1
            steps[step] = typed
            return
        }
        undo.beginUndoGrouping()
        history.willEdit(undo)
        let typing = Run(NSRange(location: start + offset, length: 1))
        text.replaceCharacters(in: range, with: character)
        register(typing, with: "")
        undo.endUndoGrouping()
        run = typing
        step += 1
        steps = steps.prefix(step) + [typed]
    }

    private func register(_ run: Run, with replacement: String) {
        undo.registerUndo(withTarget: self) { pad in
            MainActor.assumeIsolated {
                pad.run = nil
                let removed = pad.text.substring(with: run.range)
                pad.text.replaceCharacters(in: run.range, with: replacement)
                let after = NSRange(location: run.range.location, length: replacement.utf16.count)
                pad.register(Run(after), with: removed)
            }
        }
    }

    func replay(forward: Bool) {
        if forward { undo.redo() } else { undo.undo() }
        step += forward ? 1 : -1
        precondition(typed == steps[step], "\(typed) instead of \(steps[step])")
    }
}

MainActor.assumeIsolated {
    // Answers may arrive on the keystroke, several edits late, or between an
    // undo and a redo. None may leave a trace in what the author typed.
    for _ in 0..<500 { autoreleasepool {
        let pad = Pad()
        for _ in 0..<40 {
            switch Int.random(in: 0..<10) {
            case 0..<4:
                let end = pad.typed.utf16.count
                pad.type(String("abcdefgh".randomElement()!), at: Bool.random() ? end : .random(in: 0...end))
            case 4..<6 where pad.undo.canUndo: pad.replay(forward: false)
            case 6..<8 where pad.undo.canRedo: pad.replay(forward: true)
            default: pad.evaluate()
            }
        }
        while pad.undo.canUndo { pad.replay(forward: false); if .random() { pad.evaluate() } }
        while pad.undo.canRedo { pad.replay(forward: true); if .random() { pad.evaluate() } }
    } }
}
