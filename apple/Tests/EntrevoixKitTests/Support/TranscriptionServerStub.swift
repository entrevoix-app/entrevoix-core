import Foundation
import Network
@testable import EntrevoixKit

/// A loopback OpenAI-compatible transcription endpoint. The connection test validates a remote
/// configuration before it starts (an Apple STT request never passes), so its tests reach the
/// core's HTTP service through this stub. Requests wait until `succeed` or `fail` answers the
/// most recent one, unless `reply` answers them all.
actor TranscriptionServerStub {
    struct Call: Sendable {
        let language: String?
        let authorization: String?
    }

    private(set) var calls: [Call] = []
    private var waiting: [NWConnection] = []
    private let reply: String?
    private let listener: NWListener
    private let queue = DispatchQueue(label: "TranscriptionServerStub")

    private init(reply: String?) throws {
        let parameters = NWParameters.tcp
        parameters.requiredLocalEndpoint = .hostPort(host: "127.0.0.1", port: .any)
        listener = try NWListener(using: parameters)
        self.reply = reply
    }

    static func start(reply: String? = nil) async throws -> TranscriptionServerStub {
        let server = try TranscriptionServerStub(reply: reply)
        await server.listen()
        return server
    }

    /// A remote STT profile pointed at this stub, with its API key.
    nonisolated func profile(id: UUID = UUID()) -> RemoteProviderProfile {
        RemoteProviderProfile(
            id: id,
            kind: .openAICompatible,
            name: "Loopback",
            baseURL: "http://127.0.0.1:\(listener.port?.rawValue ?? 0)/v1",
            stt: STTCapability(path: "audio/transcriptions", model: "test-model")
        )
    }

    func succeed(with text: String) {
        let body = (try? JSONSerialization.data(withJSONObject: ["text": text])) ?? Data()
        respond(status: "200 OK", body: body)
    }

    func fail() {
        respond(status: "500 Internal Server Error", body: Data(#"{"error":{"message":"Visible failure"}}"#.utf8))
    }

    func stop() {
        listener.cancel()
        for connection in waiting { connection.cancel() }
        waiting = []
    }

    private func listen() async {
        await withCheckedContinuation { (continuation: CheckedContinuation<Void, Never>) in
            listener.stateUpdateHandler = { state in
                if case .ready = state { continuation.resume() }
            }
            listener.newConnectionHandler = { [queue] connection in
                connection.start(queue: queue)
                Self.receive(on: connection, buffer: Data()) { request in
                    Task { await self.received(request, on: connection) }
                }
            }
            listener.start(queue: queue)
        }
        listener.stateUpdateHandler = nil
    }

    /// Reads until the headers and `Content-Length` bytes of body have arrived.
    private nonisolated static func receive(
        on connection: NWConnection,
        buffer: Data,
        completion: @escaping @Sendable (Data) -> Void
    ) {
        connection.receive(minimumIncompleteLength: 1, maximumLength: 1 << 16) { data, _, isComplete, error in
            let buffer = buffer + (data ?? Data())
            if let headerEnd = buffer.range(of: Data("\r\n\r\n".utf8)) {
                let headers = String(decoding: buffer[..<headerEnd.lowerBound], as: UTF8.self)
                let length = headers.components(separatedBy: "\r\n")
                    .first { $0.lowercased().hasPrefix("content-length:") }
                    .flatMap { Int($0.split(separator: ":")[1].trimmingCharacters(in: .whitespaces)) } ?? 0
                if buffer.count - headerEnd.upperBound >= length { return completion(buffer) }
            }
            guard error == nil, !isComplete else { return }
            receive(on: connection, buffer: buffer, completion: completion)
        }
    }

    private func received(_ request: Data, on connection: NWConnection) {
        let text = String(decoding: request, as: UTF8.self)
        func value(after marker: String, until end: String) -> String? {
            guard let start = text.range(of: marker) else { return nil }
            return text[start.upperBound...].components(separatedBy: end).first
        }
        calls.append(Call(
            language: value(after: "name=\"language\"\r\n\r\n", until: "\r\n"),
            authorization: value(after: "\r\nauthorization: ", until: "\r\n")
                ?? value(after: "\r\nAuthorization: ", until: "\r\n")
        ))
        waiting.append(connection)
        if let reply { succeed(with: reply) }
    }

    /// Answers the most recent request; an aborted one ignores the answer.
    private func respond(status: String, body: Data) {
        guard let connection = waiting.popLast() else { return }
        let head = "HTTP/1.1 \(status)\r\nContent-Type: application/json\r\nContent-Length: \(body.count)\r\nConnection: close\r\n\r\n"
        connection.send(content: Data(head.utf8) + body, completion: .contentProcessed { _ in connection.cancel() })
    }
}
