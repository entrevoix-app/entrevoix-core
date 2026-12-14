// Rerun: see ../README.md (copies the Swift package to a scratch dir and runs FixturesGen <fixtures dir>).
import EntrevoixCore
import Foundation

// Copied verbatim from entrevoix-macos Sources/Entrevoix/Adapters/Persistence/CloudSyncJournal.swift (app-internal types).
struct CleanupState: Codable {
    var confirmed: CleanupLibrary?
    var desired: CleanupLibrary
    var revision: UInt64 = 0
    var pendingPromptUpserts: [CleanupPrompt] = []
    var pendingPromptDeletes: [UUID] = []
    var pendingWorkflowUpserts: [CleanupWorkflow] = []
    var pendingWorkflowDeletes: [UUID] = []
    var promptOrder: [UUID]?
    var workflowOrder: [UUID]?
}

struct DictionaryState: Codable {
    var confirmed: [String]?
    var desired: [String]
    var revision: UInt64 = 0
    var pendingUpserts: [String] = []
    var pendingDeletes: [String] = []
    var order: [String]?
}

struct Payload: Codable {
    var version = 1
    var cleanup: CleanupState?
    var dictionary: DictionaryState?
}

let outDir = URL(fileURLWithPath: CommandLine.arguments[1], isDirectory: true)

func id(_ n: Int) -> UUID { UUID(uuidString: String(format: "00000000-0000-0000-0000-%012d", n))! }

func write(_ name: String, _ data: Data) {
    try! data.write(to: outDir.appendingPathComponent(name + ".json"))
}

// Same encoder the app uses for UserDefaults, Keychain and CloudKit payloads.
func encode<T: Encodable>(_ value: T) -> Data { try! JSONEncoder().encode(value) }

func decodePreferences(_ data: Data) -> AppPreferences { try! JSONDecoder().decode(AppPreferences.self, from: data) }

/// Legacy decoding mints `UUID()`s; rewrite each one absent from the input to `FFFFFFFF-FFFF-FFFF-FFFF-<n>`
/// (same n across a fixture's outputs) so reruns are byte-stable and references stay visible.
func pinFreshIDs(input: Data, _ outputs: [Data]) -> [Data] {
    let pattern = /[0-9A-F]{8}-[0-9A-F]{4}-[0-9A-F]{4}-[0-9A-F]{4}-[0-9A-F]{12}/
    let known = Set(String(decoding: input, as: UTF8.self).matches(of: pattern).map { String($0.output) })
    var fresh: [String: String] = [:]
    return outputs.map { data in
        let text = String(decoding: data, as: UTF8.self).replacing(pattern) { match in
            let value = String(match.output)
            if known.contains(value) || value.hasPrefix("00000000-0000-0000-0000-") { return value }
            if let pinned = fresh[value] { return pinned }
            let pinned = String(format: "FFFFFFFF-FFFF-FFFF-FFFF-%012d", fresh.count + 1)
            fresh[value] = pinned
            return pinned
        }
        return Data(text.utf8)
    }
}

/// Writes `<name>.json` (input bytes), `<name>.decoded.json` (decode only) and `<name>.expected.json`
/// (app load path: decode, migrate with the English default prompt, then the schema stamp `save` applies).
func legacy(_ name: String, _ data: Data) {
    let decoded = decodePreferences(data)
    var loaded = PreferencesMigrator.migrate(decoded, localizedDefaultPrompt: AppPreferences.defaultCleanupPrompt)
    loaded.schemaVersion = AppPreferences.currentSchemaVersion
    let outputs = pinFreshIDs(input: data, [encode(decoded), encode(loaded)])
    write(name, data)
    write(name + ".decoded", outputs[0])
    write(name + ".expected", outputs[1])
}

func legacy(_ name: String, _ json: String) { legacy(name, Data(json.utf8)) }
func legacy(_ name: String, _ value: AppPreferences) { legacy(name, encode(value)) }

// MARK: Current preferences

write("preferences_default", encode(AppPreferences()))

