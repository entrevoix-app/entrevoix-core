import Foundation
import XCTest
@testable import EntrevoixKit

final class DictationCoordinatorTests: XCTestCase {
    @MainActor
    func testFrozenStopCompletesAndRetainsLegacyRequestPrecedence() async throws {
        let invalid = DictationRequest(transcription: TranscriptionRequest(
            configuration: .init(name: "Invalid", baseURL: "", path: "", model: ""),
            apiKey: "", prompt: nil, language: nil
        ), cleanup: nil, outputMode: .paste)
        for mode in ["frozen", "changed", "invalid", "legacy"] {
            let url = try temporaryAudioFile()
            defer { try? FileManager.default.removeItem(at: url) }
            let recorder = RecorderSpy()
            recorder.stopURL = url
            let transcriber = TranscriberSpy(result: .success("ok"))
            let arbiter = SessionArbiter()
            let watchdog = SuspendedTestClock()
            let context = makeContext(recorder: recorder, transcriber: transcriber, arbiter: arbiter,
                                      sleep: { try await watchdog.sleep(for: $0) })
            defer { context.coordinator.cancelRecording() }
            let frozen = testRequest()
            let supplied = replacementRequest()
            let expected = mode == "legacy" ? supplied : frozen
            context.coordinator.startRecording(request: mode == "legacy" ? nil : frozen)
            await waitUntil("recording") { context.coordinator.state == .recording }
            context.clock.advance(by: 1)
            switch mode {
            case "frozen": context.coordinator.stopRecording()
            case "invalid": context.coordinator.stopRecording(request: invalid)
            default: context.coordinator.stopRecording(request: supplied)
            }
            await waitUntil("capture deleted: \(mode)") { !FileManager.default.fileExists(atPath: url.path) }
            XCTAssertEqual(context.coordinator.state, .idle, mode)
            XCTAssertEqual(context.coordinator.lastTranscript, "ok", mode)
            let calls = await transcriber.calls
            XCTAssertEqual(calls.count, 1, mode)
            XCTAssertEqual(calls.first?.configuration, expected.transcription.configuration, mode)
            XCTAssertEqual(calls.first?.apiKey, expected.transcription.apiKey, mode)
            XCTAssertEqual(calls.first?.prompt, expected.transcription.prompt, mode)
            XCTAssertEqual(calls.first?.language, expected.transcription.language, mode)
            XCTAssertEqual(context.delivery.deliveries.first?.1, expected.outputMode, mode)
            let lease = arbiter.acquire(.connectionTest)
            XCTAssertNotNil(lease, mode)
            if let lease { arbiter.release(lease) }
        }
    }

    @MainActor
    func testFrozenStopWithoutRequestCancelsBeforeDurationValidationOnce() async throws {
        for duration in [0.1, 1.0] {
            let url = try temporaryAudioFile()
            defer { try? FileManager.default.removeItem(at: url) }
            let recorder = RecorderSpy()
            recorder.stopURL = url
            recorder.recordingURL = url
            let transcriber = TranscriberSpy(result: .success("ok"))
            let arbiter = SessionArbiter()
            let watchdog = SuspendedTestClock()
            let context = makeContext(recorder: recorder, transcriber: transcriber, arbiter: arbiter,
                                      sleep: { try await watchdog.sleep(for: $0) })
            defer { context.coordinator.cancelRecording() }
            var events: [DictationEvent] = []
            context.coordinator.onEvent = { events.append($0) }
            context.coordinator.startRecording()
            await waitUntil("recording") { context.coordinator.state == .recording }
            context.clock.advance(by: duration)
            context.coordinator.stopRecording()
            XCTAssertEqual(context.coordinator.state, .error(.sessionUnavailable))
            XCTAssertEqual(recorder.cancelCount, 1)
            XCTAssertEqual(recorder.stopCount, 0)
            let calls = await transcriber.calls
            XCTAssertTrue(calls.isEmpty)
            XCTAssertFalse(FileManager.default.fileExists(atPath: url.path))
            XCTAssertEqual(events.filter { $0 == .sessionEnded }.count, 1)
            let terminalEvents = events
            context.coordinator.stopRecording()
            XCTAssertEqual(events, terminalEvents)
            XCTAssertEqual(recorder.cancelCount, 1)
            let lease = arbiter.acquire(.connectionTest)
            XCTAssertNotNil(lease)
            if let lease { arbiter.release(lease) }
        }
    }

    @MainActor
    func testFrozenStopIgnoresIdleAndPendingPermissionThenCompletesNewRecording() async throws {
        for supplied in [false, true] {
            let recorder = RecorderSpy()
            let permission = PendingPermissionProvider()
            let watchdog = SuspendedTestClock()
            let context = makeContext(recorder: recorder, permission: permission,
                                      sleep: { try await watchdog.sleep(for: $0) })
            defer { context.coordinator.cancelRecording(); permission.resolvePermission(true) }
            var events: [DictationEvent] = []
            var snapshots: [DictationSnapshot] = []
            context.coordinator.onEvent = { events.append($0) }
            context.coordinator.onSnapshot = { snapshots.append($0) }
            let initialSnapshots = snapshots
            let stop = {
                if supplied { context.coordinator.stopRecording(request: self.testRequest()) }
                else { context.coordinator.stopRecording() }
            }
            stop()
            XCTAssertEqual(snapshots, initialSnapshots)
            XCTAssertTrue(events.isEmpty)
            XCTAssertEqual(recorder.startCount + recorder.stopCount + recorder.cancelCount, 0)
            context.coordinator.startRecording(request: testRequest())
            await waitUntil("permission suspended") { permission.isPending }
            let pendingSnapshots = snapshots
            stop()
            XCTAssertEqual(context.coordinator.state, .requestingPermission)
            XCTAssertEqual(snapshots, pendingSnapshots)
            XCTAssertTrue(permission.isPending)
            XCTAssertTrue(events.isEmpty)
            XCTAssertEqual(recorder.startCount + recorder.stopCount + recorder.cancelCount, 0)
            context.coordinator.cancelRecording()
            permission.resolvePermission(true)
            XCTAssertEqual(context.coordinator.state, .idle)
            XCTAssertEqual(recorder.startCount, 0)
            // A second permission request proves the canceled task cannot consume its grant.
            context.coordinator.startRecording(request: testRequest())
            await waitUntil("second permission suspended") { permission.isPending }
            XCTAssertEqual(context.coordinator.state, .requestingPermission)
            XCTAssertEqual(recorder.startCount, 0)
            let url = try temporaryAudioFile()
            defer { try? FileManager.default.removeItem(at: url) }
            recorder.stopURL = url
            permission.resolvePermission(true)
            await waitUntil("new recording") { context.coordinator.state == .recording }
            context.clock.advance(by: 1)
            context.coordinator.stopRecording()
            await waitUntil("new capture cleanup") { !FileManager.default.fileExists(atPath: url.path) }
            XCTAssertEqual(context.coordinator.state, .idle)
        }
    }

