import SwiftUI
import UniformTypeIdentifiers

extension UTType {
    static let calciumDocument = UTType(exportedAs: "com.twarge.calcium.document")
    /// The same text format under another extension, owned by another app.
    static let calcaDocument = UTType(importedAs: "io.calca.document")
}

/// A Calcium document.
///
/// On disk a document carries its answers, so the file is self-contained and
/// readable anywhere. The editor keeps them current in its buffer as the
/// author types; a save recomputes them once more on the way out, so the file
/// is right even if a pass was still pending.
///
/// The document object lives on the main actor and holds only the text. What
/// crosses to the background, where files are decoded and encoded, is a
/// `Snapshot` — a plain value — so reading and writing never touch the
/// object itself.
@MainActor @Observable
final class CalciumDocument: Document {
    /// The text as edited.
    var text: String
    /// False from the moment a document is made for an existing file until
    /// its contents arrive in `apply`. The editor is built after that: built
    /// earlier it would open empty, restore the saved caret against an empty
    /// buffer, and lose it.
    private(set) var isLoaded: Bool

    /// Where the document lives, when the system made it for a file. Absent
    /// for a document the app built itself (Help > Calcium Reference).
    @ObservationIgnored private let configuration: URLDocumentConfiguration?

    /// The file's location; nil until a new document is first saved. Follows
    /// a rename or Save As.
    var fileURL: URL? { configuration?.fileURL }

    // The two calculation extensions only, deliberately not plain text at
    // large: claiming public.plain-text put every .txt and .md on the
    // system into the document browser and its recents. A stray text file
    // can still be renamed to .calcium — the format *is* plain text.
    nonisolated static let readableContentTypes: [UTType] = [.calciumDocument, .calcaDocument]
    // Writable as well as readable, so opening one of these and saving writes
    // back in place rather than forcing a conversion. It is the same plain
    // text either way; only the extension differs.
    nonisolated static let writableContentTypes: [UTType] = [.calciumDocument, .calcaDocument]

    /// The document the system asks for. With no file it is a new one and
    /// starts with the default text (macOS). With a file it starts empty and
    /// unloaded, and what happens next says which it is: `apply` for an
    /// existing document, `snapshot` for a new one (iOS).
    init(configuration: URLDocumentConfiguration) {
        self.configuration = configuration
        let isNew = configuration.fileURL == nil
        text = isNew ? Self.defaultText : ""
        isLoaded = isNew
    }

    /// A new, untitled document holding `text`, for the app to hand to
    /// `newDocument`. That call builds the document off the main actor, so
    /// this assigns the observed properties' storage directly.
    nonisolated init(text: String) {
        configuration = nil
        _text = text
        _isLoaded = true
    }

    /// What a new document opens with: the sample text, or nothing, per the
    /// preference.
    nonisolated static var defaultText: String {
        (UserDefaults.standard.object(forKey: "starterText") as? Bool ?? true)
            ? starter : ""
    }

    // MARK: Reading and writing

    /// Everything that goes to or comes from disk.
    struct Snapshot: Sendable {
        var text: String

        init(text: String) {
            self.text = text
        }

        init(reading file: FileWrapper) throws {
            guard let data = file.regularFileContents else {
                throw CocoaError(.fileReadCorruptFile)
            }
            // Anything that is not valid UTF-8 is not a document we can edit
            // without destroying it, so refuse rather than lossily converting.
            guard let contents = String(data: data, encoding: .utf8) else {
                throw CocoaError(.fileReadInapplicableStringEncoding)
            }
            text = contents
        }
    }

    nonisolated func reader(
        configuration: sending ReadConfiguration
    ) -> sending FileWrapperDocumentReader<Snapshot> {
        FileWrapperDocumentReader(configuration) { file in try Snapshot(reading: file) }
    }

    func apply(snapshot: sending Snapshot, previous: sending Snapshot?) async throws {
        text = snapshot.text
        isLoaded = true
    }

    nonisolated func writer(
        configuration: sending WriteConfiguration
    ) -> sending Writer {
        Writer()
    }

