// swift-tools-version:5.3
import PackageDescription

let package = Package(
  name: "tauri-plugin-browser-view",
  platforms: [
    .macOS(.v10_13),
    .iOS(.v14),
  ],
  products: [
    .library(
      name: "tauri-plugin-browser-view",
      type: .static,
      targets: ["tauri-plugin-browser-view"])
  ],
  dependencies: [
    .package(name: "Tauri", path: "../.tauri/tauri-api")
  ],
  targets: [
    .target(
      name: "tauri-plugin-browser-view",
      dependencies: [
        .byName(name: "Tauri"),
        .target(name: "AdBanner"),
      ],
      path: "Sources"),
    .target(name: "AdBanner", path: "AdBanner"),
  ]
)
