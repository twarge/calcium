import SwiftUI

#if os(macOS)
typealias NativeView = NSView
typealias Coordinator = EditorView.Coordinator
typealias Editor = NSTextView
#else
typealias NativeView = UIView
typealias Coordinator = EditorViewIOS.Coordinator
typealias Editor = UITextView
#endif

@main
struct EditorTests: App {
    @State private var source = ""

    var body: some Scene {
        WindowGroup {
            #if os(macOS)
            EditorView(text: $source, fileURL: nil).task { await run() }
            #else
            EditorViewIOS(text: $source, fileURL: nil, documentUndoManager: nil)
                .task { await run() }
            #endif
        }
    }

    func find(_ view: NativeView) -> Editor? {
        if let editor = view as? Editor { return editor }
        for child in view.subviews {
            if let editor = find(child) { return editor }
        }
        return nil
    }

    func run() async {
        func wait() async { try? await Task.sleep(for: .milliseconds(350)) }
        Task {
            try? await Task.sleep(for: .seconds(45))
            exit(1)
        }
        await wait()
        #if os(macOS)
        let view = NSApp.windows.compactMap { $0.contentView.flatMap { find($0) } }.first!
        view.window!.makeFirstResponder(view)
        func type(_ s: String) { view.insertText(s, replacementRange: view.selectedRange()) }
        func value() -> String { view.string }
        func select(_ r: NSRange) { view.setSelectedRange(r) }
        func selection() -> NSRange { view.selectedRange() }
        func backspace() { view.deleteBackward(nil) }
        func enter() { view.doCommand(by: #selector(NSResponder.insertNewline(_:))) }
        #else
        let view = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }
            .flatMap(\.windows).compactMap { find($0) }.first!
        view.becomeFirstResponder()
        func type(_ s: String) { view.insertText(s) }
        func value() -> String { view.text }
        func select(_ r: NSRange) { view.selectedRange = r }
        func selection() -> NSRange { view.selectedRange }
        func backspace() { view.deleteBackward() }
        func enter() { type("\n") }
        #endif
        await wait()
        let coordinator = view.delegate as! Coordinator
        let undo = view.undoManager!
        #if os(macOS)
        undo.groupsByEvent = false
        #endif
        func edit(_ change: () -> Void) {
            #if os(macOS)
            view.breakUndoCoalescing()
            undo.beginUndoGrouping()
            defer { undo.endUndoGrouping() }
            #endif
            change()
        }
        func check(_ label: String, _ expected: String, _ range: NSRange? = nil) async {
            await wait()
            guard value() == expected, source == expected,
                  range == nil || selection() == range else {
                print("FAIL", label, "expected", expected.debugDescription,
                      "got", value().debugDescription, source.debugDescription, selection())
                exit(1)
            }
            print("PASS", label)
            fflush(nil)
        }
        let answer = "    2+2=> 4"
        let line = answer + "\n"
        let tail = "🧮\n    30=> 30\n    42=> 42"
        let grown = "    123+2=> 125\n" + tail
        let caret = NSRange(location: 9, length: 0)
        precondition(!undo.canUndo)
        edit { type("    2+2=>") }
        await check("typed", answer, caret)
        undo.undo()
        await check("undo", "")
        precondition(!undo.canUndo && undo.canRedo)
        undo.redo()
        await check("redo", answer, caret)
        select(caret)
        edit { backspace() }
        await check("delete", "    2+2=")
        undo.undo()
        await check("undelete", answer)
        select(caret)
        edit { enter() }
        await check("enter", line)
        edit { type("🧮\n    30=>\n    42=>") }
        await check("paste", line + tail)
        undo.undo()
        await check("unpaste", line)
        undo.redo()
        await check("repaste", line + tail)
        select(NSRange(location: 4, length: 1))
        edit { type("123") }
        await check("grow", grown)
        undo.undo()
        undo.undo()
        await check("double undo", line)
        undo.redo()
        undo.redo()
        await check("double redo", grown)
        select(NSRange(location: 0, length: value().utf16.count))
        edit { type("Hello") }
        await check("replace", "Hello")
        select(NSRange(location: 0, length: 5))
        #if os(macOS)
        edit { coordinator.toggleMark("**", in: view) }
        #else
        edit { CommandBus.shared.send(.toggleMark("**")) }
        #endif
        await check("bold", "**Hello**", NSRange(location: 2, length: 5))
        undo.undo()
        await check("unbold", "Hello")
        select(NSRange(location: 0, length: value().utf16.count))
        edit { type("    5") }
        await check("start", "    5")
        edit { type("=") }
        await check("equal", "    5=")
        edit { type(">") }
        await check("arrow", "    5=> 5")
        undo.undo()
        await check("undo typing", "    5=")
        undo.redo()
        await check("redo typing", "    5=> 5")
        select(NSRange(location: 0, length: value().utf16.count))
        edit { type("- item") }
        await check("list", "- item")
        edit { enter() }
        await check("continue", "- item\n- ")
        edit { enter() }
        await check("terminate", "- item\n")
        undo.undo()
        await check("unterminate", "- item\n- ")
        // Force the deferred path without depending on machine speed.
        coordinator.session.evalCost = 1
        select(NSRange(location: 0, length: value().utf16.count))
        edit { type("    2+2=>") }
        precondition(value() == "    2+2=>")
        undo.undo()
        await check("cancel pending calculation", "- item\n- ")
        undo.redo()
        await check("evaluate after redo", answer)
        undo.undo()
        await check("undo delayed answer", "- item\n- ")
        print("Native editor checks passed")
        exit(0)
    }
}
