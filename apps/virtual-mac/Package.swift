// swift-tools-version: 5.9
import PackageDescription

let package = Package(
    name: "MoltisVirtualMac",
    platforms: [.macOS(.v14)],
    products: [.executable(name: "moltis-virtual-mac", targets: ["VirtualMac"])],
    dependencies: [.package(path: "../guest-capacity")],
    targets: [.executableTarget(name: "VirtualMac",
        dependencies: [.product(name: "GuestCapacity", package: "guest-capacity")],
        path: ".", exclude: ["Smoke", "Tests", "README.md", "helper.entitlements", "test_boot.py", "test_supervisor.py"]),
        .testTarget(name: "ToolTests", dependencies: ["VirtualMac"], path: "Tests")]
)
