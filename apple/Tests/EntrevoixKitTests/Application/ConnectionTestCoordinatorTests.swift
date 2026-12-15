import Foundation
import XCTest
@testable import EntrevoixKit

// The facade runs the Rust connection test, which builds its request from the preferences when
// it starts and shares the dictation coordinator's session arbiter. It transcribes through the
// core's HTTP service against a loopback stub. Request-precedence checks of the Swift coordinator
// live in `crates/entrevoix-core/tests/connection_test_coordinator.rs`.
final class ConnectionTestCoordinatorTests: XCTestCase {
    @MainActor
    func testFinishUsesTheRequestFrozenAtStart() async throws {
        let fixture = try await StopFixture.make()
        defer { fixture.removeFiles() }
        fixture.coordinator.start()
        await waitUntil("recording") { fixture.coordinator.state == .recording }
        fixture.preferences.update(remotePreferences(fixture.profile, language: .english))
        fixture.clock.advance(by: 1)
        fixture.coordinator.finish()
        await waitUntil("capture deleted") { !fixture.exists }
        await waitUntil("succeeded") { fixture.coordinator.state == .succeeded(characterCount: 2) }
        XCTAssertEqual(fixture.events, [.recordingStarted, .recordingStopped, .succeeded])
        let calls = await fixture.server.calls
        XCTAssertEqual(calls.map(\.language), ["fr"])
        XCTAssertEqual(calls.map(\.authorization), ["Bearer test-key"])
        fixture.assertLeaseAvailable()
    }

    @MainActor
    func testStartWithoutAUsableProviderStaysIdle() async throws {
        var preferences = applePreferences()
        preferences.selectedSTTProviderID = nil
        let fixture = try await StopFixture.make(preferences: preferences)
        defer { fixture.removeFiles() }
        fixture.coordinator.start()
        XCTAssertEqual(fixture.coordinator.state, .idle)
        XCTAssertTrue(fixture.events.isEmpty)
        XCTAssertEqual(fixture.recorder.startCount, 0)
    }

    @MainActor
    func testStartIsIgnoredWhileDictationIsActive() async throws {
        let fixture = try await StopFixture.make()
        defer { fixture.removeFiles() }
        fixture.dictation.startRecording()
        XCTAssertEqual(fixture.dictation.state, .requestingPermission)
        fixture.coordinator.start()
        XCTAssertEqual(fixture.coordinator.state, .idle)
        fixture.dictation.cancelRecording()
    }

    @MainActor
    func testFinishIgnoresIdleAndPendingPermissionThenCompletesNewRecording() async throws {
        let permission = PendingPermissionProvider()
        let fixture = try await StopFixture.make(permission: permission)
        defer { fixture.removeFiles(); permission.resolvePermission(true) }
        var snapshots: [ConnectionTestSnapshot] = []
        fixture.coordinator.onSnapshot = { snapshots.append($0) }
        let initialSnapshots = snapshots
        fixture.coordinator.finish()
        XCTAssertEqual(snapshots, initialSnapshots)
        XCTAssertTrue(fixture.events.isEmpty)
        XCTAssertEqual(fixture.recorder.startCount + fixture.recorder.stopCount + fixture.recorder.cancelCount, 0)
        fixture.coordinator.start()
        await waitUntil("permission suspended") { permission.isPending }
        let pendingSnapshots = snapshots
        fixture.coordinator.finish()
        XCTAssertEqual(fixture.coordinator.state, .requestingPermission)
        XCTAssertEqual(snapshots, pendingSnapshots)
        XCTAssertTrue(permission.isPending)
        XCTAssertTrue(fixture.events.isEmpty)
        XCTAssertEqual(fixture.recorder.startCount + fixture.recorder.stopCount + fixture.recorder.cancelCount, 0)
        fixture.coordinator.cancel()
        permission.resolvePermission(true)
        XCTAssertEqual(fixture.coordinator.state, .idle)
        XCTAssertEqual(fixture.recorder.startCount, 0)
        fixture.coordinator.start()
        await waitUntil("second permission suspended") { permission.isPending }
        XCTAssertEqual(fixture.recorder.startCount, 0)
        permission.resolvePermission(true)
        await waitUntil("new recording") { fixture.coordinator.state == .recording }
        fixture.clock.advance(by: 1)
        fixture.coordinator.finish()
        await waitUntil("new capture cleanup") { !fixture.exists }
        await waitUntil("succeeded") { fixture.coordinator.state == .succeeded(characterCount: 2) }
    }