    @MainActor
    func testFrozenStopHonorsExactMinimumDuration() async throws {
        for duration in [0.249, 0.250] {
            let url = try temporaryAudioFile()
            defer { try? FileManager.default.removeItem(at: url) }
            let recorder = RecorderSpy()
            recorder.stopURL = url
            recorder.recordingURL = url
            let transcriber = TranscriberSpy(result: .success("ok"))
            let watchdog = SuspendedTestClock()
            let context = makeContext(recorder: recorder, transcriber: transcriber,
                                      sleep: { try await watchdog.sleep(for: $0) })
            defer { context.coordinator.cancelRecording() }
            context.coordinator.startRecording(request: testRequest())
            await waitUntil("recording") { context.coordinator.state == .recording }
            context.clock.advance(by: duration)
            context.coordinator.stopRecording()
            await waitUntil("capture cleanup") { !FileManager.default.fileExists(atPath: url.path) }
            XCTAssertEqual(context.coordinator.state, .idle)
            let calls = await transcriber.calls
            XCTAssertEqual(calls.count, duration < 0.25 ? 0 : 1)
            XCTAssertEqual(recorder.cancelCount, duration < 0.25 ? 1 : 0)
            if duration == 0.25 { XCTAssertEqual(context.coordinator.lastTranscript, "ok") }
        }
    }

    @MainActor
    func testFrozenStopWatchdogCompletesAndEarlierStopSuppressesTimeout() async throws {
        for explicitStop in [false, true] {
            let url = try temporaryAudioFile()
            defer { try? FileManager.default.removeItem(at: url) }
            let recorder = RecorderSpy()
            recorder.stopURL = url
            let transcriber = TranscriberSpy(result: .success("ok"))
            let watchdog = SuspendedTestClock()
            let context = makeContext(recorder: recorder, transcriber: transcriber,
                                      sleep: { try await watchdog.sleep(for: $0) })
            defer {
                context.coordinator.onRecordingTimeout = nil
                context.coordinator.cancelRecording()
            }
            var timeouts = 0
            context.coordinator.onRecordingTimeout = {
                timeouts += 1
                context.coordinator.stopRecording()
            }
            context.coordinator.startRecording(request: testRequest())
            await waitUntil("watchdog armed") { await watchdog.pendingCount == 1 }
            if explicitStop {
                context.clock.advance(by: 1)
                context.coordinator.stopRecording()
                await waitUntil("explicit stop cleanup") { !FileManager.default.fileExists(atPath: url.path) }
            }
            context.clock.advance(by: 599)
            await watchdog.advance(by: .seconds(599))
            XCTAssertEqual(timeouts, 0)
            context.clock.advance(by: 1)
            await watchdog.advance(by: .seconds(1))
            await waitUntil("watchdog cleanup") { !FileManager.default.fileExists(atPath: url.path) }
            XCTAssertEqual(timeouts, explicitStop ? 0 : 1)
            XCTAssertEqual(context.coordinator.state, .idle)
            let calls = await transcriber.calls
            XCTAssertEqual(calls.count, 1)
            XCTAssertEqual(calls.first?.configuration, testRequest().transcription.configuration)
        }
    }

    @MainActor
    func testFrozenStopLateTranscriptionPreservesReplacement() async throws {
        for outcome in ["success", "failure"] { try await assertLateCompletionIsolation(outcome, frozenStop: true) }
    }

    @MainActor
    func testFrozenStopLateTrimmingPreservesReplacement() async throws {
        for outcome in ["unchanged", "trimmed", "noSpeech"] { try await assertLateCompletionIsolation(outcome, frozenStop: true) }
    }

    @MainActor
    func testFrozenStopReentrantTerminalCallbacksPreserveReplacement() async throws {
        for boundary in ["processing", "sessionEnded"] {
            try await assertReentrantCompletion(boundary: boundary, outcome: "success", frozenStop: true)
        }
    }

    @MainActor
    func testFrozenStopReentrantSnapshotsPreserveReplacement() async throws {
        for boundary in ["lastTranscript", "lastAudioURL", "state"] {
            try await assertReentrantCompletion(boundary: boundary, outcome: "success", frozenStop: true)
        }
    }

    @MainActor
    func testPermissionDeniedAndErrorDismissal() async {
        let recorder = RecorderSpy()
        let permission = PermissionSpy()
        permission.permission = false
        let context = makeContext(recorder: recorder, permission: permission)

        context.coordinator.startRecording()
        await waitUntil("permission failure") { context.coordinator.state != .requestingPermission }

        XCTAssertEqual(
            context.coordinator.state,
            .error(.microphonePermissionDenied)
        )
        XCTAssertTrue(context.logs.entries.last?.message.hasPrefix("Error: Microphone access") == true)
        context.coordinator.startRecording()
        XCTAssertNotEqual(context.coordinator.state, .requestingPermission)
        context.coordinator.dismissError()
        XCTAssertEqual(context.coordinator.state, .idle)
        context.coordinator.dismissError()
        XCTAssertEqual(context.coordinator.state, .idle)
    }

