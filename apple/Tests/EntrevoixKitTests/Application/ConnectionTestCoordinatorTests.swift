import Foundation
import XCTest
@testable import EntrevoixKit

final class ConnectionTestCoordinatorTests: XCTestCase {
    @MainActor
    func testFrozenFinishCompletesAndRetainsLegacyRequestPrecedence() async throws {
        let invalid = TranscriptionRequest(
            configuration: .init(name: "Invalid", baseURL: "", path: "", model: ""),
            apiKey: "", prompt: nil, language: nil
        )
        for mode in ["frozen", "changed", "invalid", "legacy"] {
            let fixture = try StopFixture()
            defer { fixture.removeFiles() }
            let supplied = TranscriptionRequest(
                configuration: .init(name: "S", baseURL: "https://s.example.com/v1", path: "transcribe", model: "s"),
                apiKey: "s-test-credential", prompt: "S prompt", language: "en"
            )
            let expected = mode == "legacy" ? supplied : fixture.request
            fixture.coordinator.start(request: mode == "legacy" ? nil : fixture.request)
            await waitUntil("recording") { fixture.coordinator.state == .recording }
            fixture.clock.advance(by: 1)
            switch mode {
            case "frozen": fixture.coordinator.finish()
            case "invalid": fixture.coordinator.finish(request: invalid)
            default: fixture.coordinator.finish(request: supplied)
            }
            await waitUntil("capture deleted: \(mode)") { !fixture.exists }
            XCTAssertEqual(fixture.coordinator.state, .succeeded(characterCount: 2), mode)
            XCTAssertEqual(fixture.events, [.recordingStarted, .recordingStopped, .succeeded], mode)
            let calls = await fixture.transcriber.calls
            XCTAssertEqual(calls.count, 1, mode)
            XCTAssertEqual(calls.first?.configuration, expected.configuration, mode)
            XCTAssertEqual(calls.first?.apiKey, expected.apiKey, mode)
            XCTAssertEqual(calls.first?.prompt, expected.prompt, mode)
            XCTAssertEqual(calls.first?.language, expected.language, mode)
            fixture.assertLeaseAvailable()
        }
    }

    @MainActor
    func testFrozenFinishWithoutRequestCancelsBeforeDurationValidationOnce() async throws {
        for duration in [0.1, 1.0] {
            let fixture = try StopFixture()
            defer { fixture.removeFiles() }
            fixture.coordinator.start()
            await waitUntil("recording") { fixture.coordinator.state == .recording }
            fixture.recorder.recordingURL = fixture.url
            fixture.clock.advance(by: duration)
            fixture.coordinator.finish()
            XCTAssertEqual(fixture.coordinator.state, .failed(.invalidConfiguration([.missingCapability])))
            XCTAssertEqual(fixture.recorder.cancelCount, 1)
            XCTAssertEqual(fixture.recorder.stopCount, 0)
            let calls = await fixture.transcriber.calls
            XCTAssertTrue(calls.isEmpty)
            XCTAssertFalse(fixture.exists)
            XCTAssertEqual(fixture.events, [.recordingStarted, .failed])
            let terminalEvents = fixture.events
            fixture.coordinator.finish()
            XCTAssertEqual(fixture.events, terminalEvents)
            XCTAssertEqual(fixture.recorder.cancelCount, 1)
            fixture.assertLeaseAvailable()
        }
    }

