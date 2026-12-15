// swift-tools-version: 6.2

import PackageDescription

// Set by the release workflow; empty until the first release.
let releaseURL = "https://github.com/entrevoix-app/entrevoix-core/releases/download/v0.2.0/EntrevoixCoreFFI.xcframework.zip"
let releaseChecksum = "63ae083a7a37a72d41689fee3722c54d6f64bd444402c575d854e49f55c1d9f8"

// ENTREVOIX_CORE_LOCAL=1 uses the framework built by scripts/build-xcframework.sh.
let binary: Target =
    releaseURL.isEmpty || Context.environment["ENTREVOIX_CORE_LOCAL"] == "1"
    ? .binaryTarget(name: "EntrevoixCoreFFI", path: "target/apple/EntrevoixCoreFFI.xcframework")
    : .binaryTarget(name: "EntrevoixCoreFFI", url: releaseURL, checksum: releaseChecksum)

let package = Package(
    name: "entrevoix-core",
    platforms: [.macOS(.v26)],
    products: [
        .library(name: "EntrevoixFFI", targets: ["EntrevoixFFI"]),
        .library(name: "EntrevoixKit", targets: ["EntrevoixKit"]),
        .library(name: "EntrevoixAppleKit", targets: ["EntrevoixAppleKit"]),
    ],
    targets: [
        binary,
        .target(
            name: "EntrevoixFFI",
            dependencies: ["EntrevoixCoreFFI"],
            path: "apple/Sources/EntrevoixFFI",
            linkerSettings: [.linkedFramework("Security"), .linkedFramework("CoreFoundation")]
        ),
        .target(name: "EntrevoixKit", dependencies: ["EntrevoixFFI"], path: "apple/Sources/EntrevoixKit"),
        .target(
            name: "EntrevoixAppleKit",
            dependencies: ["EntrevoixKit", "EntrevoixFFI"],
            path: "apple/Sources/EntrevoixAppleKit"
        ),
        .testTarget(
            name: "EntrevoixKitTests",
            dependencies: ["EntrevoixKit", "EntrevoixFFI"],
            path: "apple/Tests/EntrevoixKitTests"
        ),
        .testTarget(
            name: "EntrevoixAppleKitTests",
            dependencies: ["EntrevoixKit", "EntrevoixAppleKit", "EntrevoixFFI"],
            path: "apple/Tests/EntrevoixAppleKitTests"
        ),
    ]
)
