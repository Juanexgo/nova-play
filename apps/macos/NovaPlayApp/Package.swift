// swift-tools-version: 6.0
import PackageDescription

let package = Package(
    name: "NovaPlayApp",
    platforms: [.macOS(.v14)],
    targets: [
        .executableTarget(
            name: "NovaPlayApp",
            path: "Sources/NovaPlayApp"
        ),
        .testTarget(name: "NovaPlayAppTests", dependencies: ["NovaPlayApp"])
    ]
)