    @MainActor
    func testFrozenFinishIgnoresIdleAndPendingPermissionThenCompletesNewRecording() async throws {
        for supplied in [false, true] {
            let permission = PendingPermissionProvider()
            let fixture = try StopFixture(permission: permission)
            defer { fixture.removeFiles(); permission.resolvePermission(true) }
            var snapshots: [ConnectionTestSnapshot] = []
            fixture.coordinator.onSnapshot = { snapshots.append($0) }
            let initialSnapshots = snapshots
            let stop = {
                if supplied { fixture.coordinator.finish(request: fixture.request) }
                else { fixture.coordinator.finish() }
            }
            stop()
            XCTAssertEqual(snapshots, initialSnapshots)
            XCTAssertTrue(fixture.events.isEmpty)
            XCTAssertEqual(fixture.recorder.startCount + fixture.recorder.stopCount + fixture.recorder.cancelCount, 0)
            fixture.coordinator.start(request: fixture.request)
            await waitUntil("permission suspended") { permission.isPending }
            let pendingSnapshots = snapshots
            stop()
            XCTAssertEqual(fixture.coordinator.state, .requestingPermission)
            XCTAssertEqual(snapshots, pendingSnapshots)
            XCTAssertTrue(permission.isPending)
            XCTAssertTrue(fixture.events.isEmpty)
            XCTAssertEqual(fixture.recorder.startCount + fixture.recorder.stopCount + fixture.recorder.cancelCount, 0)
            fixture.coordinator.cancel()
            permission.resolvePermission(true)
            XCTAssertEqual(fixture.coordinator.state, .idle)
            XCTAssertEqual(fixture.recorder.startCount, 0)
            fixture.coordinator.start(request: fixture.request)
            await waitUntil("second permission suspended") { permission.isPending }
            XCTAssertEqual(fixture.recorder.startCount, 0)
            permission.resolvePermission(true)
            await waitUntil("new recording") { fixture.coordinator.state == .recording }
            fixture.clock.advance(by: 1)
            fixture.coordinator.finish()
            await waitUntil("new capture cleanup") { !fixture.exists }
            XCTAssertEqual(fixture.coordinator.state, .succeeded(characterCount: 2))
        }
    }

    @MainActor
    func testFrozenFinishHonorsExactMinimumDuration() async throws {
        for duration in [0.249, 0.250] {
            let fixture = try StopFixture()
            defer { fixture.removeFiles() }
            fixture.coordinator.start(request: fixture.request)
            await waitUntil("recording") { fixture.coordinator.state == .recording }
            fixture.recorder.recordingURL = fixture.url
            fixture.clock.advance(by: duration)
            fixture.coordinator.finish()
            await waitUntil("capture cleanup") { !fixture.exists }
            XCTAssertEqual(fixture.coordinator.state, duration < 0.25 ? .failed(.insufficientAudio) : .succeeded(characterCount: 2))
            XCTAssertEqual(fixture.recorder.cancelCount, duration < 0.25 ? 1 : 0)
            let calls = await fixture.transcriber.calls
            XCTAssertEqual(calls.count, duration < 0.25 ? 0 : 1)
        }
    }

    @MainActor
    func testFrozenFinishLateTranscriptionPreservesReplacement() async throws {
        for outcome in ["success", "failure"] { try await assertLateCompletion(outcome, frozenStop: true) }
    }

    @MainActor
    func testFrozenFinishLateTrimmingPreservesReplacement() async throws {
        for outcome in ["unchanged", "trimmed", "noSpeech"] { try await assertLateCompletion(outcome, frozenStop: true) }
    }

    @MainActor
    func testFrozenFinishReentrantTerminalCallbacksPreserveReplacement() async throws {
        for boundary in ["successSnapshot", "failureSnapshot", "noSpeechSnapshot", "succeeded", "failed"] {
            try await assertReentrantCallback(boundary, frozenStop: true)
        }
    }

    @MainActor
    private final class StopFixture {
        let url: URL
        let recorder = RecorderSpy()
        let transcriber = TranscriberSpy(result: .success("ok"))
        let arbiter = SessionArbiter()
        let clock = MutableDate()
        let coordinator: ConnectionTestCoordinator
        var events: [ConnectionTestEvent] = []
        let request = TranscriptionRequest(configuration: testSTTConfiguration, apiKey: "r-test-credential", prompt: "R prompt", language: "fr")