let frenchPrompt = CleanupPrompt(
    id: id(13),
    name: "Écriture “soignée”",
    systemImageName: "quote.bubble",
    instructions: "Corrige l’orthographe.\nGarde le \"tutoiement\" et les accents : é à ç.\tFin\\"
)
let codePrompt = CleanupPrompt(id: id(11), name: "Code", systemImageName: "terminal", instructions: "Keep code exact.")
var compatibleSTT = RemoteProviderProfile(
    id: id(22),
    kind: .openAICompatible,
    name: "Local Whisper",
    baseURL: "http://127.0.0.1:8001/v1",
    authentication: .none,
    customHeaderName: "",
    modelsPath: "",
    timeout: 12.5,
    stt: STTCapability(path: "audio/transcriptions", model: "whisper-large-v3", uploadFormat: .m4aAAC),
    ttt: TTTCapability(path: "chat/completions", model: "llama-3", format: .chatCompletions)
)
compatibleSTT.normalizeFixedProviderFields()
let full = AppPreferences(
    interfaceLanguage: .french,
    providerCatalog: [
        .apple,
        .codex(CodexProviderProfile(model: .gpt55)),
        .remote(.openAI(id: id(20), name: "OpenAI perso")),
        .remote(.anthropic(id: id(21))),
        .remote(compatibleSTT),
        .remote(RemoteProviderProfile(
            id: id(23),
            kind: .openAICompatible,
            name: "Gateway",
            baseURL: "https://gateway.example/api",
            authentication: .apiKey,
            customHeaderName: "X-Key",
            modelsPath: "v1/models",
            timeout: 30,
            stt: nil,
            ttt: TTTCapability(path: "responses", model: "gpt-5-mini", format: .responses)
        ))
    ],
    selectedSTTProviderID: .remote(id(22)),
    selectedTTTProviderID: .remote(id(23)),
    sttLanguage: .german,
    sttFavoriteLanguages: TranscriptionLanguage.selectableCases,
    dictationDictionary: ["Symfony", "CapRover", "Entrevoix"],
    audioInputSelection: .device(AudioInputDeviceReference(uid: "BuiltInMicrophoneDevice", name: "Micro MacBook Pro")),
    trimLeadingAndTrailingSilence: false,
    reduceLongInternalPauses: false,
    triggerMode: .toggle,
    cleanupEnabled: true,
    cleanupPrompt: "Keep my wording",
    cleanupPromptMode: .custom,
    cleanupPrompts: [frenchPrompt, codePrompt],
    cleanupWorkflows: [CleanupWorkflow(id: id(30), name: "Écrire puis coder", promptIDs: [id(13), id(11)])],
    activeCleanupSelection: .workflow(id(30)),
    cleanupFailurePolicy: .stop,
    outputMode: .clipboard,
    launchAtLogin: true,
    playFeedbackSounds: false,
    updateChannel: .development,
    hasCompletedOnboarding: true
)
write("preferences_full", encode(full))

// One file per case index so every scalar enum case appears in some stored preferences.
let codexModels = CodexModel.allCases
for index in codexModels.indices {
    func pick<T>(_ cases: [T]) -> T { cases[index % cases.count] }
    let selection: CleanupTransformationSelection? = pick([nil, .prompt(id(11)), .workflow(id(30))])
    let value = AppPreferences(
        interfaceLanguage: pick(InterfaceLanguage.allCases),
        providerCatalog: [.codex(CodexProviderProfile(model: codexModels[index])), .apple],
        selectedSTTProviderID: .apple,
        selectedTTTProviderID: .codex,
        sttLanguage: pick(TranscriptionLanguage.allCases),
        audioInputSelection: pick([.systemDefault, .device(AudioInputDeviceReference(uid: "usb-mic", name: "USB Microphone"))]),
        triggerMode: pick(TriggerMode.allCases),
        cleanupEnabled: index % 2 == 0,
        cleanupPromptMode: pick([CleanupPromptMode.localizedDefault, .custom, .legacyDefaultPendingChoice]),
        cleanupPrompts: [codePrompt],
        cleanupWorkflows: [CleanupWorkflow(id: id(30), name: "Flow", promptIDs: [id(11)])],
        activeCleanupSelection: selection,
        cleanupFailurePolicy: pick(CleanupFailurePolicy.allCases),
        outputMode: pick(OutputMode.allCases),
        updateChannel: pick(UpdateChannel.allCases),
        hasCompletedOnboarding: true
    )
    // The initializer turns a nil selection into the first prompt; force a stored null.
    var stored = value
    stored.activeCleanupSelection = selection
    write("preferences_case_\(index)", encode(stored))
}