    @MainActor
    func testCancelWhilePermissionIsPendingIgnoresLateGrant() async {
        let recorder = RecorderSpy()
        let permission = PendingPermissionProvider()
        let context = makeContext(recorder: recorder, permission: permission)

        context.coordinator.startRecording()
        XCTAssertEqual(context.coordinator.state, .requestingPermission)
        await Task.yield()
        context.coordinator.cancelRecording()
        permission.resolvePermission(true)
        await Task.yield()

        XCTAssertEqual(context.coordinator.state, .idle)
        XCTAssertEqual(recorder.startCount, 0)
        XCTAssertEqual(recorder.cancelCount, 1)
    }

    @MainActor
    func testRecorderStartFailureUsesSafeLog() async {
        let recorder = RecorderSpy()
        recorder.startError = StubError.failure
        let context = makeContext(recorder: recorder)

        context.coordinator.startRecording()
        await waitUntil("start error") { context.coordinator.state != .requestingPermission }

        XCTAssertEqual(context.coordinator.state, .error(.recordingFailed(message: "Visible failure")))
        XCTAssertEqual(context.logs.entries.last?.message, "Error: Safe failure")
    }

    @MainActor
    func testRecordingStartsWithoutAudioProcessingOptions() async {
        let recorder = RecorderSpy()
        let context = makeContext(recorder: recorder)
        let request = DictationRequest(
            transcription: TranscriptionRequest(
                configuration: testSTTConfiguration,
                apiKey: "stt-secret",
                prompt: "prompt",
                language: "fr"
            ),
            cleanup: nil,
            outputMode: .clipboard
        )

        context.coordinator.startRecording(request: request)
        await waitUntil("recording") { context.coordinator.state == .recording }

        context.coordinator.cancelRecording()
    }

    @MainActor
    func testNoSpeechCaptureDoesNotReachTheTranscriber() async throws {
        let recorder = RecorderSpy()
        recorder.stopURL = try temporaryAudioFile()
        let trimmer = AudioCaptureTrimmerSpy(result: .noSpeechDetected)
        let transcriber = TranscriberSpy()
        let context = makeContext(recorder: recorder, transcriber: transcriber, trimmer: trimmer)

        context.coordinator.startRecording()
        await waitUntil("recording") { context.coordinator.state == .recording }
        context.clock.advance(by: 1)
        context.coordinator.stopRecording(request: testRequest())
        await waitUntil("no speech") {
            context.coordinator.state == .error(.noSpeechDetected)
        }

        let trimCallCount = await trimmer.calls.count
        let transcriptionCalls = await transcriber.calls
        XCTAssertEqual(trimCallCount, 1)
        XCTAssertTrue(transcriptionCalls.isEmpty)
        XCTAssertEqual(recorder.deleteCount, 1)
    }

    @MainActor
    func testTrimmedCaptureIsSentToTheTranscriber() async throws {
        let recorder = RecorderSpy()
        let originalURL = try temporaryAudioFile()
        let trimmedURL = try temporaryAudioFile()
        recorder.stopURL = originalURL
        let trimmer = AudioCaptureTrimmerSpy(result: .trimmed(trimmedURL))
        let transcriber = TranscriberSpy()
        let context = makeContext(recorder: recorder, transcriber: transcriber, trimmer: trimmer)

        context.coordinator.startRecording()
        await waitUntil("recording") { context.coordinator.state == .recording }
        context.clock.advance(by: 1)
        context.coordinator.stopRecording(request: testRequest())
        await waitUntil("completion") { context.coordinator.state == .idle }

        let transcriptionCalls = await transcriber.calls
        XCTAssertEqual(transcriptionCalls.first?.audioURL, trimmedURL)
        XCTAssertFalse(FileManager.default.fileExists(atPath: originalURL.path))
        XCTAssertFalse(FileManager.default.fileExists(atPath: trimmedURL.path))
    }

    @MainActor
    func testDisabledSilenceTrimmingBypassesTheTrimmer() async throws {
        let recorder = RecorderSpy()
        recorder.stopURL = try temporaryAudioFile()
        let trimmer = AudioCaptureTrimmerSpy(result: .noSpeechDetected)
        let context = makeContext(recorder: recorder, trimmer: trimmer)
        let request = testRequest()

        context.coordinator.startRecording(
            request: request,
            trimLeadingAndTrailingSilence: false
        )
        await waitUntil("recording") { context.coordinator.state == .recording }
        context.clock.advance(by: 1)
        context.coordinator.stopRecording(request: request)
        await waitUntil("completion") { context.coordinator.state == .idle }

        let trimCallCount = await trimmer.calls.count
        XCTAssertEqual(trimCallCount, 0)
    }

    @MainActor
    func testReducingInternalPausesProcessesCaptureWithoutEdgeTrimming() async throws {
        let recorder = RecorderSpy()
        recorder.stopURL = try temporaryAudioFile()
        let trimmer = AudioCaptureTrimmerSpy(result: .unchanged(recorder.stopURL!))
        let context = makeContext(recorder: recorder, trimmer: trimmer)
        let request = testRequest()

        context.coordinator.startRecording(
            request: request,
            trimLeadingAndTrailingSilence: false,
            reduceLongInternalPauses: true
        )
        await waitUntil("recording") { context.coordinator.state == .recording }
        context.clock.advance(by: 1)
        context.coordinator.stopRecording(request: request)
        await waitUntil("completion") { context.coordinator.state == .idle }

        let calls = await trimmer.calls
        let call = try XCTUnwrap(calls.first)
        XCTAssertFalse(call.removeEdgeSilence)
        XCTAssertTrue(call.reduceInternalPauses)
    }

    @MainActor
    func testRecordingForwardsTheFrozenAudioInputToTheRecorder() async {
        let recorder = RecorderSpy()
        let context = makeContext(recorder: recorder)
        let input = AudioInputSelection.device(.init(uid: "usb-mic", name: "USB Microphone"))

        context.coordinator.startRecording(audioInput: input)
        await waitUntil("recording") { context.coordinator.state == .recording }

        XCTAssertEqual(recorder.startedInputs, [input])
        context.coordinator.cancelRecording()
    }