        init(permission: any MicrophonePermissionRequesting = PermissionSpy()) throws {
            url = try temporaryAudioFile()
            recorder.stopURL = url
            let clock = self.clock
            coordinator = ConnectionTestCoordinator(
                audioRecorder: recorder, microphonePermission: permission, transcriber: transcriber,
                logger: TestLogStore(), now: { clock.value }, sessionArbiter: arbiter
            )
            coordinator.onEvent = { [weak self] in self?.events.append($0) }
        }
        var exists: Bool { FileManager.default.fileExists(atPath: url.path) }
        func removeFiles() {
            coordinator.onSnapshot = nil
            coordinator.onEvent = nil
            coordinator.cancel()
            try? FileManager.default.removeItem(at: url)
        }
        func assertLeaseAvailable() {
            let lease = arbiter.acquire(.dictation)
            XCTAssertNotNil(lease)
            if let lease { arbiter.release(lease) }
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
    private func assertLateCompletion(_ outcome: String, frozenStop: Bool = false) async throws {
        let fixture = try Fixture(frozenStop: frozenStop)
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
        case "success": await fixture.transcriber.succeed(with: "late")
        case "failure": await fixture.transcriber.fail()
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
        let calls = await fixture.transcriber.calls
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
    private func assertReentrantCallback(_ boundary: String, frozenStop: Bool = false) async throws {
        let fixture = try Fixture(frozenStop: frozenStop)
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
            case "failureSnapshot": target = .failed(.transcriptionFailed(message: "Visible failure"))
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
            if frozenStop {
                XCTAssertEqual(coordinator.state, .testing)
                guard coordinator.state == .testing else { return }
            }
            if finishBoundary {
                // A correctly guarded finish may return before scheduling transcription.
                await waitUntil("A cleaned or suspended") {
                    if !fixture.exists(fixture.original) { return true }
                    if await fixture.trimmer.calls.count == 1 { return true }
                    return await fixture.transcriber.calls.count == 1
                }
                if await fixture.trimmer.calls.count == 1 {
                    await fixture.trimmer.resolve(.unchanged(fixture.original))
                    await waitUntil("A cleaned or transcribing") {
                        if !fixture.exists(fixture.original) { return true }
                        return await fixture.transcriber.calls.count == 1
                    }
                }
                if await fixture.transcriber.calls.count == 1 {
                    await fixture.transcriber.succeed(with: "late")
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
                        await fixture.transcriber.fail()
                    } else if boundary == "idle" {
                        await fixture.transcriber.fail(with: CancellationError())
                    } else {
                        await fixture.transcriber.succeed(with: "verified")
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
            let fixture = try Fixture()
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
                    await fixture.transcriber.succeed(with: "verified")
                    expectedState = .succeeded(characterCount: 8)
                    expectedEvents = [.succeeded]
                case "failure":
                    await fixture.transcriber.fail()
                    expectedState = .failed(.transcriptionFailed(message: "Visible failure"))
                    expectedEvents = [.failed]
                default:
                    await fixture.transcriber.fail(with: CancellationError())
                    expectedState = .idle
                    expectedEvents = []
                }
            }
            await fixture.waitForCleanup(outcome == "noSpeech" ? fixture.original : fixture.trimmed)
            XCTAssertEqual(fixture.coordinator.state, expectedState, outcome)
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
        let transcriber = ControlledTranscriber()
        let trimmer = ControlledCaptureTrimmer()
        let arbiter = SessionArbiter()
        let clock = MutableDate()
        let coordinator: ConnectionTestCoordinator
        let frozenStop: Bool
        let requestA = TranscriptionRequest(configuration: testSTTConfiguration, apiKey: "a-test-credential", prompt: "A prompt", language: "fr")
        let requestB = TranscriptionRequest(
            configuration: .init(name: "B", baseURL: "https://b.example.com/v1", path: "transcribe", model: "b-model"),
            apiKey: "b-test-credential", prompt: "B prompt", language: "en"
        )
        let inputB = AudioInputSelection.device(.init(uid: "session-b", name: "B microphone"))

        init(frozenStop: Bool = false) throws {
            self.frozenStop = frozenStop
            original = try temporaryAudioFile()
            replacement = try temporaryAudioFile()
            trimmed = try temporaryAudioFile()
            let clock = self.clock
            coordinator = ConnectionTestCoordinator(
                audioRecorder: recorder, audioCaptureTrimmer: trimmer,
                microphonePermission: PermissionSpy(), transcriber: transcriber,
                logger: TestLogStore(), now: { clock.value }, sessionArbiter: arbiter
            )
            recorder.stopURL = original
        }

        func exists(_ url: URL) -> Bool { FileManager.default.fileExists(atPath: url.path) }
        func removeFiles() {
            coordinator.onSnapshot = nil
            coordinator.onEvent = nil
            coordinator.cancel()
            for url in [original, replacement, trimmed] { try? FileManager.default.removeItem(at: url) }
        }
        func startA(trimming: Bool) async {
            coordinator.start(request: requestA, trimLeadingAndTrailingSilence: trimming)
            await waitUntil("recording") { self.coordinator.state == .recording }
        }
        func finishA() {
            clock.advance(by: 1)
            if frozenStop { coordinator.finish() }
            else { coordinator.finish(request: requestA) }
        }
        func startB() {
            recorder.stopURL = replacement
            coordinator.start(request: requestB, audioInput: inputB, trimLeadingAndTrailingSilence: false, reduceLongInternalPauses: true)
        }
        func waitForA(trimming: Bool) async {
            await waitUntil("A suspended") {
                if trimming { return await self.trimmer.calls.count == 1 }
                return await self.transcriber.calls.count == 1
            }
        }
        func waitForCleanup(_ url: URL) async {
            await waitUntil("capture cleanup") { !self.exists(url) }
        }
        func assertLeaseHeld() {
            let lease = arbiter.acquire(.dictation)
            XCTAssertNil(lease, "B must retain exclusive lease")
            if let lease { arbiter.release(lease) }
        }
        func assertLeaseAvailable() {
            let lease = arbiter.acquire(.dictation)
            XCTAssertNotNil(lease)
            if let lease { arbiter.release(lease) }
        }
        func completeB(events: () -> [ConnectionTestEvent]) async throws {
            let trimCount = await trimmer.calls.count
            let transcriptionCount = await transcriber.calls.count
            let successes = events().filter { $0 == .succeeded }.count
            clock.advance(by: 1)
            if frozenStop { coordinator.finish() }
            else { coordinator.finish(request: requestA) }
            await waitUntil("B trimming") { await self.trimmer.calls.count == trimCount + 1 }
            let trimCall = await trimmer.calls.last
            XCTAssertEqual(trimCall?.audioURL, replacement)
            XCTAssertEqual(trimCall?.language, requestB.language)
            XCTAssertEqual(trimCall?.removeEdgeSilence, false)
            XCTAssertEqual(trimCall?.reduceInternalPauses, true)
            await trimmer.resolve(.unchanged(replacement))
            await waitUntil("B transcription") { await self.transcriber.calls.count == transcriptionCount + 1 }
            let call = await transcriber.calls.last
            XCTAssertEqual(call?.audioURL, replacement)
            XCTAssertEqual(call?.configuration, requestB.configuration)
            XCTAssertEqual(call?.apiKey, requestB.apiKey)
            XCTAssertEqual(call?.prompt, requestB.prompt)
            XCTAssertEqual(call?.language, requestB.language)
            XCTAssertEqual(recorder.startedInputs.last, inputB)
            await transcriber.succeed(with: "B result")
            await waitForCleanup(replacement)
            XCTAssertEqual(coordinator.state, .succeeded(characterCount: 8))
            XCTAssertEqual(events().filter { $0 == .succeeded }.count, successes + 1)
            assertLeaseAvailable()
        }
    }
}
