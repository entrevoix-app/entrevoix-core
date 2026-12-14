# entrevoix-core

Portable Rust core for Entrevoix (voice dictation). Native shells (SwiftUI/AppKit, WinUI 3, Jetpack Compose, GTK4) sit on top through UniFFI.

## Crates

| Crate | Role |
|---|---|
| `entrevoix-protocol` | Wire types shared with `entrevoix-backend` (audio formats, limits, error vocabulary, request/response bodies). No I/O. |
| `entrevoix-core` | Domain + application layer: versioned preferences, dictation state machine, cleanup workflows, provider catalog, sync journal, port traits. No I/O, no runtime. |
| `entrevoix-net` | HTTP adapters implementing core ports: transcription, OpenAI/Anthropic/Codex cleanup, model discovery, Codex OAuth (PKCE). |
| `entrevoix-audio` | WAV encoding and energy-based silence trimming. AAC/m4a encoding stays native, behind a port. |
| `entrevoix-ffi` | UniFFI exports and callback interfaces for the native shells. |

## Rules

- Port behaviour from the Swift sources, which are the reference: `../entrevoix-macos/Vendor/entrevoix-shared` (newer than `../entrevoix-shared`), plus `../entrevoix-macos/Sources/Entrevoix/Adapters/{Codex,Persistence}`.
- Preferences JSON already stored by users must decode unchanged. Golden fixtures in `crates/entrevoix-core/tests/fixtures` come from the Swift encoder, never written by hand. A stored `flac` upload format decodes as `wav`.
- Persist no audio, transcript, cleanup text or prompt outside what the user asked for; never log secrets or transcript text.
- Commits and pull requests carry no `Co-Authored-By:` trailer and no AI attribution.

## Checks

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```
