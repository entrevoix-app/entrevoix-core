import AudioToolbox
import AVFAudio
import EntrevoixFFI
import Foundation

/// Encodes a WAV capture as 16 kHz mono AAC in an m4a container for upload. Ported from the
/// vendored `OpenAITranscriptionService` `PreparedAudioUpload.transcode`; FLAC was removed.
public final class M4AAudioUploadEncoder: AudioUploadEncoder {
    public init() {}

    public func encode(wavPath: String, format: AudioUploadFormat) async throws -> Data {
        guard format == .m4aAac else { throw Self.failure }
        let destinationURL = FileManager.default.temporaryDirectory
            .appendingPathComponent("Entrevoix", isDirectory: true)
            .appendingPathComponent(UUID().uuidString)
            .appendingPathExtension("m4a")
        defer { try? FileManager.default.removeItem(at: destinationURL) }
        do {
            try FileManager.default.createDirectory(
                at: destinationURL.deletingLastPathComponent(),
                withIntermediateDirectories: true
            )
            try Self.transcode(from: URL(fileURLWithPath: wavPath), to: destinationURL)
            return try Data(contentsOf: destinationURL)
        } catch {
            throw Self.failure
        }
    }

    private static let failure = EntrevoixError.Failed(
        message: .sttAudioEncodingFailed,
        logMessage: "The audio could not be encoded for upload."
    )

    private static func transcode(from sourceURL: URL, to destinationURL: URL) throws {
        let input = try AVAudioFile(forReading: sourceURL)
        let output = try AVAudioFile(
            forWriting: destinationURL,
            settings: [
                AVAudioFileTypeKey: kAudioFileM4AType,
                AVFormatIDKey: kAudioFormatMPEG4AAC,
                AVSampleRateKey: 16_000,
                AVNumberOfChannelsKey: 1,
                AVEncoderBitRateKey: 32_000
            ],
            commonFormat: .pcmFormatFloat32,
            interleaved: false
        )
        let capacity: AVAudioFrameCount = 8_192
        guard let buffer = AVAudioPCMBuffer(pcmFormat: input.processingFormat, frameCapacity: capacity) else {
            throw failure
        }
        while input.framePosition < input.length {
            buffer.frameLength = 0
            let frameCount = AVAudioFrameCount(min(
                AVAudioFramePosition(capacity),
                input.length - input.framePosition
            ))
            try input.read(into: buffer, frameCount: frameCount)
            guard buffer.frameLength > 0 else { throw failure }
            try output.write(from: buffer)
        }
        output.close()
    }
}
