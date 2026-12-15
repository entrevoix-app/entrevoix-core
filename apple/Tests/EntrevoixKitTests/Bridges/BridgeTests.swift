import EntrevoixFFI
import Foundation
import XCTest
@testable import EntrevoixKit

private final class RecordingJob: UiJob, @unchecked Sendable {
    nonisolated(unsafe) var ranOnMainThread: [Bool] = []
    let ran: XCTestExpectation

    init(ran: XCTestExpectation) {
        self.ran = ran
        super.init(noHandle: NoHandle())
    }

    required init(unsafeFromHandle handle: UInt64) { fatalError("unused") }

    override func run() {
        ranOnMainThread.append(Thread.isMainThread)
        ran.fulfill()
    }
}

final class BridgeTests: XCTestCase {
    @MainActor
    func testMainUiExecutorNeverRunsAJobInline() async {
        let job = RecordingJob(ran: expectation(description: "job ran"))

        MainUiExecutor().dispatch(job: job)

        XCTAssertTrue(job.ranOnMainThread.isEmpty)
        await fulfillment(of: [job.ran], timeout: 5)
        XCTAssertEqual(job.ranOnMainThread, [true])
    }

    func testMainUiExecutorRunsJobsDispatchedOffTheMainThreadOnIt() async {
        let job = RecordingJob(ran: expectation(description: "job ran"))

        await Task.detached { MainUiExecutor().dispatch(job: job) }.value

        await fulfillment(of: [job.ran], timeout: 5)
        XCTAssertEqual(job.ranOnMainThread, [true])
    }

    func testMemorySecretStoreUsesUppercaseIdentifiersAcrossTheFFI() throws {
        let id = UUID()
        let store = MemorySecretStore([id: "secret"])

        XCTAssertEqual(try store.read(ids: [id.uuidString, UUID().uuidString, "not-a-uuid"]), [id.uuidString: "secret"])
        try store.save(secrets: [id.uuidString.lowercased(): "replaced", "not-a-uuid": "dropped"])
        XCTAssertEqual(try store.read(profileIDs: [id]), [id: "replaced"])
    }

    func testPreferencesSnapshotServesTheLatestEncodedPreferences() throws {
        var preferences = AppPreferences()
        let snapshot = PreferencesSnapshot(preferences)
        preferences.triggerMode = .toggle

        snapshot.update(preferences)

        let decoded = try JSONDecoder().decode(AppPreferences.self, from: Data(snapshot.preferencesJson().utf8))
        XCTAssertEqual(decoded.triggerMode, .toggle)
    }

    func testNativeErrorsMapOntoTheFFIError() {
        XCTAssertEqual(CancellationError().bridgedFFIError, .Cancelled)
        XCTAssertEqual(
            ProviderUnavailableError(capability: .stt, reason: .missingAPIKey).bridgedFFIError,
            .ProviderUnavailable(capability: .stt, reason: .missingApiKey)
        )
        XCTAssertEqual(StubError.failure.bridgedFFIError, .Failed(message: .verbatim("Visible failure"), logMessage: "Safe failure"))
    }
}
