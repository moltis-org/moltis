// swift-tools-version: 5.9
import PackageDescription

let package = Package(
    name: "GuestCapacity",
    platforms: [.macOS(.v13)],
    products: [.library(name: "GuestCapacity", targets: ["GuestCapacity"])],
    targets: [
        .target(name: "GuestCapacity"),
        .testTarget(name: "GuestCapacityTests", dependencies: ["GuestCapacity"])
    ]
)