    @MainActor
    func testAudioInputFallbackIsLoggedWithoutDeviceDetails() async {
        let recorder = RecorderSpy()
        recorder.startResult = .fellBackToSystemDefault
        let context = makeContext(recorder: recorder)

        context.coordinator.startRecording(audioInput: .device(.init(uid: "private-uid", name: "Private Mic")))
        await waitUntil("recording") { context.coordinator.state == .recording }

        XCTAssertTrue(context.logs.entries.contains { $0.message == "Selected microphone unavailable; using the macOS default input." })
        XCTAssertFalse(context.logs.entries.contains { $0.message.contains("private-uid") || $0.message.contains("Private Mic") })
        context.coordinator.cancelRecording()
    }

    @MainActor
    func testShortRecordingIsCancelledWithoutTranscription() async {
        let recorder = RecorderSpy()
        let transcriber = TranscriberSpy()
        let context = makeContext(recorder: recorder, transcriber: transcriber)

        context.coordinator.startRecording()
        await waitUntil("recording") { context.coordinator.state == .recording }
        stopCoordinator(context.coordinator)

        XCTAssertEqual(context.coordinator.state, .idle)
        XCTAssertEqual(recorder.cancelCount, 1)
        XCTAssertEqual(recorder.stopCount, 0)
        let calls = await transcriber.calls
        XCTAssertTrue(calls.isEmpty)
        XCTAssertTrue(context.logs.entries.contains { $0.message.contains("less than 250 ms") })
    }

    @MainActor
    func testMissingAudioFileEntersError() async {
        let recorder = RecorderSpy()
        let context = makeContext(recorder: recorder)

        context.coordinator.startRecording()
        await waitUntil("recording") { context.coordinator.state == .recording }
        context.clock.advance(by: 1)
        stopCoordinator(context.coordinator)

        XCTAssertEqual(context.coordinator.state, .error(.audioUnavailable))
        XCTAssertEqual(recorder.stopCount, 1)
    }

    @MainActor
    func testSuccessfulTranscriptionForwardsArgumentsDeletesAudioAndCallsHooks() async throws {
        let recorder = RecorderSpy()
        let audioURL = try temporaryAudioFile()
        recorder.stopURL = audioURL
        let transcriber = TranscriberSpy(result: .success("Hello Entrevoix"))
        let cleaner = CleanerSpy()
        let delivery = DeliverySpy()
        let context = makeContext(recorder: recorder, transcriber: transcriber, cleaner: cleaner, delivery: delivery)
        var started = 0
        var stopped = 0
        context.coordinator.onRecordingStarted = { started += 1 }
        context.coordinator.onRecordingStopped = { stopped += 1 }

        context.coordinator.startRecording()
        await waitUntil("recording") { context.coordinator.state == .recording }
        context.clock.advance(by: 1)
        stopCoordinator(context.coordinator, outputMode: .paste)
        await waitUntil("delivery") { context.coordinator.state == .idle }

        let calls = await transcriber.calls
        XCTAssertEqual(calls.count, 1)
        XCTAssertEqual(calls[0].configuration, testSTTConfiguration)
        XCTAssertEqual(calls[0].apiKey, "stt-secret")
        XCTAssertEqual(calls[0].prompt, "prompt")
        XCTAssertEqual(calls[0].language, "fr")
        XCTAssertEqual(delivery.deliveries.first?.0, "Hello Entrevoix")
        XCTAssertEqual(delivery.deliveries.first?.1, .paste)
        XCTAssertEqual(context.coordinator.lastTranscript, "Hello Entrevoix")
        let cleanerCalls = await cleaner.calls
        XCTAssertTrue(cleanerCalls.isEmpty)
        XCTAssertEqual(started, 1)
        XCTAssertEqual(stopped, 1)
        XCTAssertFalse(FileManager.default.fileExists(atPath: audioURL.path))
        XCTAssertNil(context.coordinator.lastAudioURL)
    }

    @MainActor
    func testCleanupSuccessUsesEnhancedText() async throws {
        let recorder = RecorderSpy()
        recorder.stopURL = try temporaryAudioFile()
        let cleaner = CleanerSpy(result: .success("cleaned"))
        let delivery = DeliverySpy()
        let context = makeContext(recorder: recorder, cleaner: cleaner, delivery: delivery)

        await recordAndStop(context, cleanupEnabled: true)

        XCTAssertEqual(context.coordinator.lastTranscript, "cleaned")
        XCTAssertEqual(delivery.deliveries.first?.0, "cleaned")
        let calls = await cleaner.calls
        XCTAssertEqual(calls.first?.text, "raw transcript")
        XCTAssertEqual(calls.first?.apiKey, "cleanup-secret")
        XCTAssertEqual(calls.first?.prompt, "clean it")
    }

    @MainActor
    func testCleanupFailureCanUseRawTranscriptOrStop() async throws {
        for policy in [CleanupFailurePolicy.useRawTranscript, .stop] {
            let recorder = RecorderSpy()
            recorder.stopURL = try temporaryAudioFile()
            let cleaner = CleanerSpy(result: .failure(.failure))
            let delivery = DeliverySpy()
            let context = makeContext(recorder: recorder, cleaner: cleaner, delivery: delivery)

            await recordAndStop(context, cleanupEnabled: true, cleanupFailurePolicy: policy)

            XCTAssertEqual(context.coordinator.lastTranscript, "raw transcript")
            if policy == .useRawTranscript {
                XCTAssertEqual(context.coordinator.state, .idle)
                XCTAssertEqual(delivery.deliveries.count, 1)
                XCTAssertTrue(context.logs.entries.contains { $0.message.contains("Using raw transcription") })
            } else {
                XCTAssertEqual(context.coordinator.state, .error(.cleanupFailed(message: "Visible failure")))
                XCTAssertTrue(delivery.deliveries.isEmpty)
            }
            XCTAssertFalse(context.logs.entries.contains { $0.message.contains("cleanup-secret") })
        }
    }