    @MainActor
    func testFinishHonorsExactMinimumDuration() async throws {
        for duration in [0.249, 0.250] {
            let fixture = try await StopFixture.make()
            defer { fixture.removeFiles() }
            fixture.coordinator.start()
            await waitUntil("recording") { fixture.coordinator.state == .recording }
            fixture.recorder.recordingURL = fixture.url
            fixture.clock.advance(by: duration)
            fixture.coordinator.finish()
            await waitUntil("capture cleanup") { !fixture.exists }
            await waitUntil("terminal state") { fixture.coordinator.state.isInactive }
            XCTAssertEqual(fixture.coordinator.state, duration < 0.25 ? .failed(.insufficientAudio) : .succeeded(characterCount: 2))
            XCTAssertEqual(fixture.recorder.cancelCount, duration < 0.25 ? 1 : 0)
            let calls = await fixture.server.calls
            XCTAssertEqual(calls.count, duration < 0.25 ? 0 : 1)
        }
    }

    @MainActor
    private final class StopFixture {
        let url: URL
        let recorder = RecorderSpy()
        let server: TranscriptionServerStub
        let profile: RemoteProviderProfile
        let clock = MutableDate()
        let preferences: PreferencesSnapshot
        let dictation: DictationCoordinator
        let coordinator: ConnectionTestCoordinator
        var events: [ConnectionTestEvent] = []

        static func make(
            permission: any MicrophonePermissionRequesting = PermissionSpy(),
            preferences: AppPreferences? = nil
        ) async throws -> StopFixture {
            try StopFixture(server: await TranscriptionServerStub.start(reply: "ok"), permission: permission, preferences: preferences)
        }

        private init(
            server: TranscriptionServerStub,
            permission: any MicrophonePermissionRequesting,
            preferences: AppPreferences?
        ) throws {
            url = try temporaryAudioFile()
            recorder.stopURL = url
            self.server = server
            profile = server.profile()
            self.preferences = PreferencesSnapshot(preferences ?? remotePreferences(profile))
            (coordinator, dictation) = makeConnectionTest(
                recorder: recorder, permission: permission, preferences: self.preferences,
                secrets: MemorySecretStore([profile.id: "test-key"]), clock: clock
            )
            coordinator.onEvent = { [weak self] in self?.events.append($0) }
        }
        var exists: Bool { FileManager.default.fileExists(atPath: url.path) }
        func removeFiles() {
            coordinator.onSnapshot = nil
            coordinator.onEvent = nil
            coordinator.cancel()
            try? FileManager.default.removeItem(at: url)
            Task { await server.stop() }
        }
        func assertLeaseAvailable() {
            assertDictationCanStart(dictation, true)
        }
    }

    @MainActor
    func testLateCompletionIsolationTranscription() async throws {
        for outcome in ["success", "failure"] {
            try await assertLateCompletion(outcome)
        }
    }

    @MainActor
    func testLateCompletionIsolationTrimming() async throws {
        for outcome in ["unchanged", "trimmed", "noSpeech"] {
            try await assertLateCompletion(outcome)
        }
    }

    @MainActor
    private func assertLateCompletion(_ outcome: String) async throws {
        let fixture = try await Fixture.make()
        defer { fixture.removeFiles() }
        let trimming = !["success", "failure"].contains(outcome)
        var events: [ConnectionTestEvent] = []
        fixture.coordinator.onEvent = { events.append($0) }
        await fixture.startA(trimming: trimming)
        fixture.finishA()
        XCTAssertEqual(fixture.coordinator.state, .testing)
        guard fixture.coordinator.state == .testing else { return }
        await fixture.waitForA(trimming: trimming)
        fixture.coordinator.cancel()
        fixture.startB()
        await waitUntil("B recording") { fixture.coordinator.state == .recording }
        let snapshotB = fixture.coordinator.snapshot
        let eventsBefore = events
        switch outcome {
        case "success": await fixture.server.succeed(with: "late")
        case "failure": await fixture.server.fail()
        case "unchanged": await fixture.trimmer.resolve(.unchanged(fixture.original))
        case "trimmed": await fixture.trimmer.resolve(.trimmed(fixture.trimmed))
        default: await fixture.trimmer.resolve(.noSpeechDetected)
        }
        await fixture.waitForCleanup(outcome == "trimmed" ? fixture.trimmed : fixture.original)
        XCTAssertEqual(fixture.coordinator.snapshot, snapshotB, outcome)
        XCTAssertEqual(events, eventsBefore, outcome)
        XCTAssertFalse(fixture.exists(fixture.original), outcome)
        if outcome == "trimmed" { XCTAssertFalse(fixture.exists(fixture.trimmed)) }
        XCTAssertTrue(fixture.exists(fixture.replacement), outcome)
        fixture.assertLeaseHeld()
        let calls = await fixture.server.calls
        XCTAssertEqual(calls.count, trimming ? 0 : 1, "Old trim must not start transcription")
        try await fixture.completeB(events: { events })
    }

