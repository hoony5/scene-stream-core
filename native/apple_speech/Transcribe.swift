import Foundation
import Speech
import AVFoundation

// Explicit file or PCM stdin only. No Siri, microphone ownership, command dispatch or network ASR.
@main struct Transcribe {
    static func main() async {
        do {
            let args = Array(CommandLine.arguments.dropFirst())
            guard (2...33).contains(args.count), ["ko", "en"].contains(args[0]) else { throw Failure.invalid }
            let requested = Locale(identifier: args[0] == "ko" ? "ko-KR" : "en-US")
            guard let locale = await SpeechTranscriber.supportedLocale(equivalentTo: requested), SpeechTranscriber.isAvailable else { throw Failure.unsupported }
            let probe = SpeechTranscriber(locale: locale, preset: .transcription)
            let status = await AssetInventory.status(forModules: [probe])
            if args[1] == "--status" { print(status); return }
            if args[1] == "--install" {
                if let request = try await AssetInventory.assetInstallationRequest(supporting: [probe]) { try await request.downloadAndInstall() }
                print(await AssetInventory.status(forModules: [probe])); return
            }
            guard status == .installed else { throw Failure.uninstalled }
            if args[1] == "--stream" {
                guard args.count == 2 else { throw Failure.invalid }
                try await stream(locale); return
            }
            for path in args.dropFirst() {
                let start = ContinuousClock.now
                let file = try AVAudioFile(forReading: URL(fileURLWithPath: path))
                guard file.length > 0, file.fileFormat.sampleRate == 16000, file.fileFormat.channelCount == 1, file.fileFormat.streamDescription.pointee.mFormatID == kAudioFormatLinearPCM, file.fileFormat.streamDescription.pointee.mBitsPerChannel == 16, file.length <= 960000 else { throw Failure.invalid }
                let module = SpeechTranscriber(locale: locale, preset: .transcription)
                let analyzer = SpeechAnalyzer(modules: [module], options: .init(priority: .userInitiated, modelRetention: .whileInUse))
                let collect = Task {
                    var result = ""
                    for try await part in module.results where part.isFinal {
                        result += String(part.text.characters)
                        guard result.utf8.count <= 4096 else { throw Failure.invalid }
                    }
                    return result.trimmingCharacters(in: .whitespacesAndNewlines)
                }
                do {
                    try await analyzer.start(inputAudioFile: file, finishAfterFile: true)
                    let text = try await collect.value
                    guard !text.isEmpty, !text.unicodeScalars.contains(where: { CharacterSet.controlCharacters.contains($0) }) else { throw Failure.invalid }
                    let d = start.duration(to: .now).components
                    let ms = Double(d.seconds)*1000 + Double(d.attoseconds)/1e15
                    let data = try JSONSerialization.data(withJSONObject: ["text": text, "ms": ms])
                    print(String(decoding: data, as: UTF8.self)); fflush(stdout)
                } catch {
                    collect.cancel(); await analyzer.cancelAndFinishNow(); throw error
                }
            }
        } catch { FileHandle.standardError.write(Data("\(error)\n".utf8)); exit(1) }
    }
    enum Failure: Error { case invalid, unsupported, uninstalled }
}
