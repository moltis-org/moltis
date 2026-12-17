// swift-tools-version: 5.9
import PackageDescription

let package = Package(
    name: "MoltisVirtualMac",
    platforms: [.macOS(.v14)],
    products: [.library(name: "MachineHost", targets: ["MachineHost"]),
               .executable(name: "moltis-virtual-mac", targets: ["VirtualMac"])],
    dependencies: [.package(path: "../guest-capacity")],
    targets: [.target(name: "MachineHost",
        dependencies: [.product(name: "GuestCapacity", package: "guest-capacity")],
        path: ".", exclude: ["CLI", "Smoke", "Tests", "README.md", "helper.entitlements", "test_boot.py", "test_supervisor.py"]),
        .executableTarget(name: "VirtualMac", dependencies: ["MachineHost"], path: "CLI"),
        .testTarget(name: "ToolTests", dependencies: ["MachineHost"], path: "Tests")]
)
