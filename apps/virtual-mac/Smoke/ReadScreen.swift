// Recognize only the PNG returned by the guest. No host screen access.
import Foundation
import Vision

struct Label: Encodable {
    let text: String
    let x: Double
    let y: Double
}

let data = FileHandle.standardInput.readDataToEndOfFile()
let request = VNRecognizeTextRequest()
request.usesLanguageCorrection = false
try VNImageRequestHandler(data: data).perform([request])
let labels = (request.results ?? []).compactMap { observation -> Label? in
    guard let text = observation.topCandidates(1).first?.string else { return nil }
    let box = observation.boundingBox
    return Label(text: text, x: box.midX, y: 1 - box.midY)
}
FileHandle.standardOutput.write(try JSONEncoder().encode(labels))
