import CoreTransferable
import SwiftUI
import UniformTypeIdentifiers

struct ContentView: View {
    @Bindable var document: CalciumDocument
    /// The window's own record of where its document lives. The document
    /// knows its URL when the system made it for a file; one the app built
    /// itself (Help > Calcium Reference) learns it only here, once saved.
    @Environment(\.documentConfiguration) private var documentConfiguration

    private var fileURL: URL? {
        document.fileURL ?? documentConfiguration?.fileURL
    }

    #if os(macOS)
    @AppStorage("hideTitleBar") private var hideTitleBar = true
    /// Whether the chrome is currently auto-hidden; driven by `WindowChrome`.
    @State private var chromeHidden = false

    var body: some View {
        editor
            // The editor's surface reaches the top of the window; the scroll
            // view pins its own top content inset to the chrome height. With
            // both in place the toolbar overlays the text, so hiding it in
            // distraction-free mode frees its area without anything reflowing.
            .ignoresSafeArea(.container, edges: .top)
            .frame(minWidth: 480, minHeight: 320)
            .background(
                WindowChrome(isEnabled: hideTitleBar) { chromeHidden = $0 }
            )
            // The hide itself, by value: collapsing the window toolbar takes
            // the whole title bar with it through the system's own path, so
            // ⌘W and ⌘M keep working — unlike alpha-hiding the buttons.
            .toolbar(
                hideTitleBar && chromeHidden ? .hidden : .visible,
                for: .windowToolbar)
            .toolbar {
                ToolbarItem {
                    OutlineMenu(text: document.text)
                }
            }
            .screenshotWindow()
    }

    /// The editor, once there is text to edit: a document opened from a file
    /// exists a moment before its contents do.
    @ViewBuilder private var editor: some View {
        if document.isLoaded {
            EditorView(text: $document.text, fileURL: fileURL)
                .onAppear { ScreenshotMode.markReady() }
        } else {
            Color(nsColor: .textBackgroundColor)
        }
    }
    #else
    @State private var showingPreferences = ScreenshotMode.showsPreferences
    /// The document's undo manager. Registering an edit with it is what
    /// tells the system the document has changes to save.
    @Environment(\.undoManager) private var undoManager

    /// The editor, once there is text to edit: a document opened from a file
    /// exists a moment before its contents do.
    @ViewBuilder private var editor: some View {
        if document.isLoaded {
            EditorViewIOS(
                text: $document.text, fileURL: fileURL, documentUndoManager: undoManager)
                .onAppear { ScreenshotMode.markReady() }
        } else {
            Color(uiColor: .systemBackground)
        }
    }

    var body: some View {
        // The text view manages its own keyboard insets — see the keyboard
        // observer in EditorViewIOS. SwiftUI's own avoidance resized the
        // representable instead and, on iPadOS, left it short of the window
        // after the keyboard dismissed.
        editor
            .ignoresSafeArea(.keyboard, edges: .bottom)
            .toolbar {
                ToolbarItem(placement: .topBarTrailing) {
                    let export = DocumentExport(text: document.text, fileURL: fileURL)
                    ShareLink(
                        item: export,
                        preview: SharePreview(
                            export.filename, icon: Image(systemName: "doc.text"))
                    )
                    .accessibilityLabel("Share Document")
                }
                ToolbarItem(placement: .topBarTrailing) {
                    Button {
                        showingPreferences = true
                    } label: {
                        Image(systemName: "gearshape")
                    }
                    .accessibilityLabel("Settings")
                }
            }
            .sheet(isPresented: $showingPreferences) {
                // A plain detented sheet: the grabber and a downward flick
                // (or a tap outside, on iPad) dismiss it — no chrome, no
                // buttons, the sections speak for themselves.
                PreferencesView()
                    // Chrome-free sheets inset nothing themselves: without
                    // this the first section rides up under the grabber and
                    // the top row clips against the sheet's edge.
                    .contentMargins(.top, 18, for: .scrollContent)
                    .presentationDetents([.medium, .large])
                    .presentationDragIndicator(.visible)
                    // Opaque, deliberately: the default sheet material is
                    // translucent, so at the medium detent the dimmed
                    // document bled through and the sheet read darker than
                    // it did dragged up to full height.
                    .presentationBackground(Color(uiColor: .systemGroupedBackground))
            }
    }
    #endif
}

#if os(macOS)
/// The document's headings, as a toolbar menu that jumps.
private struct OutlineMenu: View {
    let text: String

    private struct Heading: Identifiable {
        let line: Int
        let level: Int
        let title: String
        var id: Int { line }
    }

    private var headings: [Heading] {
        text.components(separatedBy: "\n").enumerated().compactMap { index, line in
            // Headings live at the margin: an indented `#` line is a
            // commented-out calculation, as the engine reads it.
            let trimmed = line.trimmingCharacters(in: .whitespaces)
            guard line.hasPrefix("#"), !line.hasPrefix("#?") else { return nil }
            let level = trimmed.prefix(while: { $0 == "#" }).count
            let title = trimmed.drop(while: { $0 == "#" })
                .trimmingCharacters(in: .whitespaces)
            guard !title.isEmpty else { return nil }
            return Heading(line: index, level: min(level, 6), title: title)
        }
    }

    var body: some View {
        Menu {
            if headings.isEmpty {
                Text("No Headings")
            } else {
                ForEach(headings) { heading in
                    Button(
                        String(repeating: "    ", count: heading.level - 1) + heading.title
                    ) {
                        CommandBus.shared.send(.jump(line: heading.line))
                    }
                }
            }
        } label: {
            Label("Outline", systemImage: "list.bullet")
        }
        .help("Jump to a heading")
    }
}
#endif

#if os(iOS) || os(visionOS)
/// The document as the share sheet offers it: the bytes a save would write —
/// produced fresh from the buffer, never a stale on-disk copy — under the
/// document's real filename.
///
/// Encoding is deferred: constructing this is a value copy, and the bytes are
/// only produced when a share target actually asks.
private struct DocumentExport: Transferable {
    var text: String
    var fileURL: URL?

    var filename: String {
        fileURL?.lastPathComponent ?? "Untitled.calcium"
    }

    func data() -> Data {
        CalciumDocument.fileContents(for: text)
    }

    /// The file first, so receivers that take documents get one; plain text
    /// second, for targets like Messages — the format is readable Markdown
    /// either way.
    static var transferRepresentation: some TransferRepresentation {
        FileRepresentation(exportedContentType: .calciumDocument) {
            (export: DocumentExport) async throws -> SentTransferredFile in
            SentTransferredFile(try export.writeTemporary(), allowAccessingOriginalFile: false)
        }
        ProxyRepresentation { (export: DocumentExport) -> String in
            String(decoding: export.data(), as: UTF8.self)
        }
    }

    /// File transfers hand over a URL, so the bytes go through a uniquely-named
    /// temporary directory — which is also what lets the receiver see the real
    /// filename.
    private func writeTemporary() throws -> URL {
        let directory = FileManager.default.temporaryDirectory
            .appendingPathComponent("export-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        let url = directory.appendingPathComponent(filename)
        try data().write(to: url)
        return url
    }
}
#endif
