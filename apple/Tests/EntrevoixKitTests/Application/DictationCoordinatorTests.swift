import Foundation
import XCTest
@testable import EntrevoixKit

// The facade runs the Rust coordinator, which builds each request from the preferences when
// a session starts. Request-precedence, session-arbiter and request-argument checks of the
// Swift coordinator live in `crates/entrevoix-core/tests/dictation_coordinator.rs`.
final class DictationCoordinatorTests: XCTestCase {
    @MainActor
    func testStopUsesTheRequestFrozenAtStart() async throws {
        let url = try temporaryAudioFile()
        defer { try? FileManager.default.removeItem(at: url) }
        let recorder = RecorderSpy()
        recorder.stopURL = url
        let transcriber = TranscriberSpy(result: .success("ok"))
        let watchdog = SuspendedTestClock()
        let context = makeContext(recorder: recorder, transcriber: transcriber,
                                  sleep: { try await watchdog.sleep(for: $0) })
        defer { context.coordinator.cancelRecording() }
        context.coordinator.startRecording()
        await waitUntil("recording") { context.coordinator.state == .recording }
        context.preferences.update(applePreferences(language: .english, outputMode: .paste))
        context.clock.advance(by: 1)
        context.coordinator.stopRecording()
        await waitUntil("capture deleted") { !FileManager.default.fileExists(atPath: url.path) }
        XCTAssertEqual(context.coordinator.state, .idle)
        XCTAssertEqual(context.coordinator.lastTranscript, "ok")
        let calls = await transcriber.calls
        XCTAssertEqual(calls.map(\.language), ["fr"])
        XCTAssertEqual(context.delivery.deliveries.first?.1, .clipboard)
    }

    @MainActor
    func testStartWithoutAUsableProviderStaysIdle() async throws {
        let recorder = RecorderSpy()
        var preferences = applePreferences()
        preferences.selectedSTTProviderID = nil
        let context = makeContext(recorder: recorder, preferences: preferences)
        var events: [DictationEvent] = []
        context.coordinator.onEvent = { events.append($0) }
        context.coordinator.startRecording()
        XCTAssertEqual(context.coordinator.state, .idle)
        XCTAssertTrue(events.isEmpty)
        XCTAssertEqual(recorder.startCount + recorder.stopCount + recorder.cancelCount, 0)
        XCTAssertEqual(context.logs.entries.last?.message, "Error: no usable STT provider is selected.")
    }

    @MainActor
    func testStopIgnoresIdleAndPendingPermissionThenCompletesNewRecording() async throws {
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
        context.coordinator.stopRecording()
        XCTAssertEqual(snapshots, initialSnapshots)
        XCTAssertTrue(events.isEmpty)
        XCTAssertEqual(recorder.startCount + recorder.stopCount + recorder.cancelCount, 0)
        context.coordinator.startRecording()
        await waitUntil("permission suspended") { permission.isPending }
        let pendingSnapshots = snapshots
        context.coordinator.stopRecording()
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
        context.coordinator.startRecording()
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
        await waitUntil("idle") { context.coordinator.state == .idle }
    }