    /// Writes a snapshot as the one plain-text file a document is.
    ///
    /// A writer of its own rather than `FileWrapperDocumentWriter`, for the
    /// file's extended attributes. On iOS a save is handed the document's own
    /// URL, and replacing the file there — which an atomic write does — takes
    /// them with it: the view state, so the document would reopen at the top
    /// after every save, and the user's tags. They are read first and put
    /// back on the new file. A save on the Mac keeps them without this help,
    /// and putting them back there changes nothing.
    struct Writer: DocumentWriter {
        @concurrent
        func write(
            snapshot: sending Snapshot, to destination: sending URL, previous: sending Snapshot?,
            progress: consuming Subprogress
        ) async throws {
            // Reported as one step, finished when the file is in place.
            let reporter = progress.start(totalCount: 1)
            let attributes = Self.extendedAttributes(of: destination)
            try CalciumDocument.fileContents(for: snapshot.text)
                .write(to: destination, options: .atomic)
            Self.setExtendedAttributes(attributes, on: destination)
            reporter.complete(count: 1)
        }

        /// Every extended attribute of the file at `url`; none if there is
        /// no file. Best effort, like the view state itself.
        private static func extendedAttributes(of url: URL) -> [String: Data] {
            url.withUnsafeFileSystemRepresentation { path -> [String: Data] in
                guard let path else { return [:] }
                let length = listxattr(path, nil, 0, 0)
                guard length > 0 else { return [:] }
                var names = [CChar](repeating: 0, count: length)
                guard listxattr(path, &names, length, 0) == length else { return [:] }
                var attributes: [String: Data] = [:]
                for bytes in names.split(separator: 0) {
                    let name = String(decoding: bytes.map(UInt8.init(bitPattern:)), as: UTF8.self)
                    let size = getxattr(path, name, nil, 0, 0, 0)
                    guard size >= 0 else { continue }
                    var value = Data(count: size)
                    let read = value.withUnsafeMutableBytes {
                        getxattr(path, name, $0.baseAddress, size, 0, 0)
                    }
                    if read == size { attributes[name] = value }
                }
                return attributes
            }
        }

        private static func setExtendedAttributes(_ attributes: [String: Data], on url: URL) {
            guard !attributes.isEmpty else { return }
            url.withUnsafeFileSystemRepresentation { path in
                guard let path else { return }
                for (name, value) in attributes {
                    _ = value.withUnsafeBytes {
                        setxattr(path, name, $0.baseAddress, value.count, 0, 0)
                    }
                }
            }
        }
    }

    func snapshot(contentType: UTType) async throws -> sending Snapshot {
        // Asked for its contents before it was ever given any, the document
        // is a new one being created. That is how iOS makes one: a document
        // for a file that does not exist yet, saved once, then opened from
        // where the file ended up. This is the save that fills it.
        if !isLoaded {
            // A file that is already there and has not been read yet is an
            // existing document still opening, not a new one. Refusing here
            // keeps a save from writing the starter text over it.
            if let fileURL, FileManager.default.fileExists(atPath: fileURL.path) {
                throw CocoaError(.fileWriteUnknown, userInfo: [
                    NSLocalizedFailureReasonErrorKey: "The document has not finished opening.",
                ])
            }
            text = Self.defaultText
            isLoaded = true
        }
        return Snapshot(text: text)
    }

    /// The exact bytes a save writes. Shared with the iOS share sheet, so a
    /// shared document can never differ from a saved one.
    nonisolated static func fileContents(for text: String) -> Data {
        // The buffer already carries fresh answers; recomputing here costs
        // little and guarantees the file is right even if a pass was still
        // pending when the save arrived.
        var onDisk = Engine.materializingAnswers(in: text)
        // A text file ends with a newline. Without this, appending at the end
        // of a document quietly drops the one it was opened with.
        if !onDisk.isEmpty && !onDisk.hasSuffix("\n") {
            onDisk.append("\n")
        }
        return Data(onDisk.utf8)
    }

    nonisolated static let starter = """
        # Calcium

        Write math expressions and use `=>` to see the answer.

            1 + 2 => 3

        Odd units:

            walking speed = 1 mph
            walking speed in furlongs/fortnight
                => 2,688 furlongs/fortnight

        Compute with uncertainty:

            current = 2±0.1 mA
            resistance = 10±2 Ω
            voltage = current * resistance in mV
                => (20 ± 4.1) mV

        See the reference guide for more!

        """
}
