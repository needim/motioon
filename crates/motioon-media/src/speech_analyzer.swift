// Transcribes a sound file with SpeechAnalyzer (macOS 26 and later), which hears more than
// SFSpeechRecognizer: a whole dialogue in one pass, fillers ("um"), better word times. It is
// a Swift-only API, so motioon runs this as a small program (see `speech_analyzer.rs`).
//
//   motioon-speech <file> <locale or ""> [hint...]
//
// Prints {"language": "en-US", "words": [{"text", "start", "duration", "confidence"}]} as
// JSON. Exit status 3: SpeechAnalyzer cannot do this language here (use the older
// recognizer); 1: another error, on stderr.

import AVFoundation
import Foundation
import Speech

struct Word: Encodable {
    let text: String
    let start: Double
    let duration: Double
    let confidence: Double
}

struct Transcript: Encodable {
    let language: String
    let words: [Word]
}

struct Unsupported: Error {}

@main
struct Main {
    static func main() async {
        let args = CommandLine.arguments
        guard args.count >= 3 else {
            FileHandle.standardError.write("usage: motioon-speech <file> <locale> [hint...]\n".data(using: .utf8)!)
            exit(1)
        }
        let wanted = args[2].isEmpty ? Locale.current : Locale(identifier: args[2])
        do {
            let transcript = try await transcribe(URL(fileURLWithPath: args[1]), wanted, Array(args.dropFirst(3)))
            FileHandle.standardOutput.write(try JSONEncoder().encode(transcript))
        } catch is Unsupported {
            exit(3)
        } catch {
            FileHandle.standardError.write("\(error.localizedDescription)\n".data(using: .utf8)!)
            exit(1)
        }
    }

    static func transcribe(_ url: URL, _ wanted: Locale, _ hints: [String]) async throws -> Transcript {
        guard SpeechTranscriber.isAvailable,
              let locale = await SpeechTranscriber.supportedLocale(equivalentTo: wanted)
        else { throw Unsupported() }
        let transcriber = SpeechTranscriber(
            locale: locale,
            transcriptionOptions: [],
            reportingOptions: [],
            attributeOptions: [.audioTimeRange, .transcriptionConfidence]
        )
        // The language's model, downloaded the first time.
        if let request = try await AssetInventory.assetInstallationRequest(supporting: [transcriber]) {
            try await request.downloadAndInstall()
        }
        let file = try AVAudioFile(forReading: url)
        let analyzer = SpeechAnalyzer(modules: [transcriber])
        if !hints.isEmpty {
            let context = AnalysisContext()
            context.contextualStrings[.general] = hints
            try await analyzer.setContext(context)
        }
        let collect = Task { () -> [Word] in
            var words: [Word] = []
            for try await result in transcriber.results {
                for run in result.text.runs {
                    guard let range = run.audioTimeRange else { continue }
                    let text = String(result.text[run.range].characters)
                        .trimmingCharacters(in: .whitespacesAndNewlines)
                    if text.isEmpty { continue }
                    words.append(Word(
                        text: text,
                        start: range.start.seconds,
                        duration: range.duration.seconds,
                        confidence: run.transcriptionConfidence ?? 1
                    ))
                }
            }
            return words
        }
        if let end = try await analyzer.analyzeSequence(from: file) {
            try await analyzer.finalizeAndFinish(through: end)
        } else {
            await analyzer.cancelAndFinishNow()
        }
        return Transcript(language: locale.identifier(.bcp47), words: try await collect.value)
    }
}