    @MainActor
    func testStopHonorsExactMinimumDuration() async throws {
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
            context.coordinator.startRecording()
            await waitUntil("recording") { context.coordinator.state == .recording }
            context.clock.advance(by: duration)
            context.coordinator.stopRecording()
            await waitUntil("capture cleanup") { !FileManager.default.fileExists(atPath: url.path) }
            await waitUntil("idle") { context.coordinator.state == .idle }
            let calls = await transcriber.calls
            XCTAssertEqual(calls.count, duration < 0.25 ? 0 : 1)
            XCTAssertEqual(recorder.cancelCount, duration < 0.25 ? 1 : 0)
            if duration == 0.25 { XCTAssertEqual(context.coordinator.lastTranscript, "ok") }
        }
    }

    @MainActor
    func testWatchdogCompletesAndEarlierStopSuppressesTimeout() async throws {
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
            // The core stops the recording itself before it reports the timeout.
            context.coordinator.onRecordingTimeout = { timeouts += 1 }
            context.coordinator.startRecording()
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
            await waitUntil("idle") { context.coordinator.state == .idle }
            XCTAssertEqual(timeouts, explicitStop ? 0 : 1)
            let calls = await transcriber.calls
            XCTAssertEqual(calls.count, 1)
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

        XCTAssertEqual(context.coordinator.state, .error(.microphonePermissionDenied))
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
        await waitUntil("permission suspended") { permission.isPending }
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

        XCTAssertEqual(context.coordinator.state, .error(.recordingFailed(message: .recordingCouldNotStart)))
        XCTAssertEqual(context.logs.entries.last?.message, "Error: Safe failure")
    }

    @MainActor
    func testNoSpeechCaptureDoesNotReachTheTranscriber() async throws {
        let recorder = RecorderSpy()
        recorder.stopURL = try temporaryAudioFile()
        let trimmer = AudioCaptureTrimmerSpy(result: .noSpeechDetected)
        let transcriber = TranscriberSpy()
        let context = makeContext(recorder: recorder, transcriber: transcriber, trimmer: trimmer)

        await recordAndStop(context)

        XCTAssertEqual(context.coordinator.state, .error(.noSpeechDetected))
        let trimCallCount = await trimmer.calls.count
        let transcriptionCalls = await transcriber.calls
        XCTAssertEqual(trimCallCount, 1)
        XCTAssertTrue(transcriptionCalls.isEmpty)
        await waitUntil("capture deleted") { recorder.deleteCount == 1 }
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

        await recordAndStop(context)
        await waitUntil("captures deleted") {
            !FileManager.default.fileExists(atPath: originalURL.path) && !FileManager.default.fileExists(atPath: trimmedURL.path)
        }

        let transcriptionCalls = await transcriber.calls
        XCTAssertEqual(transcriptionCalls.first?.audioURL.path, trimmedURL.path)
    }

    @MainActor
    func testDisabledSilenceTrimmingBypassesTheTrimmer() async throws {
        let recorder = RecorderSpy()
        recorder.stopURL = try temporaryAudioFile()
        let trimmer = AudioCaptureTrimmerSpy(result: .noSpeechDetected)
        let context = makeContext(recorder: recorder, trimmer: trimmer,
                                  preferences: applePreferences(trimLeadingAndTrailingSilence: false))

        await recordAndStop(context)

        XCTAssertEqual(context.coordinator.state, .idle)
        let trimCallCount = await trimmer.calls.count
        XCTAssertEqual(trimCallCount, 0)
    }

    @MainActor
    func testReducingInternalPausesProcessesCaptureWithoutEdgeTrimming() async throws {
        let recorder = RecorderSpy()
        recorder.stopURL = try temporaryAudioFile()
        let trimmer = AudioCaptureTrimmerSpy(result: .unchanged(recorder.stopURL!))
        let context = makeContext(recorder: recorder, trimmer: trimmer, preferences: applePreferences(
            trimLeadingAndTrailingSilence: false,
            reduceLongInternalPauses: true
        ))

        await recordAndStop(context)

        let calls = await trimmer.calls
        let call = try XCTUnwrap(calls.first)
        XCTAssertFalse(call.removeEdgeSilence)
        XCTAssertTrue(call.reduceInternalPauses)
        XCTAssertEqual(call.language, "fr")
    }

    @MainActor
    func testRecordingForwardsTheFrozenAudioInputToTheRecorder() async {
        let recorder = RecorderSpy()
        let input = AudioInputSelection.device(.init(uid: "usb-mic", name: "USB Microphone"))
        let context = makeContext(recorder: recorder, preferences: applePreferences(audioInput: input))

        context.coordinator.startRecording()
        await waitUntil("recording") { context.coordinator.state == .recording }

        XCTAssertEqual(recorder.startedInputs, [input])
        XCTAssertEqual(recorder.startedInputs.first.map { if case .device(let device) = $0 { device.name } else { "" } }, "USB Microphone")
        context.coordinator.cancelRecording()
    }

    @MainActor
    func testAudioInputFallbackIsLoggedWithoutDeviceDetails() async {
        let recorder = RecorderSpy()
        recorder.startResult = .fellBackToSystemDefault
        let context = makeContext(recorder: recorder, preferences: applePreferences(
            audioInput: .device(.init(uid: "private-uid", name: "Private Mic"))
        ))

        context.coordinator.startRecording()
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
        context.coordinator.stopRecording()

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
        context.coordinator.stopRecording()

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
        var preferences = applePreferences(outputMode: .paste)
        preferences.dictationDictionary = ["Entrevoix"]
        let context = makeContext(recorder: recorder, transcriber: transcriber, cleaner: cleaner, preferences: preferences)
        var started = 0
        var stopped = 0
        var finished = 0
        context.coordinator.onRecordingStarted = { started += 1 }
        context.coordinator.onRecordingStopped = { stopped += 1 }
        context.coordinator.onProcessingFinished = { finished += 1 }

        await recordAndStop(context)
        await waitUntil("capture deleted") { !FileManager.default.fileExists(atPath: audioURL.path) }

        let calls = await transcriber.calls
        XCTAssertEqual(calls.count, 1)
        XCTAssertEqual(calls[0].audioURL.path, audioURL.path)
        XCTAssertEqual(calls[0].language, "fr")
        XCTAssertEqual(calls[0].dictionaryTerms, ["Entrevoix"])
        XCTAssertEqual(context.delivery.deliveries.first?.0, "Hello Entrevoix")
        XCTAssertEqual(context.delivery.deliveries.first?.1, .paste)
        XCTAssertEqual(context.coordinator.lastTranscript, "Hello Entrevoix")
        let cleanerCalls = await cleaner.calls
        XCTAssertTrue(cleanerCalls.isEmpty)
        XCTAssertEqual(started, 1)
        XCTAssertEqual(stopped, 1)
        XCTAssertEqual(finished, 1)
        XCTAssertNil(context.coordinator.lastAudioURL)
        XCTAssertTrue(context.logs.entries.contains { $0.message == "Processing audio locally with Apple Speech" })
        XCTAssertFalse(context.logs.entries.contains { $0.message.contains("Hello Entrevoix") })
    }

    @MainActor
    func testCleanupSuccessUsesEnhancedText() async throws {
        let recorder = RecorderSpy()
        recorder.stopURL = try temporaryAudioFile()
        let cleaner = CleanerSpy(result: .success("cleaned"))
        let prompt = CleanupPrompt(name: "Clean", systemImageName: "wand.and.stars", instructions: "clean it")
        let context = makeContext(recorder: recorder, cleaner: cleaner,
                                  preferences: applePreferences(cleanup: .prompt(prompt.id), prompts: [prompt]))
        var cleanupStarted = 0
        context.coordinator.onTextCleanupStarted = { cleanupStarted += 1 }

        await recordAndStop(context)

        XCTAssertEqual(context.coordinator.lastTranscript, "cleaned")
        XCTAssertEqual(context.delivery.deliveries.first?.0, "cleaned")
        XCTAssertEqual(cleanupStarted, 1)
        let calls = await cleaner.calls
        XCTAssertEqual(calls.first?.text, "raw transcript")
        XCTAssertEqual(calls.first?.prompt, "clean it")
    }

    @MainActor
    func testCleanupFailureCanUseRawTranscriptOrStop() async throws {
        for policy in [CleanupFailurePolicy.useRawTranscript, .stop] {
            let recorder = RecorderSpy()
            recorder.stopURL = try temporaryAudioFile()
            let cleaner = CleanerSpy(result: .failure(.failure))
            let prompt = CleanupPrompt(name: "Clean", systemImageName: "wand.and.stars", instructions: "clean it")
            let context = makeContext(recorder: recorder, cleaner: cleaner, preferences: applePreferences(
                cleanup: .prompt(prompt.id), prompts: [prompt], failurePolicy: policy
            ))

            await recordAndStop(context)

            XCTAssertEqual(context.coordinator.lastTranscript, "raw transcript")
            if policy == .useRawTranscript {
                XCTAssertEqual(context.coordinator.state, .idle)
                XCTAssertEqual(context.delivery.deliveries.count, 1)
                XCTAssertTrue(context.logs.entries.contains { $0.message.contains("Using raw transcription") })
            } else {
                XCTAssertEqual(context.coordinator.state, .error(.cleanupFailed(message: "Visible failure")))
                XCTAssertTrue(context.delivery.deliveries.isEmpty)
            }
        }
    }

    @MainActor
    func testWorkflowRunsEachPromptSequentiallyWithProgressAndSafeLogs() async throws {
        let recorder = RecorderSpy()
        recorder.stopURL = try temporaryAudioFile()
        let cleaner = CleanerSpy(results: [.success("first result"), .success("second result")])
        let (preferences, _) = workflowPreferences(name: "Publish", steps: [
            ("Clean", "secret prompt one"), ("Professional", "secret prompt two")
        ])
        let context = makeContext(recorder: recorder, cleaner: cleaner, preferences: preferences)
        var progress: [(Int, Int)] = []
        var cleanupStarted = 0
        context.coordinator.onTextCleanupStarted = { cleanupStarted += 1 }
        context.coordinator.onEvent = { event in
            if case .cleanupStepStarted(let current, let total) = event {
                progress.append((current, total))
            }
        }

        await recordAndStop(context)

        let calls = await cleaner.calls
        XCTAssertEqual(calls.map(\.text), ["raw transcript", "first result"])
        XCTAssertEqual(calls.map(\.prompt), ["secret prompt one", "secret prompt two"])
        XCTAssertEqual(progress.map { "\($0.0)/\($0.1)" }, ["1/2", "2/2"])
        XCTAssertEqual(cleanupStarted, 1)
        XCTAssertEqual(context.delivery.deliveries.first?.0, "second result")
        XCTAssertEqual(context.coordinator.state, .idle)
        XCTAssertTrue(context.logs.entries.contains { $0.message.contains("Workflow Publish step 1/2 completed") })
        XCTAssertTrue(context.logs.entries.contains { $0.message.contains("Workflow Publish completed") })
        XCTAssertFalse(context.logs.entries.contains { $0.message.contains("raw transcript") || $0.message.contains("secret prompt") || $0.message.contains("first result") })
    }

    @MainActor
    func testWorkflowFailureDeliversLastSuccessfulResultAndReportsFailingStep() async throws {
        let recorder = RecorderSpy()
        recorder.stopURL = try temporaryAudioFile()
        let cleaner = CleanerSpy(results: [.success("first result"), .failure(.failure)])
        let (preferences, _) = workflowPreferences(name: "Publish", steps: [
            ("Clean", "secret prompt one"), ("Professional", "secret prompt two"), ("Never reached", "secret prompt three")
        ])
        let context = makeContext(recorder: recorder, cleaner: cleaner, preferences: preferences)

        await recordAndStop(context)

        let calls = await cleaner.calls
        XCTAssertEqual(calls.count, 2)
        XCTAssertEqual(context.delivery.deliveries.first?.0, "first result")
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
        let cleaner = CleanerSpy(results: [.failure(.failure)])
        let (preferences, _) = workflowPreferences(name: "Publish", steps: [("Clean", "secret prompt")])
        let context = makeContext(recorder: recorder, cleaner: cleaner, preferences: preferences)

        await recordAndStop(context)

        XCTAssertEqual(context.delivery.deliveries.first?.0, "raw transcript")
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
        await waitUntil("capture deleted") { !FileManager.default.fileExists(atPath: audioURL.path) }

        XCTAssertEqual(context.coordinator.state, .error(.transcriptionFailed(message: "Visible failure")))
        XCTAssertTrue(context.logs.entries.contains { $0.message == "Error: Safe failure" })
    }

    @MainActor
    func testCancellationIgnoresLateTranscriptionAndDeletesAudio() async throws {
        let recorder = RecorderSpy()
        let audioURL = try temporaryAudioFile()
        recorder.stopURL = audioURL
        let transcriber = ControlledTranscriber()
        let context = makeContext(recorder: recorder, transcriber: transcriber)
        var events: [DictationEvent] = []
        context.coordinator.onEvent = { events.append($0) }

        context.coordinator.startRecording()
        await waitUntil("recording") { context.coordinator.state == .recording }
        context.clock.advance(by: 1)
        context.coordinator.stopRecording()
        await waitUntil("transcriber call") { await transcriber.callCount == 1 }
        context.coordinator.cancelRecording()
        await transcriber.succeed(with: "late secret transcript")
        await waitUntil("audio deletion") { !FileManager.default.fileExists(atPath: audioURL.path) }

        XCTAssertEqual(context.coordinator.state, .idle)
        XCTAssertTrue(context.delivery.deliveries.isEmpty)
        XCTAssertFalse(context.logs.entries.contains { $0.message.contains("late secret transcript") })
        // The FFI-only `recordingCancelled` event is dropped: the shell plays that sound itself.
        XCTAssertEqual(events, [.recordingStarted, .recordingStopped, .sessionEnded])
    }

    @MainActor
    func testWorkflowCancellationStopsBeforeTheNextStepAndDeletesAudio() async throws {
        let recorder = RecorderSpy()
        let audioURL = try temporaryAudioFile()
        recorder.stopURL = audioURL
        let cleaner = ControlledCleaner()
        let (preferences, _) = workflowPreferences(name: "Publish", steps: [
            ("Clean", "secret prompt one"), ("Professional", "secret prompt two")
        ])
        let context = makeContext(recorder: recorder, cleaner: cleaner, preferences: preferences)

        context.coordinator.startRecording()
        await waitUntil("recording") { context.coordinator.state == .recording }
        context.clock.advance(by: 1)
        context.coordinator.stopRecording()
        await waitUntil("first workflow request") { await cleaner.callCount == 1 }

        context.coordinator.cancelRecording()
        await cleaner.succeed(with: "late intermediate result")
        await waitUntil("audio deletion") { !FileManager.default.fileExists(atPath: audioURL.path) }

        XCTAssertEqual(context.coordinator.state, .idle)
        XCTAssertTrue(context.delivery.deliveries.isEmpty)
        let cleanupCalls = await cleaner.callCount
        XCTAssertEqual(cleanupCalls, 1)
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
    func testReleasingTheFacadeClosesTheCoreSession() async {
        let recorder = RecorderSpy()
        let permission = PendingPermissionProvider()
        var context: Context? = makeContext(recorder: recorder, permission: permission)
        weak let coordinator = context?.coordinator
        context?.coordinator.startRecording()
        await waitUntil("permission suspended") { permission.isPending }

        context = nil

        XCTAssertNil(coordinator)
        await waitUntil("session cancelled") { recorder.cancelCount == 1 }
        permission.resolvePermission(true)
        await Task.yield()
        XCTAssertEqual(recorder.startCount, 0)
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
    private func assertLateCompletionIsolation(_ outcome: String) async throws {
        let original = try temporaryAudioFile()
        let replacement = try temporaryAudioFile()
        let trimmed = try temporaryAudioFile()
        defer { for url in [original, replacement, trimmed] { try? FileManager.default.removeItem(at: url) } }
        let recorder = RecorderSpy()
        recorder.stopURL = original
        let transcriber = ControlledTranscriber()
        let trimmer = ControlledCaptureTrimmer()
        let isTrimming = !["success", "failure"].contains(outcome)
        let watchdog = SuspendedTestClock()
        let context = makeContext(recorder: recorder, transcriber: transcriber, trimmer: trimmer,
                                  preferences: applePreferences(trimLeadingAndTrailingSilence: isTrimming),
                                  sleep: { _ in try await watchdog.sleep() })
        let coordinator = context.coordinator
        let inputB = AudioInputSelection.device(.init(uid: "session-b", name: "B microphone"))
        var ended = 0
        var finished = 0
        var events: [DictationEvent] = []
        coordinator.onEvent = {
            events.append($0)
            if case .sessionEnded = $0 { ended += 1 }
        }
        coordinator.onProcessingFinished = { finished += 1 }
        coordinator.startRecording()
        await waitUntil("A recording") { coordinator.state == .recording }
        context.clock.advance(by: 1)
        coordinator.stopRecording()
        XCTAssertEqual(coordinator.state, .transcribing)
        guard coordinator.state == .transcribing else { coordinator.cancelRecording(); return }
        await waitUntil("A suspended") {
            if isTrimming { return await trimmer.calls.count == 1 }
            return await transcriber.callCount == 1
        }
        coordinator.cancelRecording()
        recorder.stopURL = replacement
        context.preferences.update(applePreferences(
            language: .english, outputMode: .paste, audioInput: inputB,
            trimLeadingAndTrailingSilence: false, reduceLongInternalPauses: true
        ))
        coordinator.startRecording()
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

        context.clock.advance(by: 1)
        coordinator.stopRecording()
        await waitUntil("B trimming") { await trimmer.calls.count == (isTrimming ? 2 : 1) }
        let trimCall = await trimmer.calls.last
        XCTAssertEqual(trimCall?.audioURL.path, replacement.path)
        XCTAssertEqual(trimCall?.language, "en")
        XCTAssertEqual(trimCall?.removeEdgeSilence, false)
        XCTAssertEqual(trimCall?.reduceInternalPauses, true)
        await trimmer.resolve(.unchanged(replacement))
        await waitUntil("B transcription") { await transcriber.callCount == (isTrimming ? 1 : 2) }
        let call = await transcriber.calls.last
        XCTAssertEqual(call?.audioURL.path, replacement.path)
        XCTAssertEqual(call?.language, "en")
        XCTAssertEqual(recorder.startedInputs.last, inputB)
        await transcriber.succeed(with: "B result")
        await waitUntil("B capture cleanup") { !FileManager.default.fileExists(atPath: replacement.path) }
        await waitUntil("B ended") { ended == endedBefore + 1 }
        XCTAssertEqual(context.delivery.deliveries.map { $0.0 }, ["B result"])
        XCTAssertEqual(context.delivery.deliveries.first?.1, .paste)
        XCTAssertEqual(finished, finishedBefore + 1)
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
    private func assertReentrantCompletion(boundary: String, outcome: String) async throws {
        let original = try temporaryAudioFile()
        let replacement = try temporaryAudioFile()
        let trimmed = try temporaryAudioFile()
        defer { for url in [original, replacement, trimmed] { try? FileManager.default.removeItem(at: url) } }
        let recorder = RecorderSpy()
        recorder.stopURL = original
        let transcriber = ControlledTranscriber()
        let trimmer = ControlledCaptureTrimmer()
        let watchdog = SuspendedTestClock()
        let needsTrim = outcome == "noSpeech" || boundary == "lastAudioURL"
        let context = makeContext(recorder: recorder, transcriber: transcriber, trimmer: trimmer,
                                  preferences: applePreferences(trimLeadingAndTrailingSilence: needsTrim),
                                  sleep: { _ in try await watchdog.sleep() })
        let coordinator = context.coordinator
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
            context.preferences.update(applePreferences(language: .english, outputMode: .paste,
                                                        trimLeadingAndTrailingSilence: false))
            coordinator.startRecording()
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
                (boundary == "lastAudioURL" && snapshot.lastAudioURL?.path == trimmed.path) ||
                (boundary == "state" && snapshot.state == .idle) { restart() }
        }
        coordinator.startRecording()
        await waitUntil("A recording") { coordinator.state == .recording }
        context.clock.advance(by: 1)
        coordinator.stopRecording()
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
        XCTAssertFalse(FileManager.default.fileExists(atPath: original.path))
        XCTAssertTrue(FileManager.default.fileExists(atPath: replacement.path))
        if let first = replacementSnapshots.first {
            XCTAssertEqual(replacementSnapshots.map(\.state), [.requestingPermission, .recording], "\(boundary)/\(outcome)")
            for snapshot in replacementSnapshots {
                XCTAssertEqual(snapshot.lastAudioURL, first.lastAudioURL)
                XCTAssertEqual(snapshot.lastTranscript, first.lastTranscript)
            }
        } else { XCTFail("Missing replacement snapshots") }
        coordinator.onSnapshot = nil
        context.clock.advance(by: 1)
        coordinator.stopRecording()
        let expectedCalls = needsTrim ? 1 : 2
        await waitUntil("B transcription") { await transcriber.callCount == expectedCalls }
        await transcriber.succeed(with: "B result")
        await waitUntil("B cleanup") { !FileManager.default.fileExists(atPath: replacement.path) }
        await waitUntil("B ended") { ended == 2 }
        XCTAssertEqual(context.delivery.deliveries.filter { $0.0 == "B result" }.count, 1)
    }

    @MainActor
    private func recordAndStop(_ context: Context) async {
        context.coordinator.startRecording()
        await waitUntil("recording") { context.coordinator.state == .recording }
        context.clock.advance(by: 1)
        context.coordinator.stopRecording()
        await waitUntil("terminal state") {
            context.coordinator.state == .idle || {
                if case .error = context.coordinator.state { return true }
                return false
            }()
        }
    }

    /// A workflow of `steps` (name, instructions) selected for Apple cleanup.
    private func workflowPreferences(name: String, steps: [(String, String)]) -> (AppPreferences, CleanupWorkflow) {
        let prompts = steps.map { CleanupPrompt(name: $0.0, systemImageName: "wand.and.stars", instructions: $0.1) }
        let workflow = CleanupWorkflow(name: name, promptIDs: prompts.map(\.id))
        return (applePreferences(cleanup: .workflow(workflow.id), prompts: prompts, workflows: [workflow], failurePolicy: .stop), workflow)
    }

    @MainActor
    private func makeContext(
        recorder: any AudioRecording = RecorderSpy(),
        transcriber: LocalSpeechFake = TranscriberSpy(),
        cleaner: LocalCleanupFake = CleanerSpy(),
        trimmer: any AudioCaptureTrimming = PassthroughAudioCaptureTrimmer(),
        delivery: DeliverySpy = DeliverySpy(),
        permission: any MicrophonePermissionRequesting = PermissionSpy(),
        preferences: AppPreferences = applePreferences(),
        sleep: @escaping (Duration) async throws -> Void = { duration in
            try await Task.sleep(for: duration)
        }
    ) -> Context {
        let clock = MutableDate()
        let logs = TestLogStore()
        let snapshot = PreferencesSnapshot(preferences)
        let dependencies = dictationDependencies(
            recorder: recorder, transcriber: transcriber, cleaner: cleaner, trimmer: trimmer,
            delivery: delivery, permission: permission, logs: logs, preferences: snapshot
        )
        return Context(
            coordinator: DictationCoordinator(
                dependencies: dependencies,
                now: { MainActor.assumeIsolated { clock.value } },
                sleep: sleep
            ),
            clock: clock,
            logs: logs,
            delivery: delivery,
            preferences: snapshot
        )
    }
}

@MainActor
private struct Context {
    let coordinator: DictationCoordinator
    let clock: MutableDate
    let logs: TestLogStore
    let delivery: DeliverySpy
    let preferences: PreferencesSnapshot
}
