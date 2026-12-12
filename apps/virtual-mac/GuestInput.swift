struct GuestInput: Codable {
    enum Operation: String, Codable { case hello, screenshot, click, key, type }
    let op: Operation
    let x: Double?
    let y: Double?
    let key: String?
    let modifiers: [String]?
    let text: String?
}