    @MainActor
    func testWorkflowRunsEachPromptSequentiallyWithProgressAndSafeLogs() async throws {
        let recorder = RecorderSpy()
        recorder.stopURL = try temporaryAudioFile()
        let cleaner = SequencedCleanerSpy(results: [.success("first result"), .success("second result")])
        let delivery = DeliverySpy()
        let context = makeContext(recorder: recorder, cleaner: cleaner, delivery: delivery)
        let first = CleanupStep(promptID: UUID(), promptName: "Clean", prompt: "secret prompt one")
        let second = CleanupStep(promptID: UUID(), promptName: "Professional", prompt: "secret prompt two")
        let plan = workflowPlan(name: "Publish", steps: [first, second])
        var progress: [(Int, Int)] = []
        context.coordinator.onEvent = { event in
            if case .cleanupStepStarted(let current, let total) = event {
                progress.append((current, total))
            }
        }

        await recordAndStop(context, request: testDictationRequest(cleanup: plan))

        let calls = await cleaner.calls
        XCTAssertEqual(calls.map(\.text), ["raw transcript", "first result"])
        XCTAssertEqual(calls.map(\.prompt), ["secret prompt one", "secret prompt two"])
        XCTAssertEqual(progress.map { "\($0.0)/\($0.1)" }, ["1/2", "2/2"])
        XCTAssertEqual(delivery.deliveries.first?.0, "second result")
        XCTAssertEqual(context.coordinator.state, .idle)
        XCTAssertTrue(context.logs.entries.contains { $0.message.contains("Workflow Publish step 1/2 completed") })
        XCTAssertTrue(context.logs.entries.contains { $0.message.contains("Workflow Publish completed") })
        XCTAssertFalse(context.logs.entries.contains { $0.message.contains("raw transcript") || $0.message.contains("secret prompt") || $0.message.contains("first result") })
    }

    @MainActor
    func testWorkflowFailureDeliversLastSuccessfulResultAndReportsFailingStep() async throws {
        let recorder = RecorderSpy()
        recorder.stopURL = try temporaryAudioFile()
        let cleaner = SequencedCleanerSpy(results: [.success("first result"), .failure(.failure)])
        let delivery = DeliverySpy()
        let context = makeContext(recorder: recorder, cleaner: cleaner, delivery: delivery)
        let plan = workflowPlan(name: "Publish", steps: [
            CleanupStep(promptID: UUID(), promptName: "Clean", prompt: "secret prompt one"),
            CleanupStep(promptID: UUID(), promptName: "Professional", prompt: "secret prompt two"),
            CleanupStep(promptID: UUID(), promptName: "Never reached", prompt: "secret prompt three")
        ])

        await recordAndStop(context, request: testDictationRequest(cleanup: plan))

        let calls = await cleaner.calls
        XCTAssertEqual(calls.count, 2)
        XCTAssertEqual(delivery.deliveries.first?.0, "first result")
        XCTAssertEqual(context.coordinator.lastTranscript, "first result")
        XCTAssertEqual(
            context.coordinator.state,
            .error(.cleanupWorkflowFailed(step: 2, promptName: "Professional", message: "Visible failure"))
        )
        XCTAssertTrue(context.logs.entries.contains { $0.message.contains("Workflow Publish step 2/3 failed") })
        XCTAssertFalse(context.logs.entries.contains { $0.message.contains("first result") || $0.message.contains("secret prompt") })
    }

    @MainActor
    func testFirstWorkflowFailureDeliversRawTranscript() async throws {
        let recorder = RecorderSpy()
        recorder.stopURL = try temporaryAudioFile()
        let cleaner = SequencedCleanerSpy(results: [.failure(.failure)])
        let delivery = DeliverySpy()
        let context = makeContext(recorder: recorder, cleaner: cleaner, delivery: delivery)
        let plan = workflowPlan(name: "Publish", steps: [
            CleanupStep(promptID: UUID(), promptName: "Clean", prompt: "secret prompt")
        ])

        await recordAndStop(context, request: testDictationRequest(cleanup: plan))

        XCTAssertEqual(delivery.deliveries.first?.0, "raw transcript")
        XCTAssertEqual(
            context.coordinator.state,
            .error(.cleanupWorkflowFailed(step: 1, promptName: "Clean", message: "Visible failure"))
        )
    }

    @MainActor
    func testTranscriptionFailureIsSafeAndDeletesAudio() async throws {
        let recorder = RecorderSpy()
        let audioURL = try temporaryAudioFile()
        recorder.stopURL = audioURL
        let transcriber = TranscriberSpy(result: .failure(.failure))
        let context = makeContext(recorder: recorder, transcriber: transcriber)

        await recordAndStop(context)

        XCTAssertEqual(context.coordinator.state, .error(.transcriptionFailed(message: "Visible failure")))
        XCTAssertEqual(context.logs.entries.last?.message, "Error: Safe failure")
        XCTAssertFalse(FileManager.default.fileExists(atPath: audioURL.path))
    }

    @MainActor
    func testCancellationIgnoresLateTranscriptionAndDeletesAudio() async throws {
        let recorder = RecorderSpy()
        let audioURL = try temporaryAudioFile()
        recorder.stopURL = audioURL
        let transcriber = ControlledTranscriber()
        let delivery = DeliverySpy()
        let context = makeContext(recorder: recorder, transcriber: transcriber, delivery: delivery)

        context.coordinator.startRecording()
        await waitUntil("recording") { context.coordinator.state == .recording }
        context.clock.advance(by: 1)
        stopCoordinator(context.coordinator)
        await waitUntil("transcriber call") { await transcriber.callCount == 1 }
        context.coordinator.cancelRecording()
        await transcriber.succeed(with: "late secret transcript")
        await waitUntil("audio deletion") { !FileManager.default.fileExists(atPath: audioURL.path) }

        XCTAssertEqual(context.coordinator.state, .idle)
        XCTAssertTrue(delivery.deliveries.isEmpty)
        XCTAssertFalse(context.logs.entries.contains { $0.message.contains("late secret transcript") })
    }