    @MainActor
    func testReentrantCallbacksPreserveReplacement() async throws {
        for boundary in [
            "requestingPermission", "recording", "testing", "successSnapshot",
            "failureSnapshot", "noSpeechSnapshot", "idle", "recordingStarted",
            "recordingStopped", "succeeded", "failed"
        ] {
            try await assertReentrantCallback(boundary)
        }
    }

    @MainActor
    private func assertReentrantCallback(_ boundary: String) async throws {
        let fixture = try await Fixture.make()
        defer { fixture.removeFiles() }
        let coordinator = fixture.coordinator
        var restarted = false
        var eventsAfterRestart: [ConnectionTestEvent] = []
        var snapshotsAfterRestart: [ConnectionTestState] = []
        let restart: () -> Void = {
            guard !restarted else { return }
            restarted = true
            coordinator.cancel()
            fixture.startB()
        }
        coordinator.onSnapshot = { snapshot in
            if restarted, snapshot.state == .requestingPermission || !snapshotsAfterRestart.isEmpty {
                snapshotsAfterRestart.append(snapshot.state)
            }
            guard !restarted, boundary != "idle" else { return }
            let target: ConnectionTestState?
            switch boundary {
            case "requestingPermission": target = .requestingPermission
            case "recording": target = .recording
            case "testing": target = .testing
            case "successSnapshot": target = .succeeded(characterCount: 8)
            case "failureSnapshot": target = .failed(.transcriptionFailed(message: visibleFailure))
            case "noSpeechSnapshot": target = .failed(.noSpeechDetected)
            case "idle": target = .idle
            default: target = nil
            }
            if snapshot.state == target { restart() }
        }
        coordinator.onEvent = { event in
            if restarted { eventsAfterRestart.append(event) }
            let target: ConnectionTestEvent?
            switch boundary {
            case "recordingStarted": target = .recordingStarted
            case "recordingStopped": target = .recordingStopped
            case "succeeded": target = .succeeded
            case "failed": target = .failed
            default: target = nil
            }
            if event == target { restart() }
        }
        // Installing onSnapshot publishes initial idle; arm only through A's cancellation outcome.
        if boundary == "idle" {
            coordinator.onSnapshot = nil
        }
        let early = ["requestingPermission", "recording", "recordingStarted"].contains(boundary)
        let finishBoundary = ["testing", "recordingStopped"].contains(boundary)
        await fixture.startA(trimming: !early && !finishBoundary)
        if !early {
            if boundary == "idle" {
                coordinator.onSnapshot = { snapshot in
                    if restarted, snapshot.state == .requestingPermission || !snapshotsAfterRestart.isEmpty {
                        snapshotsAfterRestart.append(snapshot.state)
                    }
                    if !restarted, snapshot.state == .idle { restart() }
                }
            }
            fixture.finishA()
            if finishBoundary {
                // A correctly guarded finish may return before scheduling transcription.
                await waitUntil("A cleaned or suspended") {
                    if !fixture.exists(fixture.original) { return true }
                    if await fixture.trimmer.calls.count == 1 { return true }
                    return await fixture.server.calls.count == 1
                }
                if await fixture.trimmer.calls.count == 1 {
                    await fixture.trimmer.resolve(.unchanged(fixture.original))
                    await waitUntil("A cleaned or transcribing") {
                        if !fixture.exists(fixture.original) { return true }
                        return await fixture.server.calls.count == 1
                    }
                }
                if await fixture.server.calls.count == 1 {
                    await fixture.server.succeed(with: "late")
                }
            } else if boundary == "noSpeechSnapshot" {
                await fixture.waitForA(trimming: true)
                await fixture.trimmer.resolve(.noSpeechDetected)
            } else {
                await fixture.waitForA(trimming: true)
                await fixture.trimmer.resolve(.unchanged(fixture.original))
                if !restarted {
                    await fixture.waitForA(trimming: false)
                    if ["failureSnapshot", "failed"].contains(boundary) {
                        await fixture.server.fail()
                    } else if boundary == "idle" {
                        // No HTTP cancellation exists: cancel while A transcribes.
                        coordinator.cancel()
                    } else {
                        await fixture.server.succeed(with: "verified")
                    }
                }
            }
            await fixture.waitForCleanup(fixture.original)
        }
        await waitUntil("replacement recording at \(boundary)") { restarted && coordinator.state == .recording }
        XCTAssertTrue(restarted, boundary)
        XCTAssertEqual(snapshotsAfterRestart, [.requestingPermission, .recording], boundary)
        XCTAssertEqual(eventsAfterRestart, [.recordingStarted], boundary)
        XCTAssertTrue(fixture.exists(fixture.replacement), boundary)
        fixture.assertLeaseHeld()
        coordinator.onSnapshot = nil
        try await fixture.completeB(events: { eventsAfterRestart })
    }

