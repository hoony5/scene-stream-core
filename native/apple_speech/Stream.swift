import Foundation
import Speech
import AVFoundation

// FS-40: one explicitly bounded PCM16 LE utterance from stdin. No microphone ownership.
extension Transcribe {
    static func emit(_ value: [String: Any]) throws {
        let data = try JSONSerialization.data(withJSONObject: value)
        print(String(decoding: data, as: UTF8.self)); fflush(stdout)
    }
    static func stream(_ locale: Locale) async throws {
        let module = SpeechTranscriber(locale: locale, preset: .progressiveTranscription)
        let analyzer = SpeechAnalyzer(modules: [module], options: .init(priority: .userInitiated, modelRetention: .whileInUse))
        guard let format = AVAudioFormat(commonFormat: .pcmFormatInt16, sampleRate: 16000, channels: 1, interleaved: false) else { throw Failure.invalid }
        try await analyzer.prepareToAnalyze(in: format)
        let start = ContinuousClock.now
        func elapsed() -> Double {
            let d = start.duration(to: .now).components
            return Double(d.seconds)*1000 + Double(d.attoseconds)/1e15
        }
        try emit(["kind":"ready"])
        let (audio, continuation) = AsyncStream<AnalyzerInput>.makeStream(bufferingPolicy: .bufferingOldest(64))
        // Only the producer touches stdin and PCM buffers. Fail on overload, never silently drop audio.
        let producer = Task.detached { () throws -> Int in
            defer { continuation.finish() }
            var samples = 0
            while !Task.isCancelled {
                let data = FileHandle.standardInput.readData(ofLength: 640)
                if data.isEmpty { break }
                guard data.count.isMultiple(of: 2), data.count <= 640 else { throw Failure.invalid }
                let count = data.count / 2
                samples += count
                guard samples <= 160000, let buffer = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: AVAudioFrameCount(count)), let dest = buffer.int16ChannelData?[0] else { throw Failure.invalid }
                buffer.frameLength = AVAudioFrameCount(count)
                _ = data.withUnsafeBytes { memcpy(dest, $0.baseAddress!, data.count) }
                switch continuation.yield(AnalyzerInput(buffer: buffer)) {
                case .enqueued: break
                case .dropped, .terminated: throw Failure.invalid
                @unknown default: throw Failure.invalid
                }
            }
            guard samples > 0, !Task.isCancelled else { throw Failure.invalid }
            return samples
        }
        let collect = Task {
            var finalized = ""
            var last = ""
            var pending = false
            for try await result in module.results {
                let phrase = String(result.text.characters)
                if result.isFinal { finalized += phrase; pending = false } else { pending = true }
                let text = (finalized + (result.isFinal ? "" : phrase)).trimmingCharacters(in: .whitespacesAndNewlines)
                guard text.utf8.count <= 4096, !text.unicodeScalars.contains(where: { CharacterSet.controlCharacters.contains($0) }) else { throw Failure.invalid }
                if text != last {
                    try emit(["kind":"partial", "text":text, "ms":elapsed()])
                    last = text
                }
            }
            guard !pending else { throw Failure.invalid }
            return finalized.trimmingCharacters(in: .whitespacesAndNewlines)
        }
        do {
            _ = try await analyzer.analyzeSequence(audio)
            let samples = try await producer.value
            try await analyzer.finalizeAndFinishThroughEndOfInput()
            let text = try await collect.value
            guard !text.isEmpty else { throw Failure.invalid }
            try emit(["kind":"final", "text":text, "ms":elapsed(), "samples":samples])
        } catch {
            producer.cancel(); collect.cancel(); await analyzer.cancelAndFinishNow(); throw error
        }
    }
}