    @MainActor
    func testWorkflowCancellationStopsBeforeTheNextStepAndDeletesAudio() async throws {
        let recorder = RecorderSpy()
        let audioURL = try temporaryAudioFile()
        recorder.stopURL = audioURL
        let cleaner = ControlledCleaner()
        let delivery = DeliverySpy()
        let context = makeContext(recorder: recorder, cleaner: cleaner, delivery: delivery)
        let plan = workflowPlan(name: "Publish", steps: [
            CleanupStep(promptID: UUID(), promptName: "Clean", prompt: "secret prompt one"),
            CleanupStep(promptID: UUID(), promptName: "Professional", prompt: "secret prompt two")
        ])

        context.coordinator.startRecording()
        await waitUntil("recording") { context.coordinator.state == .recording }
        context.clock.advance(by: 1)
        context.coordinator.stopRecording(request: testDictationRequest(cleanup: plan))
        await waitUntil("first workflow request") { await cleaner.callCount == 1 }

        context.coordinator.cancelRecording()
        await cleaner.succeed(with: "late intermediate result")
        await waitUntil("audio deletion") { !FileManager.default.fileExists(atPath: audioURL.path) }

        XCTAssertEqual(context.coordinator.state, .idle)
        XCTAssertTrue(delivery.deliveries.isEmpty)
        XCTAssertFalse(context.logs.entries.contains { $0.message.contains("late intermediate result") })
    }

    @MainActor
    func testDeliveryResultsProduceExpectedLogs() async throws {
        let cases: [(TextDeliveryResult, String)] = [
            (.copied, "Delivered transcription to clipboard"),
            (.inserted, "Inserted transcription in active field"),
            (.fallbackCopied(reason: "denied"), "Automatic insertion unavailable; copied to clipboard (denied)"),
            (.secureFieldCopied, "Secure field detected; copied to clipboard")
        ]

        for (result, expectedLog) in cases {
            let recorder = RecorderSpy()
            recorder.stopURL = try temporaryAudioFile()
            let delivery = DeliverySpy()
            delivery.result = result
            let context = makeContext(recorder: recorder, delivery: delivery)
            await recordAndStop(context)
            XCTAssertTrue(context.logs.entries.contains { $0.message == expectedLog })
        }
    }

    @MainActor
    func testWatchdogAndDeleteLastCapture() async {
        let recorder = RecorderSpy()
        let context = makeContext(recorder: recorder, sleep: { _ in })
        var timeoutCount = 0
        context.coordinator.onRecordingTimeout = { timeoutCount += 1 }

        context.coordinator.startRecording()
        await waitUntil("watchdog") { timeoutCount == 1 }
        context.coordinator.deleteLastCapture()

        XCTAssertEqual(recorder.deleteCount, 1)
        context.coordinator.cancelRecording()
    }

    @MainActor
    func testLateTranscriptionCannotEndReplacementSessionAndReplacementCompletes() async throws {
        for outcome in ["success", "failure"] {
            try await assertLateCompletionIsolation(outcome)
        }
    }

    @MainActor
    func testLateTrimmingCannotMutateReplacementSessionAndReplacementCompletes() async throws {
        for outcome in ["unchanged", "trimmed", "noSpeech"] {
            try await assertLateCompletionIsolation(outcome)
        }
    }

    @MainActor
    private func assertLateCompletionIsolation(_ outcome: String, frozenStop: Bool = false) async throws {
        let original = try temporaryAudioFile()
        let replacement = try temporaryAudioFile()
        let trimmed = try temporaryAudioFile()
        defer { for url in [original, replacement, trimmed] { try? FileManager.default.removeItem(at: url) } }
        let recorder = RecorderSpy()
        recorder.stopURL = original
        let transcriber = ControlledTranscriber()
        let trimmer = ControlledCaptureTrimmer()
        let arbiter = SessionArbiter()
        let isTrimming = !["success", "failure"].contains(outcome)
        let watchdog = SuspendedTestClock()
        let context = makeContext(recorder: recorder, transcriber: transcriber, trimmer: trimmer, arbiter: arbiter, sleep: { _ in try await watchdog.sleep() })
        let coordinator = context.coordinator
        let requestA = testRequest()
        let requestB = replacementRequest()
        let inputB = AudioInputSelection.device(.init(uid: "session-b", name: "B microphone"))
        var ended = 0
        var finished = 0
        var events: [DictationEvent] = []
        coordinator.onEvent = {
            events.append($0)
            if case .sessionEnded = $0 { ended += 1 }
        }
        coordinator.onProcessingFinished = { finished += 1 }
        coordinator.startRecording(request: requestA, trimLeadingAndTrailingSilence: isTrimming)
        await waitUntil("A recording") { coordinator.state == .recording }
        context.clock.advance(by: 1)
        if frozenStop { coordinator.stopRecording() }
        else { coordinator.stopRecording(request: requestA) }
        XCTAssertEqual(coordinator.state, .transcribing)
        guard coordinator.state == .transcribing else { coordinator.cancelRecording(); return }
        await waitUntil("A suspended") {
            if isTrimming { return await trimmer.calls.count == 1 }
            return await transcriber.callCount == 1
        }
        coordinator.cancelRecording()
        recorder.stopURL = replacement
        coordinator.startRecording(request: requestB, audioInput: inputB, trimLeadingAndTrailingSilence: false, reduceLongInternalPauses: true)
        await waitUntil("B recording") { coordinator.state == .recording }
        let snapshotB = coordinator.snapshot
        let endedBefore = ended
        let finishedBefore = finished
        let eventsBefore = events
        switch outcome {
        case "success": await transcriber.succeed(with: "late")
        case "failure": await transcriber.fail()
        case "unchanged": await trimmer.resolve(.unchanged(original))
        case "trimmed": await trimmer.resolve(.trimmed(trimmed))
        default: await trimmer.resolve(.noSpeechDetected)
        }
        await waitUntil("A capture cleanup") {
            !FileManager.default.fileExists(atPath: (outcome == "trimmed" ? trimmed : original).path)
        }
        XCTAssertEqual(coordinator.snapshot, snapshotB, outcome)
        XCTAssertEqual(ended, endedBefore, outcome)
        XCTAssertEqual(finished, finishedBefore, outcome)
        XCTAssertEqual(events, eventsBefore, outcome)
        XCTAssertTrue(context.delivery.deliveries.isEmpty, outcome)
        XCTAssertFalse(FileManager.default.fileExists(atPath: original.path), outcome)
        XCTAssertTrue(FileManager.default.fileExists(atPath: replacement.path), outcome)
        assertLeaseHeld(arbiter)

        context.clock.advance(by: 1)
        if frozenStop { coordinator.stopRecording() }
        else { coordinator.stopRecording(request: requestA) }
        await waitUntil("B trimming") { await trimmer.calls.count == (isTrimming ? 2 : 1) }
        let trimCall = await trimmer.calls.last
        XCTAssertEqual(trimCall?.audioURL, replacement)
        XCTAssertEqual(trimCall?.language, requestB.transcription.language)
        XCTAssertEqual(trimCall?.removeEdgeSilence, false)
        XCTAssertEqual(trimCall?.reduceInternalPauses, true)
        await trimmer.resolve(.unchanged(replacement))
        await waitUntil("B transcription") { await transcriber.callCount == (isTrimming ? 1 : 2) }
        let call = await transcriber.calls.last
        XCTAssertEqual(call?.audioURL, replacement)
        XCTAssertEqual(call?.configuration, requestB.transcription.configuration)
        XCTAssertEqual(call?.apiKey, requestB.transcription.apiKey)
        XCTAssertEqual(call?.prompt, requestB.transcription.prompt)
        XCTAssertEqual(call?.language, requestB.transcription.language)
        XCTAssertEqual(recorder.startedInputs.last, inputB)
        await transcriber.succeed(with: "B result")
        await waitUntil("B capture cleanup") { !FileManager.default.fileExists(atPath: replacement.path) }
        XCTAssertEqual(context.delivery.deliveries.map { $0.0 }, ["B result"])
        XCTAssertEqual(context.delivery.deliveries.first?.1, requestB.outputMode)
        XCTAssertEqual(ended, endedBefore + 1)
        XCTAssertEqual(finished, finishedBefore + 1)
        let lease = arbiter.acquire(.connectionTest)
        XCTAssertNotNil(lease)
        if let lease { arbiter.release(lease) }
    }

