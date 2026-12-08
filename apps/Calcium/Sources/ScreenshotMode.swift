import SwiftUI
#if os(macOS)
import AppKit
#elseif os(iOS)
import UIKit
#endif

/// Launch arguments that put Calcium in a known state for screenshots, as
/// `Scripts/screenshots.sh` passes them. Without `-ScreenshotMode YES` none
/// of them does anything.
///
///     -ScreenshotMode YES          preferences stay off iCloud, prose is
///                                  not spell-checked on the Mac, and
///                                  `ScreenshotReady` appears in the
///                                  temporary folder once a document shows
///     -ScreenshotDocument "Calcium Demo.calcium"
///                                  (iOS) opens that document as though it
///                                  had been picked in the launch screen's
///                                  browser: a file of that name in the app's
///                                  temporary folder, or else a copy of the
///                                  bundled one (`reference.calcium`)
///     -ShowPreferences YES         opens the preferences: on the Mac the
///                                  Settings window, alone, with the
///                                  untitled document the app starts with
///                                  hidden (given
///                                  `-NSShowAppCentricOpenPanelInsteadOfUntitledFile NO`,
///                                  or the app starts with the Open panel);
///                                  on iOS the sheet over the document
///     -ScreenshotWindow 640x800    (macOS) the document window's size in
///                                  points, at the top left of the screen,
///                                  in front, with no caret showing
///     -ScreenshotAppearance dark   (macOS) light | dark, whatever the system's
///
/// The app's own settings can be pinned the same way, with no code: the
/// script passes `-hideTitleBar NO` so the Mac window keeps its title bar.
/// Each argument lasts for that run only and is never saved: the argument
/// domain sits above the app's settings.
enum ScreenshotMode {
    private static var defaults: UserDefaults { .standard }

    static var isOn: Bool { defaults.bool(forKey: "ScreenshotMode") }

    /// Whether to open the preferences as the app starts.
    static var showsPreferences: Bool { isOn && defaults.bool(forKey: "ShowPreferences") }

    /// A file that says a document is on screen, for a screenshot run to wait
    /// for: the iOS document launch screen stands blank for a while before
    /// the document opens, which looks finished.
    static var readyMarker: URL { URL.temporaryDirectory.appending(path: "ScreenshotReady") }

    /// Called once, as the app starts.
    @MainActor
    static func start() {
        guard isOn else { return }
        try? FileManager.default.removeItem(at: readyMarker)
        #if os(iOS)
        if let name = defaults.string(forKey: "ScreenshotDocument") {
            openDocument(named: name)
        }
        #endif
    }

    /// Called when a document's editor has its text.
    static func markReady() {
        guard isOn else { return }
        FileManager.default.createFile(atPath: readyMarker.path, contents: nil)
    }

    #if os(iOS)
    /// Opens the document as though it had been picked in the launch
    /// screen's document browser, which otherwise needs a tap. It has to be
    /// in the temporary folder: one in Documents, which the Files service
    /// watches, can take most of a minute to open, or close again.
    @MainActor
    private static func openDocument(named name: String) {
        let url = URL.temporaryDirectory.appending(path: name)
        if !FileManager.default.fileExists(atPath: url.path) {
            let resource = (name as NSString).deletingPathExtension
            let ext = (name as NSString).pathExtension
            guard let bundled = Bundle.main.url(
                forResource: resource, withExtension: ext.isEmpty ? "calcium" : ext)
            else {
                NSLog("Calcium: no document named \(name) to open for a screenshot")
                return
            }
            try? FileManager.default.copyItem(at: bundled, to: url)
        }
        Task {
            // The browser exists once the first scene has connected.
            for _ in 0..<200 {
                if let browser = launchBrowser() {
                    // A moment more, for the browser's own view to come up.
                    try? await Task.sleep(for: .seconds(1))
                    browser.delegate?.documentBrowser?(browser, didPickDocumentsAt: [url])
                    return
                }
                try? await Task.sleep(for: .milliseconds(100))
            }
            NSLog("Calcium: no document browser to open \(name) with")
        }
    }

