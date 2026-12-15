import Foundation
internal import EntrevoixFFI

/// A stable reference to a provider stored in the user's catalogue.
public enum ProviderIdentifier: Codable, Equatable, Hashable, Sendable, Identifiable {
    case apple
    case codex
    case remote(UUID)

    public var id: String {
        switch self {
        case .apple: "apple"
        case .codex: "codex"
        case .remote(let id): id.uuidString
        }
    }

    public var remoteID: UUID? {
        guard case .remote(let id) = self else { return nil }
        return id
    }
}

public enum RemoteProviderKind: String, Codable, CaseIterable, Identifiable, Sendable {
    case openAI
    case openAICompatible
    case anthropic

    public var id: Self { self }
}

public struct STTCapability: Codable, Equatable, Sendable {
    public var path: String
    public var model: String
    public var uploadFormat: AudioUploadFormat

    public init(
        path: String = STTCapability.coreDefault.path,
        model: String = STTCapability.coreDefault.model,
        uploadFormat: AudioUploadFormat = STTCapability.coreDefault.uploadFormat
    ) {
        self.path = path
        self.model = model
        self.uploadFormat = uploadFormat
    }

    @usableFromInline static let coreDefault = FFIJSON.constant(
        remoteProviderCapabilityDefault(capability: .stt), as: STTCapability.self
    )

    private enum CodingKeys: String, CodingKey {
        case path, model, uploadFormat
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        path = try container.decodeIfPresent(String.self, forKey: .path) ?? "audio/transcriptions"
        model = try container.decodeIfPresent(String.self, forKey: .model) ?? "gpt-transcribe"
        uploadFormat = try container.decodeIfPresent(AudioUploadFormat.self, forKey: .uploadFormat) ?? .wav
    }
}

public struct TTTCapability: Codable, Equatable, Sendable {
    public var path: String
    public var model: String
    public var format: CleanupAPIFormat

    public init(
        path: String = TTTCapability.coreDefault.path,
        model: String = TTTCapability.coreDefault.model,
        format: CleanupAPIFormat = TTTCapability.coreDefault.format
    ) {
        self.path = path
        self.model = model
        self.format = format
    }

    @usableFromInline static let coreDefault = FFIJSON.constant(
        remoteProviderCapabilityDefault(capability: .ttt), as: TTTCapability.self
    )
}

public struct RemoteProviderProfile: Codable, Equatable, Sendable, Identifiable {
    public var id: UUID
    public var kind: RemoteProviderKind
    public var name: String
    public var baseURL: String
    public var authentication: AuthenticationMode
    public var customHeaderName: String
    public var modelsPath: String
    public var timeout: Double
    public var stt: STTCapability?
    public var ttt: TTTCapability?

    public init(
        id: UUID = UUID(),
        kind: RemoteProviderKind,
        name: String,
        baseURL: String,
        authentication: AuthenticationMode = .bearer,
        customHeaderName: String = "Authorization",
        modelsPath: String = "models",
        timeout: Double = 60,
        stt: STTCapability? = nil,
        ttt: TTTCapability? = nil
    ) {
        self.id = id
        self.kind = kind
        self.name = name
        self.baseURL = baseURL
        self.authentication = authentication
        self.customHeaderName = customHeaderName
        self.modelsPath = modelsPath
        self.timeout = timeout
        self.stt = stt
        self.ttt = ttt
        normalizeFixedOpenAIFields()
    }

    public static func openAI(id: UUID = UUID(), name: String = "OpenAI") -> Self {
        preset(.openAi, id: id, name: name)
    }

    public static func compatible(id: UUID = UUID(), name: String = "OpenAI-compatible") -> Self {
        preset(.openAiCompatible, id: id, name: name)
    }

    public static func anthropic(id: UUID = UUID(), name: String = "Anthropic") -> Self {
        preset(.anthropic, id: id, name: name)
    }

    private static func preset(_ kind: EntrevoixFFI.RemoteProviderKind, id: UUID, name: String) -> Self {
        var profile = FFIJSON.constant(remoteProviderProfileNew(kind: kind), as: Self.self)
        profile.id = id
        profile.name = name
        return profile
    }

    /// Locks the fields an OpenAI or Anthropic preset does not let the user change.
    public mutating func normalizeFixedProviderFields() {
        self = FFIJSON.transform(self) {
            try remoteProviderValidated(profileJson: $0, apiKey: "", existingNames: []).normalizedProfileJson
        }
    }

    /// Compatibility name retained for existing clients.
    public mutating func normalizeFixedOpenAIFields() {
        normalizeFixedProviderFields()
    }

