// swift-tools-version: 6.2
import PackageDescription

let package = Package(
    name: "Prism",
    platforms: [.macOS(.v26)],
    products: [.executable(name: "PrismDev", targets: ["PrismDev"]), .library(name: "PrismApp", targets: ["PrismApp"])],
    dependencies: [.package(url: "https://github.com/sparkle-project/Sparkle", from: "2.8.0")],
    targets: [
        .target(name: "PrismRuntime"),
        .target(name: "PrismText", dependencies: ["PrismRuntime"]),
        .target(name: "PrismChat", dependencies: ["PrismRuntime", "PrismText"], linkerSettings: [.linkedLibrary("sqlite3")]),
        .target(name: "PrismVoice", dependencies: ["PrismRuntime"]),
        .target(name: "PrismComputer", dependencies: ["PrismRuntime", "PrismUI"]),
        .target(name: "PrismUI", dependencies: ["PrismText"], resources: [.embedInCode("Resources/themes.json")]),
        .target(name: "PrismGeneratedUI", dependencies: ["PrismRuntime", "PrismText", "PrismUI"]),
        .target(name: "PrismTranscript", dependencies: ["PrismText", "PrismUI"]),
        .target(
            name: "PrismApp",
            dependencies: [
                "PrismRuntime", "PrismText", "PrismChat", "PrismVoice", "PrismComputer", "PrismUI", "PrismGeneratedUI",
                "PrismTranscript", .product(name: "Sparkle", package: "Sparkle"),
            ]),
        // Xcode takes a product with the name of the app in place of the app.
        .executableTarget(
            name: "PrismDev", dependencies: ["PrismApp"],
            linkerSettings: [.unsafeFlags(["-Xlinker", "-rpath", "-Xlinker", "@executable_path/../Frameworks"])]),
        .executableTarget(name: "PrismBench", dependencies: ["PrismRuntime", "PrismText", "PrismTranscript", "PrismUI", "PrismGeneratedUI"]),
        .testTarget(name: "PrismRuntimeTests", dependencies: ["PrismRuntime"]),
        .testTarget(name: "PrismTextTests", dependencies: ["PrismText"]),
        .testTarget(name: "PrismChatTests", dependencies: ["PrismChat"]),
        .testTarget(name: "PrismGeneratedUITests", dependencies: ["PrismGeneratedUI", "PrismRuntime", "PrismUI"]),
        .testTarget(name: "PrismTranscriptTests", dependencies: ["PrismTranscript", "PrismRuntime", "PrismUI"]),
        .testTarget(name: "PrismVoiceTests", dependencies: ["PrismVoice"]),
        .testTarget(name: "PrismComputerTests", dependencies: ["PrismComputer"]),
        .testTarget(name: "PrismAppTests", dependencies: ["PrismApp"]),
    ],
    swiftLanguageModes: [.v6]
)
