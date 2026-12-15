import Foundation

/// Values cross the Rust core as JSON: Swift encodes, Rust applies the rule, Swift decodes.
enum FFIJSON {
    static func encode<T: Encodable>(_ value: T) -> String {
        String(decoding: (try? JSONEncoder().encode(value)) ?? Data(), as: UTF8.self)
    }

    static func decode<T: Decodable>(_ json: String, as type: T.Type = T.self) -> T? {
        try? JSONDecoder().decode(type, from: Data(json.utf8))
    }

    /// A core constant. The bindings ship with the binary, so a decode failure is a build bug.
    static func constant<T: Decodable>(_ json: String, as type: T.Type = T.self) -> T {
        guard let value = decode(json, as: type) else { preconditionFailure("Core JSON for \(T.self) did not decode.") }
        return value
    }

    /// Applies a core rule to `value`. Swift-encoded values always decode in Rust; should that
    /// contract break, the value is kept unchanged rather than lost.
    static func transform<T: Codable>(
        _ value: T,
        _ rule: (String) throws -> String,
        onFailure: () -> Void = {}
    ) -> T {
        guard let result = (try? rule(encode(value))).flatMap({ decode($0, as: T.self) }) else {
            onFailure()
            return value
        }
        return result
    }
}