    @MainActor
    func testTerminalCleanup() async throws {
        for outcome in ["success", "failure", "cancellation", "noSpeech", "cancel"] {
            let fixture = try await Fixture.make()
            defer { fixture.removeFiles() }
            var events: [ConnectionTestEvent] = []
            fixture.coordinator.onEvent = { events.append($0) }
            await fixture.startA(trimming: true)
            fixture.finishA()
            await fixture.waitForA(trimming: true)
            let expectedState: ConnectionTestState
            let expectedEvents: [ConnectionTestEvent]
            if outcome == "noSpeech" {
                await fixture.trimmer.resolve(.noSpeechDetected)
                expectedState = .failed(.noSpeechDetected)
                expectedEvents = [.failed]
            } else if outcome == "cancel" {
                fixture.coordinator.cancel()
                await fixture.trimmer.resolve(.trimmed(fixture.trimmed))
                expectedState = .idle
                expectedEvents = []
            } else {
                await fixture.trimmer.resolve(.trimmed(fixture.trimmed))
                await fixture.waitForA(trimming: false)
                switch outcome {
                case "success":
                    await fixture.server.succeed(with: "verified")
                    expectedState = .succeeded(characterCount: 8)
                    expectedEvents = [.succeeded]
                case "failure":
                    await fixture.server.fail()
                    expectedState = .failed(.transcriptionFailed(message: visibleFailure))
                    expectedEvents = [.failed]
                default:
                    // No HTTP cancellation exists: cancel while the request is pending.
                    fixture.coordinator.cancel()
                    await fixture.server.fail()
                    expectedState = .idle
                    expectedEvents = []
                }
            }
            await fixture.waitForCleanup(outcome == "noSpeech" ? fixture.original : fixture.trimmed)
            await waitUntil("terminal state: \(outcome)") { fixture.coordinator.state == expectedState }
            XCTAssertEqual(events.filter { $0 == .succeeded || $0 == .failed }, expectedEvents, outcome)
            XCTAssertFalse(fixture.exists(fixture.original), outcome)
            if outcome != "noSpeech" { XCTAssertFalse(fixture.exists(fixture.trimmed), outcome) }
            fixture.assertLeaseAvailable()
        }
    }

    @MainActor
    private final class Fixture {
        let original: URL
        let replacement: URL
        let trimmed: URL
        let recorder = RecorderSpy()
        let server: TranscriptionServerStub
        let profile: RemoteProviderProfile
        let trimmer = ControlledCaptureTrimmer()
        let clock = MutableDate()
        let preferences: PreferencesSnapshot
        let dictation: DictationCoordinator
        let coordinator: ConnectionTestCoordinator
        let inputB = AudioInputSelection.device(.init(uid: "session-b", name: "B microphone"))

        static func make() async throws -> Fixture {
            try Fixture(server: await TranscriptionServerStub.start())
        }

        private init(server: TranscriptionServerStub) throws {
            original = try temporaryAudioFile()
            replacement = try temporaryAudioFile()
            trimmed = try temporaryAudioFile()
            self.server = server
            profile = server.profile()
            preferences = PreferencesSnapshot(remotePreferences(profile))
            (coordinator, dictation) = makeConnectionTest(
                recorder: recorder, trimmer: trimmer, preferences: preferences,
                secrets: MemorySecretStore([profile.id: "test-key"]), clock: clock
            )
            recorder.stopURL = original
        }

