import Foundation
internal import EntrevoixFFI

public struct AppPreferences: Codable, Equatable, Sendable {
    public static let currentSchemaVersion = 16
    public static let defaultCleanupPromptID = UUID(uuid: (0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1))

    public var schemaVersion: Int
    public var interfaceLanguage: InterfaceLanguage
    public var providerCatalog: [ProviderCatalogEntry]
    public var selectedSTTProviderID: ProviderIdentifier?
    public var selectedTTTProviderID: ProviderIdentifier?
    public var sttLanguage: TranscriptionLanguage
    public var sttFavoriteLanguages: [TranscriptionLanguage]
    public var dictationDictionary: [String]
    public var audioInputSelection: AudioInputSelection
    public var trimLeadingAndTrailingSilence: Bool
    public var reduceLongInternalPauses: Bool
    public var triggerMode: TriggerMode
    public var cleanupEnabled: Bool
    public var cleanupPrompts: [CleanupPrompt]
    public var cleanupWorkflows: [CleanupWorkflow]
    public var activeCleanupSelection: CleanupTransformationSelection?
    public var cleanupPrompt: String
    public var cleanupPromptMode: CleanupPromptMode
    public var cleanupFailurePolicy: CleanupFailurePolicy
    public var outputMode: OutputMode
    public var launchAtLogin: Bool
    public var playFeedbackSounds: Bool
    public var updateChannel: UpdateChannel
    public var hasCompletedOnboarding: Bool

    public init(
        schemaVersion: Int = AppPreferences.currentSchemaVersion,
        interfaceLanguage: InterfaceLanguage = .automatic,
        providerCatalog: [ProviderCatalogEntry] = [],
        selectedSTTProviderID: ProviderIdentifier? = nil,
        selectedTTTProviderID: ProviderIdentifier? = nil,
        sttLanguage: TranscriptionLanguage = .automatic,
        sttFavoriteLanguages: [TranscriptionLanguage] = [.french, .english],
        dictationDictionary: [String] = [],
        audioInputSelection: AudioInputSelection = .systemDefault,
        trimLeadingAndTrailingSilence: Bool = true,
        reduceLongInternalPauses: Bool = true,
        triggerMode: TriggerMode = .pushToTalk,
        cleanupEnabled: Bool = false,
        cleanupPrompt: String = AppPreferences.defaultCleanupPrompt,
        cleanupPromptMode: CleanupPromptMode = .localizedDefault,
        cleanupPrompts: [CleanupPrompt] = [CleanupPrompt(id: AppPreferences.defaultCleanupPromptID, name: "Standard", systemImageName: "wand.and.stars", instructions: AppPreferences.defaultCleanupPrompt)],
        cleanupWorkflows: [CleanupWorkflow] = [],
        activeCleanupSelection: CleanupTransformationSelection? = nil,
        activeCleanupPromptID: UUID? = nil,
        cleanupFailurePolicy: CleanupFailurePolicy = .useRawTranscript,
        outputMode: OutputMode = .paste,
        launchAtLogin: Bool = false,
        playFeedbackSounds: Bool = true,
        updateChannel: UpdateChannel = .stable,
        hasCompletedOnboarding: Bool = false
    ) {
        self.schemaVersion = schemaVersion
        self.interfaceLanguage = interfaceLanguage
        self.providerCatalog = providerCatalog
        self.selectedSTTProviderID = selectedSTTProviderID
        self.selectedTTTProviderID = selectedTTTProviderID
        self.sttLanguage = sttLanguage
        var favorites = Self.normalizedFavoriteLanguages(sttFavoriteLanguages)
        if sttLanguage != .automatic && !favorites.contains(sttLanguage) { favorites.append(sttLanguage) }
        self.sttFavoriteLanguages = favorites
        self.dictationDictionary = Self.normalizedDictationDictionary(dictationDictionary)
        self.audioInputSelection = audioInputSelection
        self.trimLeadingAndTrailingSilence = trimLeadingAndTrailingSilence
        self.reduceLongInternalPauses = reduceLongInternalPauses
        self.triggerMode = triggerMode
        self.cleanupEnabled = cleanupEnabled && selectedTTTProviderID != nil
        self.cleanupPrompts = cleanupPrompts
        self.cleanupWorkflows = cleanupWorkflows
        self.activeCleanupSelection = activeCleanupSelection
            ?? activeCleanupPromptID.map(CleanupTransformationSelection.prompt)
            ?? cleanupPrompts.first.map { .prompt($0.id) }
        self.cleanupPrompt = cleanupPrompt
        self.cleanupPromptMode = cleanupPromptMode
        self.cleanupFailurePolicy = cleanupFailurePolicy
        self.outputMode = outputMode
        self.launchAtLogin = launchAtLogin
        self.playFeedbackSounds = playFeedbackSounds
        self.updateChannel = updateChannel
        self.hasCompletedOnboarding = hasCompletedOnboarding
        normalizeProviderReferences()
    }

