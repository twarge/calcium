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
precondition(AnswerSplicer.deletion(NSRange(location: 3, length: 8), in: source, slots: slots) == nil)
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
