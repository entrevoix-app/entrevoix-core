import AVFAudio
import EntrevoixAppleKit
import EntrevoixFFI
import Foundation
import XCTest

final class M4AAudioUploadEncoderTests: XCTestCase {
    func testEncodesA16KilohertzMonoCaptureThatAVAudioFileReadsBack() async throws {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: directory) }
        let wavURL = directory.appendingPathComponent("capture.wav")
        try writeTone(to: wavURL, seconds: 1)

        let data = try await M4AAudioUploadEncoder().encode(wavPath: wavURL.path, format: .m4aAac)

        let m4aURL = directory.appendingPathComponent("upload.m4a")
        try data.write(to: m4aURL)
        let decoded = try AVAudioFile(forReading: m4aURL)
        XCTAssertEqual(decoded.fileFormat.sampleRate, 16_000)
        XCTAssertEqual(decoded.fileFormat.channelCount, 1)
        XCTAssertEqual(decoded.fileFormat.streamDescription.pointee.mFormatID, kAudioFormatMPEG4AAC)
        XCTAssertEqual(Double(decoded.length), 16_000, accuracy: 2_048)
    }

    func testUnreadableCaptureFailsWithTheEncodingMessage() async {
        let missing = FileManager.default.temporaryDirectory.appendingPathComponent("\(UUID().uuidString).wav")
        do {
            _ = try await M4AAudioUploadEncoder().encode(wavPath: missing.path, format: .m4aAac)
            XCTFail("expected an encoding failure")
        } catch let EntrevoixError.Failed(message, logMessage) {
            XCTAssertEqual(message, .sttAudioEncodingFailed)
            XCTAssertNotNil(logMessage)
        } catch {
            XCTFail("unexpected error \(error)")
        }
    }

    func testWavIsNotAnEncoderFormat() async {
        do {
            _ = try await M4AAudioUploadEncoder().encode(wavPath: "/dev/null", format: .wav)
            XCTFail("expected an encoding failure")
        } catch let EntrevoixError.Failed(message, _) {
            XCTAssertEqual(message, .sttAudioEncodingFailed)
        } catch {
            XCTFail("unexpected error \(error)")
        }
    }

    private func writeTone(to url: URL, seconds: Double) throws {
        let settings: [String: Any] = [
            AVFormatIDKey: kAudioFormatLinearPCM,
            AVSampleRateKey: 16_000,
            AVNumberOfChannelsKey: 1,
            AVLinearPCMBitDepthKey: 16,
            AVLinearPCMIsFloatKey: false
        ]
        let file = try AVAudioFile(forWriting: url, settings: settings, commonFormat: .pcmFormatFloat32, interleaved: false)
        let frames = AVAudioFrameCount(16_000 * seconds)
        let buffer = try XCTUnwrap(AVAudioPCMBuffer(pcmFormat: file.processingFormat, frameCapacity: frames))
        buffer.frameLength = frames
        let samples = try XCTUnwrap(buffer.floatChannelData?[0])
        for index in 0..<Int(frames) {
            samples[index] = 0.3 * sin(2 * .pi * 440 * Float(index) / 16_000)
        }
        try file.write(from: buffer)
    }
}