    /// Compatibility projection for call sites that still operate on a prompt-only selection.
    public var activeCleanupPromptID: UUID? {
        get {
            guard case .prompt(let id) = activeCleanupSelection else { return nil }
            return id
        }
        set {
            activeCleanupSelection = newValue.map(CleanupTransformationSelection.prompt)
        }
    }

    public var activeCleanupWorkflowID: UUID? {
        guard case .workflow(let id) = activeCleanupSelection else { return nil }
        return id
    }

    public func isValidCleanupSelection(_ selection: CleanupTransformationSelection?) -> Bool {
        (try? preferencesIsValidCleanupSelection(
            preferencesJson: FFIJSON.encode(self),
            selectionJson: selection.map(FFIJSON.encode)
        )) ?? false
    }

    public func cleanupFallbackSelection() -> CleanupTransformationSelection? {
        (try? preferencesCleanupFallback(preferencesJson: FFIJSON.encode(self))).flatMap { FFIJSON.decode($0) }
    }

    /// Also normalizes provider references, as the core always runs both.
    public mutating func normalizeCleanupSelection() {
        self = FFIJSON.transform(self, preferencesNormalized)
    }

    /// Adopts a synchronized prompt and workflow library, keeping a valid selection.
    public mutating func applyRemoteCleanupLibrary(_ library: CleanupLibrary) {
        self = FFIJSON.transform(self) {
            try preferencesApplyingRemoteCleanupLibrary(preferencesJson: $0, libraryJson: FFIJSON.encode(library))
        }
    }

    /// Restores the single localized default prompt.
    public mutating func resetCleanupLibrary(localizedDefaultPrompt: String) {
        self = FFIJSON.transform(self) {
            try cleanupLibraryReset(preferencesJson: $0, localizedDefaultPrompt: localizedDefaultPrompt)
        }
    }

    public static let defaultCleanupPrompt = "Clean up the transcript without changing its meaning. Correct punctuation, mistakes, and hesitations. Return only the final text."

    public var dictationDictionaryPrompt: String? {
        guard !dictationDictionary.isEmpty else { return nil }
        return dictationDictionary.joined(separator: ", ")
    }

    public func provider(for identifier: ProviderIdentifier?) -> ProviderCatalogEntry? {
        guard let identifier else { return nil }
        return providerCatalog.first { $0.id == identifier }
    }

    public func remoteProfile(for identifier: ProviderIdentifier?) -> RemoteProviderProfile? {
        provider(for: identifier)?.remoteProfile
    }

    /// Transitional projection used by the existing STT client. New UI and request
    /// assembly should resolve a catalogue entry explicitly.
    public var stt: ProviderConfiguration {
        get { remoteProfile(for: selectedSTTProviderID)?.configuration(for: .stt) ?? .openAITranscription }
        set { replaceRemoteCapability(identifier: selectedSTTProviderID, configuration: newValue, capability: .stt) }
    }

    /// Transitional projection used by the existing cleanup client.
    public var cleanupProvider: ProviderConfiguration {
        get { remoteProfile(for: selectedTTTProviderID)?.configuration(for: .ttt) ?? .openAIResponses }
        set { replaceRemoteCapability(identifier: selectedTTTProviderID, configuration: newValue, capability: .ttt) }
    }

    public var cleanupFormat: CleanupAPIFormat {
        get { remoteProfile(for: selectedTTTProviderID)?.ttt?.format ?? .responses }
        set {
            guard case .remote(let id) = selectedTTTProviderID,
                  let index = providerCatalog.firstIndex(where: { $0.id == .remote(id) }),
                  case .remote(var profile) = providerCatalog[index], var capability = profile.ttt else { return }
            capability.format = newValue
            profile.ttt = capability
            profile.normalizeFixedProviderFields()
            providerCatalog[index] = .remote(profile)
        }
    }