    @MainActor
    func testReentrantTerminalCallbacksPreserveReplacementOwnership() async throws {
        for boundary in ["processing", "sessionEnded"] {
            for outcome in ["success", "failure", "cancellation", "noSpeech"] {
                // No-speech and explicit cancellation do not publish processing-finished.
                if boundary == "processing" && outcome == "noSpeech" { continue }
                try await assertReentrantCompletion(boundary: boundary, outcome: outcome)
            }
        }
    }

    @MainActor
    func testReentrantSnapshotWritesCannotContinueWritingIntoReplacementSession() async throws {
        for boundary in ["lastTranscript", "lastAudioURL", "state"] {
            try await assertReentrantCompletion(boundary: boundary, outcome: "success")
        }
    }

    @MainActor
    private func assertReentrantCompletion(boundary: String, outcome: String, frozenStop: Bool = false) async throws {
        let original = try temporaryAudioFile()
        let replacement = try temporaryAudioFile()
        let trimmed = try temporaryAudioFile()
        defer { for url in [original, replacement, trimmed] { try? FileManager.default.removeItem(at: url) } }
        let recorder = RecorderSpy()
        recorder.stopURL = original
        let transcriber = ControlledTranscriber()
        let trimmer = ControlledCaptureTrimmer()
        let arbiter = SessionArbiter()
        let watchdog = SuspendedTestClock()
        let context = makeContext(recorder: recorder, transcriber: transcriber, trimmer: trimmer, arbiter: arbiter, sleep: { _ in try await watchdog.sleep() })
        let coordinator = context.coordinator
        let request = testRequest()
        var ended = 0
        var restarted = false
        var armed = false
        var replacementSnapshots: [DictationSnapshot] = []
        let restart: () -> Void = {
            guard armed, !restarted else { return }
            restarted = true
            coordinator.cancelRecording()
            coordinator.dismissError()
            recorder.stopURL = replacement
            coordinator.startRecording(request: self.replacementRequest(), trimLeadingAndTrailingSilence: false)
        }
        coordinator.onProcessingFinished = { if boundary == "processing" { restart() } }
        coordinator.onEvent = {
            if case .sessionEnded = $0 {
                ended += 1
                if boundary == "sessionEnded" { restart() }
            }
        }
        coordinator.onSnapshot = { snapshot in
            if restarted, snapshot.state == .requestingPermission || !replacementSnapshots.isEmpty {
                replacementSnapshots.append(snapshot)
            }
            guard armed, !restarted else { return }
            if (boundary == "lastTranscript" && snapshot.lastTranscript == "A result") ||
                (boundary == "lastAudioURL" && snapshot.lastAudioURL == trimmed) ||
                (boundary == "state" && snapshot.state == .idle) { restart() }
        }
        let needsTrim = outcome == "noSpeech" || boundary == "lastAudioURL"
        coordinator.startRecording(request: request, trimLeadingAndTrailingSilence: needsTrim)
        await waitUntil("A recording") { coordinator.state == .recording }
        context.clock.advance(by: 1)
        if frozenStop { coordinator.stopRecording() }
        else { coordinator.stopRecording(request: request) }
        XCTAssertEqual(coordinator.state, .transcribing)
        guard coordinator.state == .transcribing else { coordinator.cancelRecording(); return }
        await waitUntil("A suspended") {
            if needsTrim { return await trimmer.calls.count == 1 }
            return await transcriber.callCount == 1
        }
        armed = true
        if needsTrim {
            await trimmer.resolve(outcome == "noSpeech" ? .noSpeechDetected : .trimmed(trimmed))
        } else if outcome == "failure" {
            await transcriber.fail()
        } else if outcome == "cancellation" {
            if boundary == "sessionEnded" { coordinator.cancelRecording() }
            await transcriber.fail(with: CancellationError())
        } else {
            await transcriber.succeed(with: "A result")
        }
        await waitUntil("A unwound") {
            !FileManager.default.fileExists(atPath: (boundary == "lastAudioURL" ? trimmed : original).path)
        }
        await waitUntil("replacement recording") { coordinator.state == .recording }
        XCTAssertTrue(restarted, "\(boundary)/\(outcome)")
        XCTAssertEqual(ended, 1, "\(boundary)/\(outcome)")
        assertLeaseHeld(arbiter)
        XCTAssertFalse(FileManager.default.fileExists(atPath: original.path))
        XCTAssertTrue(FileManager.default.fileExists(atPath: replacement.path))
        if let first = replacementSnapshots.first {
            XCTAssertEqual(replacementSnapshots.map(\.state), [.requestingPermission, .recording])
            for snapshot in replacementSnapshots {
                XCTAssertTrue(snapshot.state == .requestingPermission || snapshot.state == .recording)
                XCTAssertEqual(snapshot.lastAudioURL, first.lastAudioURL)
                XCTAssertEqual(snapshot.lastTranscript, first.lastTranscript)
            }
        } else { XCTFail("Missing replacement snapshots") }
        coordinator.onSnapshot = nil
        context.clock.advance(by: 1)
        if frozenStop { coordinator.stopRecording() }
        else { coordinator.stopRecording(request: request) }
        let expectedCalls = needsTrim ? 1 : 2
        await waitUntil("B transcription") { await transcriber.callCount == expectedCalls }
        await transcriber.succeed(with: "B result")
        await waitUntil("B cleanup") { !FileManager.default.fileExists(atPath: replacement.path) }
        XCTAssertEqual(context.delivery.deliveries.filter { $0.0 == "B result" }.count, 1)
        XCTAssertEqual(ended, 2)
        let lease = arbiter.acquire(.connectionTest)
        XCTAssertNotNil(lease)
        if let lease { arbiter.release(lease) }
    }

