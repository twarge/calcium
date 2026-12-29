import Foundation

// Hold one engine call open while two subsequent revisions arrive.
enum Engine {
    typealias EvaluatedDocument = String
    static let finish = DispatchSemaphore(value: 0)

    static func document(_ source: String) -> String {
        precondition(source != "superseded")
        if source == "first" {
            precondition(finish.wait(timeout: .now() + 5) == .success)
        }
        return source
    }
}

@main
struct SessionTest {
    @MainActor static func main() async {
        let session = EditorSession()
        let first = Task.immediate { await session.evaluate("first") }
        precondition(!session.canEvaluateInline)
        let second = Task.immediate { await session.evaluate("superseded") }
        let third = Task.immediate { await session.evaluate("latest") }
        Engine.finish.signal()
        let results = await [first.value, second.value, third.value]
        precondition(results == [nil, nil, "latest"])
    }
}