        func exists(_ url: URL) -> Bool { FileManager.default.fileExists(atPath: url.path) }
        func removeFiles() {
            coordinator.onSnapshot = nil
            coordinator.onEvent = nil
            coordinator.cancel()
            for url in [original, replacement, trimmed] { try? FileManager.default.removeItem(at: url) }
            Task { await server.stop() }
        }
        func startA(trimming: Bool) async {
            preferences.update(remotePreferences(profile, trimLeadingAndTrailingSilence: trimming))
            coordinator.start()
            await waitUntil("recording") { self.coordinator.state == .recording }
        }
        func finishA() {
            clock.advance(by: 1)
            coordinator.finish()
        }
        func startB() {
            recorder.stopURL = replacement
            preferences.update(remotePreferences(
                profile, language: .english, audioInput: inputB,
                trimLeadingAndTrailingSilence: false, reduceLongInternalPauses: true
            ))
            coordinator.start()
        }
        func waitForA(trimming: Bool) async {
            await waitUntil("A suspended") {
                if trimming { return await self.trimmer.calls.count == 1 }
                return await self.server.calls.count == 1
            }
        }
        func waitForCleanup(_ url: URL) async {
            await waitUntil("capture cleanup") { !self.exists(url) }
        }
        func assertLeaseHeld() {
            assertDictationCanStart(dictation, false)
        }
        func assertLeaseAvailable() {
            assertDictationCanStart(dictation, true)
        }
        func completeB(events: () -> [ConnectionTestEvent]) async throws {
            let trimCount = await trimmer.calls.count
            let transcriptionCount = await server.calls.count
            let successes = events().filter { $0 == .succeeded }.count
            clock.advance(by: 1)
            coordinator.finish()
            await waitUntil("B trimming") { await self.trimmer.calls.count == trimCount + 1 }
            let trimCall = await trimmer.calls.last
            XCTAssertEqual(trimCall?.audioURL.path, replacement.path)
            XCTAssertEqual(trimCall?.language, "en")
            XCTAssertEqual(trimCall?.removeEdgeSilence, false)
            XCTAssertEqual(trimCall?.reduceInternalPauses, true)
            await trimmer.resolve(.unchanged(replacement))
            await waitUntil("B transcription") { await self.server.calls.count == transcriptionCount + 1 }
            let call = await server.calls.last
            XCTAssertEqual(call?.language, "en")
            XCTAssertEqual(recorder.startedInputs.last, inputB)
            await server.succeed(with: "B result")
            await waitForCleanup(replacement)
            await waitUntil("B succeeded") { self.coordinator.state == .succeeded(characterCount: 8) }
            XCTAssertEqual(events().filter { $0 == .succeeded }.count, successes + 1)
            assertLeaseAvailable()
        }
    }
}

private let visibleFailure = UserFacingErrorMessage.sttHTTP(statusCode: 500, providerMessage: "Visible failure")

/// Preferences that select `profile` for STT.
private func remotePreferences(
    _ profile: RemoteProviderProfile,
    language: TranscriptionLanguage = .french,
    audioInput: AudioInputSelection = .systemDefault,
    trimLeadingAndTrailingSilence: Bool = true,
    reduceLongInternalPauses: Bool = false
) -> AppPreferences {
    var preferences = applePreferences(
        language: language,
        audioInput: audioInput,
        trimLeadingAndTrailingSilence: trimLeadingAndTrailingSilence,
        reduceLongInternalPauses: reduceLongInternalPauses
    )
    preferences.providerCatalog = [.remote(profile)]
    preferences.selectedSTTProviderID = .remote(profile.id)
    return preferences
}

/// A connection test paired with the dictation coordinator whose session arbiter it shares.
@MainActor
private func makeConnectionTest(
    recorder: RecorderSpy,
    trimmer: any AudioCaptureTrimming = PassthroughAudioCaptureTrimmer(),
    permission: any MicrophonePermissionRequesting = PermissionSpy(),
    preferences: PreferencesSnapshot,
    secrets: MemorySecretStore,
    clock: MutableDate
) -> (ConnectionTestCoordinator, DictationCoordinator) {
    let dictation = DictationCoordinator(dependencies: dictationDependencies(
        recorder: RecorderSpy(), permission: PendingPermissionProvider(), preferences: preferences
    ))
    let coordinator = ConnectionTestCoordinator(
        dependencies: dictationDependencies(
            recorder: recorder, trimmer: trimmer, permission: permission,
            preferences: preferences, secrets: secrets
        ),
        dictation: dictation,
        now: { MainActor.assumeIsolated { clock.value } }
    )
    return (coordinator, dictation)
}

/// The shared arbiter is free exactly when dictation can start a session.
@MainActor
private func assertDictationCanStart(
    _ dictation: DictationCoordinator,
    _ expected: Bool,
    file: StaticString = #filePath,
    line: UInt = #line
) {
    dictation.startRecording()
    XCTAssertEqual(dictation.state == .requestingPermission, expected, "session lease", file: file, line: line)
    dictation.cancelRecording()
}