    @MainActor
    private func assertLeaseHeld(_ arbiter: SessionArbiter) {
        let competing = arbiter.acquire(.connectionTest)
        XCTAssertNil(competing, "Replacement must retain exclusive ownership")
        if let competing { arbiter.release(competing) }
    }

    private func replacementRequest() -> DictationRequest {
        DictationRequest(transcription: TranscriptionRequest(
            configuration: .init(name: "B", baseURL: "https://b.example.com/v1", path: "transcribe", model: "b-model"),
            apiKey: "b-test-credential", prompt: "B prompt", language: "en"
        ), cleanup: nil, outputMode: .paste)
    }

    @MainActor
    private func recordAndStop(
        _ context: Context,
        cleanupEnabled: Bool = false,
        cleanupFailurePolicy: CleanupFailurePolicy = .useRawTranscript
    ) async {
        context.coordinator.startRecording()
        await waitUntil("recording") { context.coordinator.state == .recording }
        context.clock.advance(by: 1)
        stopCoordinator(
            context.coordinator,
            cleanupEnabled: cleanupEnabled,
            cleanupFailurePolicy: cleanupFailurePolicy
        )
        await waitUntil("terminal state") {
            context.coordinator.state == .idle || {
                if case .error = context.coordinator.state { return true }
                return false
            }()
        }
    }

    @MainActor
    private func recordAndStop(_ context: Context, request: DictationRequest) async {
        context.coordinator.startRecording()
        await waitUntil("recording") { context.coordinator.state == .recording }
        context.clock.advance(by: 1)
        context.coordinator.stopRecording(request: request)
        await waitUntil("terminal state") {
            context.coordinator.state == .idle || {
                if case .error = context.coordinator.state { return true }
                return false
            }()
        }
    }

    private func testRequest() -> DictationRequest {
        DictationRequest(
            transcription: TranscriptionRequest(
                configuration: testSTTConfiguration,
                apiKey: "stt-secret",
                prompt: nil,
                language: "fr"
            ),
            cleanup: nil,
            outputMode: .clipboard
        )
    }

    private func workflowPlan(name: String, steps: [CleanupStep]) -> CleanupPlan {
        CleanupPlan(
            configuration: .openAIResponses,
            apiKey: "cleanup-secret",
            format: .responses,
            failurePolicy: .stop,
            kind: .workflow(id: UUID(), name: name),
            steps: steps
        )
    }

    @MainActor
    private func makeContext(
        recorder: any AudioRecording = RecorderSpy(),
        transcriber: any SpeechTranscribing = TranscriberSpy(),
        cleaner: any TextCleaning = CleanerSpy(),
        trimmer: any AudioCaptureTrimming = PassthroughAudioCaptureTrimmer(),
        delivery: DeliverySpy = DeliverySpy(),
        permission: any MicrophonePermissionRequesting = PermissionSpy(),
        arbiter: (any SessionArbitrating)? = nil,
        sleep: @escaping (Duration) async throws -> Void = { duration in
            try await Task.sleep(for: duration)
        }
    ) -> Context {
        let clock = MutableDate()
        let logs = TestLogStore()
        let dependencies = DictationDependencies(
            audioRecorder: recorder,
            audioCaptureTrimmer: trimmer,
            microphonePermission: permission,
            textDelivery: delivery,
            transcriber: transcriber,
            cleaner: cleaner,
            logger: logs,
            sessionArbiter: arbiter
        )
        return Context(
            coordinator: DictationCoordinator(
                dependencies: dependencies,
                now: { clock.value },
                sleep: sleep
            ),
            clock: clock,
            logs: logs,
            delivery: delivery
        )
    }
}

@MainActor
private struct Context {
    let coordinator: DictationCoordinator
    let clock: MutableDate
    let logs: TestLogStore
    let delivery: DeliverySpy
}
