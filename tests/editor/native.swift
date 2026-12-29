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
    @State private var document = CalciumDocument(text: "")

    var body: some Scene {
        WindowGroup {
            // The app's own window over its own document. Text held in SwiftUI
            // state instead comes back a frame late, over what was typed since.
            ContentView(document: document).task { await run() }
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
            try? await Task.sleep(for: .seconds(75))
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
            guard value() == expected, document.text == expected,
                  range == nil || selection() == range else {
                print("FAIL", label, "expected", expected.debugDescription,
                      "got", value().debugDescription, document.text.debugDescription,
                      selection())
                exit(1)
            }
            print("PASS", label)
            fflush(nil)
        }
        let answer = "    2+2=> 4"
        let line = answer + "\n"
        #if os(macOS)
        let (unpasted, untyped) = (line, "    5=")
        #else
        // UIKit undoes what is typed in one place together.
        let (unpasted, untyped) = (answer, "Hello")
        #endif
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
        await check("unpaste", unpasted)
        undo.redo()
        await check("repaste", line + tail)
        select(NSRange(location: 4, length: 1))
        edit { type("123") }
        await check("grow", grown)
        undo.undo()
        undo.undo()
        await check("double undo", unpasted)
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
        await check("undo typing", untyped)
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

        // Each key its own event, as when typed: AppKit closes an undo group
        // at the end of one, and not between two calls to `insertText`.
        func key(_ s: String) async {
            #if os(macOS)
            NSApp.postEvent(NSEvent.keyEvent(
                with: .keyDown, location: .zero, modifierFlags: [],
                timestamp: ProcessInfo.processInfo.systemUptime,
                windowNumber: view.window!.windowNumber, context: nil, characters: s,
                charactersIgnoringModifiers: s, isARepeat: false, keyCode: 0)!, atStart: false)
            #else
            type(s)
            #endif
            try? await Task.sleep(for: .milliseconds(40))
        }
        func start(_ text: String, at caret: Int) async {
            coordinator.session.evalCost = 0
            select(NSRange(location: 0, length: value().utf16.count))
            edit { type(text) }
            await wait()
            undo.removeAllActions()
            select(NSRange(location: caret, length: 0))
            #if os(macOS)
            undo.groupsByEvent = true
            #endif
            await wait()
        }
        await start("    x = 1\n    x+0=>\nend", at: 22)
        await check("answered", "    x = 1\n    x+0=> 1\nend")
        for c in ["a", "b", "c"] { await key(c) }
        await check("run typed", "    x = 1\n    x+0=> 1\nabcend")
        undo.undo()
        await check("run undone at once", "    x = 1\n    x+0=> 1\nend")
        precondition(!undo.canUndo)
        undo.redo()
        await check("run redone at once", "    x = 1\n    x+0=> 1\nabcend")

        // Two edits land before their answers do, which then arrive between
        // each undo and redo as well.
        let states = ["1\n    x+0=> 1\n    x*2=> 2", "19\n    x+0=> 19\n    x*2=> 38",
                      "199\n    x+0=> 199\n    x*2=> 398"]
            .map { "    x = " + $0 }
        for late in [false, true] {
            await start(states[0], at: 9)
            for _ in 0..<2 {
                coordinator.session.evalCost = late ? 1 : 0
                #if os(macOS)
                view.breakUndoCoalescing()
                #endif
                select(NSRange(location: value().components(separatedBy: "\n")[0].utf16.count, length: 0))
                await key("9")
            }
            await check("late \(late), typed", states[2])
            var undone = 0
            while undo.canUndo { undo.undo(); undone += 1; await wait() }
            await check("late \(late), all undone", states[0])
            for _ in 0..<undone {
                coordinator.session.evalCost = late ? 1 : 0
                undo.redo()
                await wait()
            }
            await check("late \(late), all redone", states[2])
        }
        print("Native editor checks passed")
        exit(0)
    }
}
