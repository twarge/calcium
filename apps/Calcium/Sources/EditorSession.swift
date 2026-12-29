import Foundation

/// One running computation and one waiting revision per editor. A new edit
/// releases the previous waiter immediately, including its source snapshot.
@MainActor
final class EditorSession {
    private var scheduled: Task<Void, Never>?
    private var waiting: CheckedContinuation<Void, Never>?
    private var running = false
    private var revision = 0
    var evalCost: TimeInterval = 0
    var canEvaluateInline: Bool { !running && evalCost < 0.008 }

    private func releaseWaiter() {
        waiting?.resume()
        waiting = nil
    }

    func invalidate() {
        revision &+= 1
        scheduled?.cancel()
        releaseWaiter()
    }

    func schedule(_ refresh: @escaping @MainActor () async -> Void) {
        invalidate()
        scheduled = Task {
            try? await Task.sleep(for: .milliseconds(120))
            guard !Task.isCancelled else { return }
            await refresh()
        }
    }

    func evaluate(_ source: String) async -> Engine.EvaluatedDocument? {
        revision &+= 1
        let current = revision
        if running {
            releaseWaiter()
            await withCheckedContinuation { waiting = $0 }
        }
        guard current == revision, !Task.isCancelled else { return nil }
        running = true
        defer {
            running = false
            releaseWaiter()
        }
        let started = CFAbsoluteTimeGetCurrent()
        let result = await Self.compute(source)
        evalCost = CFAbsoluteTimeGetCurrent() - started
        guard current == revision, !Task.isCancelled else { return nil }
        return result
    }

    @concurrent
    private static func compute(_ source: String) async -> Engine.EvaluatedDocument {
        Engine.document(source)
    }
}