    /// Leaves the cleanup selection as given; `normalizeCleanupSelection()` runs both rules.
    public mutating func normalizeProviderReferences() {
        self = FFIJSON.transform(self, preferencesProviderReferencesNormalized)
    }

    private mutating func replaceRemoteCapability(identifier: ProviderIdentifier?, configuration: ProviderConfiguration, capability: ProviderCapability) {
        guard case .remote(let id) = identifier,
              let index = providerCatalog.firstIndex(where: { $0.id == .remote(id) }),
              case .remote(var profile) = providerCatalog[index] else { return }
        profile.name = configuration.name
        profile.baseURL = configuration.baseURL
        profile.authentication = configuration.authentication
        profile.customHeaderName = configuration.customHeaderName
        profile.timeout = configuration.timeout
        switch capability {
        case .stt: profile.stt = STTCapability(path: configuration.path, model: configuration.model)
        case .ttt: profile.ttt = TTTCapability(path: configuration.path, model: configuration.model, format: profile.ttt?.format ?? .responses)
        }
        profile.normalizeFixedProviderFields()
        providerCatalog[index] = .remote(profile)
    }

    public static func normalizedDictationDictionary(_ terms: [String]) -> [String] {
        dictationDictionaryNormalized(terms: terms)
    }

    // Decoding is synthesized and reads only the current schema, as the core writes it.
    // Stored and legacy payloads go through `StoredPreferences`.
    private enum CodingKeys: String, CodingKey {
        case schemaVersion, interfaceLanguage, providerCatalog, selectedSTTProviderID, selectedTTTProviderID
        case sttLanguage, sttFavoriteLanguages, dictationDictionary, audioInputSelection, trimLeadingAndTrailingSilence, reduceLongInternalPauses, triggerMode, cleanupEnabled
        case cleanupPrompts, cleanupWorkflows, activeCleanupSelection
        case cleanupPrompt, cleanupPromptMode, cleanupFailurePolicy
        case outputMode, launchAtLogin, playFeedbackSounds, updateChannel, hasCompletedOnboarding
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(schemaVersion, forKey: .schemaVersion)
        try c.encode(interfaceLanguage, forKey: .interfaceLanguage)
        try c.encode(providerCatalog, forKey: .providerCatalog)
        try c.encodeIfPresent(selectedSTTProviderID, forKey: .selectedSTTProviderID)
        try c.encodeIfPresent(selectedTTTProviderID, forKey: .selectedTTTProviderID)
        try c.encode(sttLanguage, forKey: .sttLanguage); try c.encode(sttFavoriteLanguages, forKey: .sttFavoriteLanguages)
        try c.encode(dictationDictionary, forKey: .dictationDictionary); try c.encode(audioInputSelection, forKey: .audioInputSelection); try c.encode(trimLeadingAndTrailingSilence, forKey: .trimLeadingAndTrailingSilence); try c.encode(reduceLongInternalPauses, forKey: .reduceLongInternalPauses); try c.encode(triggerMode, forKey: .triggerMode)
        try c.encode(cleanupEnabled, forKey: .cleanupEnabled); try c.encode(cleanupPrompts, forKey: .cleanupPrompts)
        try c.encode(cleanupWorkflows, forKey: .cleanupWorkflows)
        try c.encode(activeCleanupSelection, forKey: .activeCleanupSelection)
        try c.encode(cleanupPrompt, forKey: .cleanupPrompt); try c.encode(cleanupPromptMode, forKey: .cleanupPromptMode)
        try c.encode(cleanupFailurePolicy, forKey: .cleanupFailurePolicy); try c.encode(outputMode, forKey: .outputMode)
        try c.encode(launchAtLogin, forKey: .launchAtLogin); try c.encode(playFeedbackSounds, forKey: .playFeedbackSounds)
        try c.encode(updateChannel, forKey: .updateChannel)
        try c.encode(hasCompletedOnboarding, forKey: .hasCompletedOnboarding)
    }

    private static func normalizedFavoriteLanguages(_ languages: [TranscriptionLanguage]) -> [TranscriptionLanguage] {
        var result: [TranscriptionLanguage] = []
        for language in languages where language != .automatic && !result.contains(language) { result.append(language) }
        return result
    }
}