    /// The browser of the document launch screen.
    @MainActor
    private static func launchBrowser() -> UIDocumentBrowserViewController? {
        func search(_ controller: UIViewController?) -> UIDocumentBrowserViewController? {
            guard let controller else { return nil }
            if let launching = controller as? UIDocumentViewController {
                return launching.launchOptions.browserViewController
            }
            return controller.children.lazy.compactMap(search).first
                ?? search(controller.presentedViewController)
        }
        for case let scene as UIWindowScene in UIApplication.shared.connectedScenes {
            for window in scene.windows {
                if let browser = search(window.rootViewController) {
                    return browser
                }
            }
        }
        return nil
    }
    #endif

    #if os(macOS)
    /// Sets the app's appearance, from `-ScreenshotAppearance light|dark`.
    @MainActor
    static func applyAppearance() {
        guard isOn else { return }
        switch defaults.string(forKey: "ScreenshotAppearance") {
        case "dark": NSApp.appearance = NSAppearance(named: .darkAqua)
        case "light": NSApp.appearance = NSAppearance(named: .aqua)
        default: break
        }
    }

    /// The window size the screenshot wants, from `-ScreenshotWindow WxH`.
    static var windowSize: CGSize? {
        guard isOn, let text = defaults.string(forKey: "ScreenshotWindow") else { return nil }
        let parts = text.lowercased().split(separator: "x").compactMap { Double($0) }
        guard parts.count == 2 else { return nil }
        return CGSize(width: parts[0], height: parts[1])
    }
    #endif
}

extension View {
    /// Sizes and places a document window for a screenshot, brings the app
    /// to the front so the window draws as the active one, and takes the
    /// caret away, which blinks; or, for the preferences, opens the Settings
    /// window in place of this one. Nothing otherwise.
    @ViewBuilder
    func screenshotWindow() -> some View {
        #if os(macOS)
        if ScreenshotMode.showsPreferences {
            background(ScreenshotSettingsOpener())
        } else if let size = ScreenshotMode.windowSize {
            background(ScreenshotWindowSizer(size: size))
        } else {
            self
        }
        #else
        self
        #endif
    }
}

#if os(macOS)
/// Opens the Settings window and hides the document window it was opened
/// from: the untitled document a Mac document app opens at launch when it is
/// handed none, and which no launch argument or delegate method turns off.
/// Hidden rather than closed, so no question about saving it can come up.
private struct ScreenshotSettingsOpener: View {
    @Environment(\.openSettings) private var openSettings

    var body: some View {
        WindowReader { window in
            openSettings()
            window.orderOut(nil)
            NSApp.activate()
        }
    }
}

/// Calls `found` with the window this view lands in, once.
private struct WindowReader: NSViewRepresentable {
    let found: @MainActor (NSWindow) -> Void

    func makeNSView(context: Context) -> NSView { ReaderView(found: found) }
    func updateNSView(_ nsView: NSView, context: Context) {}

    final class ReaderView: NSView {
        let found: @MainActor (NSWindow) -> Void
        private var done = false

        init(found: @escaping @MainActor (NSWindow) -> Void) {
            self.found = found
            super.init(frame: .zero)
        }

        @available(*, unavailable)
        required init?(coder: NSCoder) { fatalError() }

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            guard let window, !done else { return }
            done = true
            DispatchQueue.main.async { [found] in found(window) }
        }
    }
}

private struct ScreenshotWindowSizer: NSViewRepresentable {
    let size: CGSize

    func makeNSView(context: Context) -> NSView { SizingView(size: size) }
    func updateNSView(_ nsView: NSView, context: Context) {}

    final class SizingView: NSView {
        let size: CGSize

        init(size: CGSize) {
            self.size = size
            super.init(frame: .zero)
        }

        @available(*, unavailable)
        required init?(coder: NSCoder) { fatalError() }

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            guard let window else { return }
            // After SwiftUI has given the window its own size.
            DispatchQueue.main.async { [size] in
                let visible = window.screen?.visibleFrame ?? .zero
                window.isRestorable = false
                window.setFrame(
                    NSRect(x: visible.minX + 40, y: visible.maxY - size.height - 40,
                           width: size.width, height: size.height),
                    display: true
                )
                NSApp.activate()
                window.makeKeyAndOrderFront(nil)
                window.makeFirstResponder(nil)
            }
            // The text view takes the focus again as it finishes opening.
            DispatchQueue.main.asyncAfter(deadline: .now() + 1) {
                window.makeFirstResponder(nil)
            }
        }
    }
}
#endif
