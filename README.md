# entrevoix-core

Rust core shared by the Entrevoix apps on macOS, iOS, Windows, Android and Linux. See `AGENTS.md` for the crate layout and rules.

## Releasing

1. On `main`, set `version` under `[workspace.package]` in `Cargo.toml` to the new version and merge that change.
2. Run the **Release** workflow from `main` (Actions > Release > Run workflow) with that version, without the leading `v` (for example `0.1.0`).

The workflow refuses a version that differs from `Cargo.toml` or a tag that already exists. It runs the tests, builds `EntrevoixCoreFFI.xcframework` and checks that the committed Swift bindings are current. It then pins `releaseURL` and `releaseChecksum` in `Package.swift`, commits `chore(release): v<version>` to `main` and tags `v<version>`. It publishes the zipped xcframework as a GitHub release and builds a scratch SwiftPM package that depends on the release with `exact:`.

Apps depend on it with `.package(url: "https://github.com/entrevoix-app/entrevoix-core.git", exact: "<version>")`. To work against a local checkout, run `scripts/build-xcframework.sh` in it, then `swift package edit entrevoix-core --path ../entrevoix-core` in the app, and set `ENTREVOIX_CORE_LOCAL=1`.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT) at your option.
