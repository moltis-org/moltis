struct GuestInput: Codable {
    enum Operation: String, Codable { case hello, screenshot, frame, click, key, type }
    let op: Operation
    let x: Double?
    let y: Double?
    let key: String?
    let modifiers: [String]?
    let text: String?
    var width: Int?
    var quality: Int?

    static var preview: Self {
        Self(op: .frame, x: nil, y: nil, key: nil, modifiers: nil, text: nil, width: 960, quality: 70)
    }
}