    public func configuration(for capability: ProviderCapability) -> ProviderConfiguration? {
        switch capability {
        case .stt:
            guard let stt else { return nil }
            return ProviderConfiguration(
                id: id,
                name: name,
                baseURL: baseURL,
                path: stt.path,
                model: stt.model,
                authentication: authentication,
                customHeaderName: customHeaderName,
                timeout: timeout,
                audioUploadFormat: stt.uploadFormat
            )
        case .ttt:
            guard let ttt else { return nil }
            return ProviderConfiguration(id: id, name: name, baseURL: baseURL, path: ttt.path, model: ttt.model, authentication: authentication, customHeaderName: customHeaderName, timeout: timeout)
        }
    }
}

public enum ProviderCatalogEntry: Codable, Equatable, Sendable, Identifiable {
    case apple
    case codex(CodexProviderProfile)
    case remote(RemoteProviderProfile)

    public var id: ProviderIdentifier {
        switch self {
        case .apple: .apple
        case .codex: .codex
        case .remote(let profile): .remote(profile.id)
        }
    }

    public var remoteProfile: RemoteProviderProfile? {
        guard case .remote(let profile) = self else { return nil }
        return profile
    }

    public var codexProfile: CodexProviderProfile? {
        guard case .codex(let profile) = self else { return nil }
        return profile
    }

    public var supportsSTT: Bool {
        switch self {
        case .apple: true
        case .codex: false
        case .remote(let profile): profile.stt != nil
        }
    }

    public var supportsTTT: Bool {
        switch self {
        case .apple, .codex: true
        case .remote(let profile): profile.ttt != nil
        }
    }
}

public enum ProviderCapability: String, Codable, CaseIterable, Sendable {
    case stt
    case ttt
}

public enum ProviderUnavailabilityReason: String, Codable, Equatable, Sendable {
    case missingConfiguration
    case missingAPIKey
    case invalidEndpoint
    case unsupportedDevice
    case appleIntelligenceDisabled
    case modelNotReady
    case unsupportedLocale
    case speechAssetsRequired
    case speechAssetsUnavailable
    case preparationFailed
}

public enum ProviderAvailability: Codable, Equatable, Sendable {
    case available
    case unavailable(ProviderUnavailabilityReason)
}

public enum ProviderPreparationState: Codable, Equatable, Sendable {
    case checking
    case unsupported
    case downloadRequired
    case downloading(progress: Double?)
    case ready
    case failed
}

public struct ProviderUnavailableError: Error, Equatable, Sendable, UserFacingErrorProviding, LogSafeError {
    public let capability: ProviderCapability
    public let reason: ProviderUnavailabilityReason

    public init(capability: ProviderCapability, reason: ProviderUnavailabilityReason) {
        self.capability = capability
        self.reason = reason
    }

    public var userFacingMessage: UserFacingErrorMessage { .verbatim("The selected Apple model is unavailable.") }
    public var logMessage: String { "Apple \(capability.rawValue) unavailable (\(reason.rawValue))." }
}

public enum ProviderValidationIssue: Equatable, Sendable {
    case missingName
    case duplicateName
    case invalidEndpoint
    case missingCapability
    case missingRoute
    case missingModel
    case missingHeaderName
    case missingAPIKey
}

public extension RemoteProviderProfile {
    /// The issues of the profile once its preset fields are locked.
    func validationIssues(apiKey: String, existingNames: [String] = []) -> [ProviderValidationIssue] {
        // A profile the core cannot read is never saveable.
        guard let validation = try? remoteProviderValidated(
            profileJson: FFIJSON.encode(self), apiKey: apiKey, existingNames: existingNames
        ) else { return [.invalidEndpoint] }
        return validation.issues.map {
            switch $0 {
            case .missingName: .missingName
            case .duplicateName: .duplicateName
            case .invalidEndpoint: .invalidEndpoint
            case .missingCapability: .missingCapability
            case .missingRoute: .missingRoute
            case .missingModel: .missingModel
            case .missingHeaderName: .missingHeaderName
            case .missingApiKey: .missingAPIKey
            }
        }
    }
}

public extension ProviderConfiguration {
    /// Compatibility validation for schema-8 request paths. New catalogue drafts
    /// should use `RemoteProviderProfile.validationIssues` instead.
    func validationIssues(apiKey: String) -> [ProviderValidationIssue] {
        var issues: [ProviderValidationIssue] = []
        if endpointURL == nil { issues.append(.invalidEndpoint) }
        if model.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty { issues.append(.missingModel) }
        if authentication == .apiKey, customHeaderName.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty { issues.append(.missingHeaderName) }
        if authentication != .none, apiKey.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty { issues.append(.missingAPIKey) }
        return issues
    }
}