for format in AudioUploadFormat.allCases {
    func preferences(_ format: AudioUploadFormat) -> AppPreferences {
        AppPreferences(
            providerCatalog: [.remote(RemoteProviderProfile(
                id: id(40),
                kind: .openAI,
                name: "OpenAI",
                baseURL: "https://api.openai.com/v1",
                stt: STTCapability(model: "gpt-transcribe", uploadFormat: format),
                ttt: nil
            ))],
            selectedSTTProviderID: .remote(id(40))
        )
    }
    write("upload_format_\(format.rawValue)", encode(preferences(format)))
    // Rust decodes a stored flac as wav (AGENTS.md); Swift still has the case, so encode the wav twin.
    if format == .flac { write("upload_format_flac.expected", encode(preferences(.wav))) }
}

// MARK: Cleanup library and export

write("cleanup_prompt_export", try! CleanupPromptExport(prompts: [
    CleanupPrompt(id: id(10), name: "Writing", systemImageName: "quote.bubble", instructions: "Improve writing."),
    CleanupPrompt(id: id(11), name: "Code", systemImageName: "terminal", instructions: "Keep code exact."),
    frenchPrompt,
    CleanupPrompt(id: id(14), name: "Input/Output", systemImageName: "terminal", instructions: "Use and/or, keep https://example.com/a/b as is."),
    CleanupPrompt(id: AppPreferences.defaultCleanupPromptID, name: "Standard", systemImageName: "wand.and.stars", instructions: AppPreferences.defaultCleanupPrompt)
]).encodedJSON())
write("cleanup_prompt_export_unsupported_format", Data(#"{"format":"other.prompts","version":1,"prompts":[]}"#.utf8))
write("cleanup_prompt_export_unsupported_version", Data(#"{"format":"entrevoix.cleanup-prompts","version":2,"prompts":[]}"#.utf8))

let workflow = CleanupWorkflow(id: id(30), name: "Écrire puis coder", promptIDs: [id(13), id(11)])
write("cleanup_prompt", encode(frenchPrompt))
write("cleanup_workflow", encode(workflow))
write("cleanup_library", encode(CleanupLibrary(prompts: [frenchPrompt, codePrompt], workflows: [workflow])))
write("dictionary_term", encode("Café “Symfony”"))

write("cloud_sync_journal_empty", encode(Payload()))
write("cloud_sync_journal", encode(Payload(
    cleanup: CleanupState(
        confirmed: CleanupLibrary(prompts: [codePrompt], workflows: []),
        desired: CleanupLibrary(prompts: [frenchPrompt, codePrompt], workflows: [workflow]),
        revision: 3,
        pendingPromptUpserts: [frenchPrompt],
        pendingPromptDeletes: [id(12)],
        pendingWorkflowUpserts: [workflow],
        pendingWorkflowDeletes: [id(31)],
        promptOrder: [id(13), id(11)],
        workflowOrder: nil
    ),
    dictionary: DictionaryState(
        confirmed: nil,
        desired: ["Symfony", "CapRover"],
        revision: 18_446_744_073_709_551_615,
        pendingUpserts: ["CapRover"],
        pendingDeletes: ["Old"],
        order: ["Symfony", "CapRover"]
    )
)))

// MARK: Providers

var configurations: [ProviderConfiguration] = []
for profile in [RemoteProviderProfile.openAI(id: id(50)), .anthropic(id: id(51)), .compatible(id: id(52))] {
    for capability in ProviderCapability.allCases {
        if let configuration = profile.configuration(for: capability) { configurations.append(configuration) }
    }
}
var transcription = ProviderConfiguration.openAITranscription
transcription.id = id(53)
var responses = ProviderConfiguration.openAIResponses
responses.id = id(54)
configurations += [transcription, responses]
for (offset, model) in CodexModel.allCases.enumerated() {
    var codex = ProviderConfiguration.codexResponses(model: model)
    codex.id = id(60 + offset)
    configurations.append(codex)
}
configurations.append(ProviderConfiguration(id: id(70), name: "Custom", baseURL: "https://stt.example", path: "audio/transcriptions", model: "m", authentication: .apiKey, customHeaderName: "X-Key", timeout: 0.25, audioUploadFormat: .m4aAAC))
write("provider_configurations", encode(configurations))
write("provider_catalog_entries", encode([
    ProviderCatalogEntry.apple,
    .codex(CodexProviderProfile()),
    .remote(.openAI(id: id(50))),
    .remote(.anthropic(id: id(51))),
    .remote(.compatible(id: id(52)))
]))

// MARK: Keychain (fake values only)

write("codex_credentials", encode(CodexCredentials(
    accessToken: "fake-access-token",
    refreshToken: "fake-refresh-token",
    expiresAt: Date(timeIntervalSinceReferenceDate: 800_000_000.125),
    accountID: "fake-account",
    computeResidency: "us"
)))
write("codex_credentials_minimal", encode(CodexCredentials(
    accessToken: "fake-access-token",
    refreshToken: "fake-refresh-token",
    expiresAt: Date(timeIntervalSince1970: 1_800_000_000)
)))
write("keychain_secrets", encode([id(20).uuidString: "fake-openai-key", id(23).uuidString: "fake-gateway-key"]))

// MARK: Legacy literals copied from the Swift tests (random UUIDs replaced by fixed ones)

// PersistenceAndLoggingTests.testSchemaEightPreferencesMigrateToTwoSelectedCompatibleProfiles
legacy("legacy_schema8", """
{"schemaVersion":8,"stt":{"id":"\(id(80).uuidString)","name":"Old STT","baseURL":"https://stt.example","path":"audio/transcriptions","model":"stt-model","authentication":"bearer","customHeaderName":"Authorization","timeout":20},"cleanupProvider":{"id":"\(id(81).uuidString)","name":"Old TTT","baseURL":"https://ttt.example","path":"chat/completions","model":"ttt-model","authentication":"apiKey","customHeaderName":"X-Key","timeout":30},"cleanupFormat":"chatCompletions","cleanupEnabled":true}
""")
// PersistenceAndLoggingTests.testSchemaEightCollisionAllocatesACleanupIdentifierAndRecordsSecretCopy
legacy("legacy_schema8_collision", """
{"schemaVersion":8,"stt":{"id":"\(id(82).uuidString)","name":"STT","baseURL":"https://example.com","path":"audio/transcriptions","model":"stt","authentication":"bearer","customHeaderName":"Authorization","timeout":20},"cleanupProvider":{"id":"\(id(82).uuidString)","name":"TTT","baseURL":"https://example.com","path":"responses","model":"ttt","authentication":"bearer","customHeaderName":"Authorization","timeout":20}}
""")
// PersistenceAndLoggingTests.testMissingAudioInputSelectionDefaultsToMacOSSystemInput
legacy("legacy_schema12_minimal", "{\"schemaVersion\":12}")
// PersistenceAndLoggingTests.testMissingFieldsUseCurrentDefaults
legacy("legacy_schema4_minimal", "{\"schemaVersion\":4}")
// PersistenceAndLoggingTests.testTranscriptionLanguageCodesAndLegacyMigration
legacy("legacy_schema6_languages", "{\"schemaVersion\":6,\"sttPrompt\":\"legacy context\",\"dictationDictionary\":[\"  Symfony \",\"CapRover\",\"Symfony\",\"  \"],\"sttLanguage\":\"de-DE\",\"sttFavoriteLanguages\":[\"fr\",\"fr\",\"automatic\",\"invalid\",\"en\"]}")
// PersistenceAndLoggingTests.testLocalizationDefaultsAndLegacyPromptMigration / testPreferencesMigratorRepairsLegacyAndLocalizedPrompts
legacy("legacy_schema4_default_prompt", "{\"schemaVersion\":4,\"cleanupPrompt\":\"\(AppPreferences.defaultCleanupPrompt)\"}")
// PersistenceAndLoggingTests.testLocalizationDefaultsAndLegacyPromptMigration
legacy("legacy_schema4_custom_prompt", "{\"schemaVersion\":4,\"cleanupPrompt\":\"Keep my wording\"}")
// PersistenceAndLoggingTests.testSchemaFiveCustomPromptDecodesAsEditableLibraryEntry
legacy("legacy_schema5_custom_prompt", "{\"schemaVersion\":5,\"cleanupPrompt\":\"Keep my wording\",\"cleanupPromptMode\":\"custom\"}")
// PersistenceAndLoggingTests.testLegacyPreferencesSkipOnboarding
legacy("legacy_schema3_minimal", "{\"schemaVersion\":3}")
// UpdateChannelTests.testUnknownOrMissingChannelFallsBackToStable
legacy("legacy_schema10_unknown_channel", "{\"schemaVersion\":10,\"updateChannel\":\"nightly\"}")
legacy("legacy_schema10_minimal", "{\"schemaVersion\":10}")
// PersistenceAndLoggingTests.testPreferencesMigratorPreservesCustomPromptAndRepairsReference
legacy("legacy_schema6_dangling_selection", AppPreferences(
    schemaVersion: 6,
    cleanupPrompts: [CleanupPrompt(id: id(90), name: "Custom", systemImageName: "quote.bubble", instructions: "Keep wording")],
    activeCleanupPromptID: id(91)
))
// PersistenceAndLoggingTests.testSchemaTwelvePreferencesMigrateToCurrentAudioInputSchema
legacy("legacy_schema12_constructed", AppPreferences(schemaVersion: 12))
// UpdateChannelTests.testSchemaTenPreferencesMigrateToCurrentSchemaWithStableChannel
legacy("legacy_schema10_constructed", AppPreferences(schemaVersion: 10))

// ProviderConfigurationTests.testSTTUploadFormatDefaultsToWAVAndFlowsIntoRequestConfiguration
let sttLegacy = Data(#"{"path":"audio/transcriptions","model":"whisper-1"}"#.utf8)
write("legacy_stt_capability", sttLegacy)
write("legacy_stt_capability.decoded", encode(try! JSONDecoder().decode(STTCapability.self, from: sttLegacy)))

// MARK: PreferencesPersistenceTests store fixtures (built with JSONSerialization, as the tests do)

let storeOriginal = AppPreferences(trimLeadingAndTrailingSilence: false, reduceLongInternalPauses: false, outputMode: .clipboard)
for schema in ["missing", "null", "legacy"] {
    var json = try! JSONSerialization.jsonObject(with: encode(storeOriginal)) as! [String: Any]
    switch schema {
    case "missing": json.removeValue(forKey: "schemaVersion")
    case "null": json["schemaVersion"] = NSNull()
    default: json["schemaVersion"] = 8
    }
    let data = try! JSONSerialization.data(withJSONObject: json, options: [.sortedKeys])
    write("store_schema_\(schema)", data)
    write("store_schema_\(schema).decoded", encode(decodePreferences(data)))
}

func futurePreferencesData(_ variant: String) -> Data {
    let preferences = AppPreferences(
        schemaVersion: AppPreferences.currentSchemaVersion + 1,
        providerCatalog: [.remote(.compatible(id: id(100)))]
    )
    var json = try! JSONSerialization.jsonObject(with: encode(preferences)) as! [String: Any]
    if variant == "triggerMode" || variant == "all" { json["triggerMode"] = "future" }
    if variant == "outputMode" || variant == "all" { json["outputMode"] = "future" }
    if variant == "cleanupEnabled" || variant == "all" { json["cleanupEnabled"] = "changed-type" }
    if variant == "providerKind" || variant == "all" {
        var catalog = json["providerCatalog"] as! [[String: Any]]
        var remote = catalog[0]["remote"] as! [String: Any]
        var profile = remote["_0"] as! [String: Any]
        profile["kind"] = "future"
        remote["_0"] = profile
        catalog[0]["remote"] = remote
        json["providerCatalog"] = catalog
    }
    return try! JSONSerialization.data(withJSONObject: json, options: [.sortedKeys])
}

for variant in ["triggerMode", "outputMode", "providerKind", "cleanupEnabled", "all"] {
    let future = futurePreferencesData(variant)
    precondition((try? JSONDecoder().decode(AppPreferences.self, from: future)) == nil)
    write("store_future_\(variant)", future)
    var json = try! JSONSerialization.jsonObject(with: future) as! [String: Any]
    json["schemaVersion"] = AppPreferences.currentSchemaVersion
    let invalid = try! JSONSerialization.data(withJSONObject: json, options: [.sortedKeys])
    precondition((try? JSONDecoder().decode(AppPreferences.self, from: invalid)) == nil)
    write("store_invalid_\(variant)", invalid)
}
var invalidHeader = try! JSONSerialization.jsonObject(with: encode(storeOriginal)) as! [String: Any]
invalidHeader["schemaVersion"] = "invalid"
write("store_invalid_header", try! JSONSerialization.data(withJSONObject: invalidHeader, options: [.sortedKeys]))
