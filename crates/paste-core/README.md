# Paste3000 shared core

Stage 1: existing clipboard content classification, conservative redundant HTML
detection, CSS colour sanitization, sensitive-text detection, serialized kind
enums. This crate has no Tauri, UI, model, network or async runtime dependency
in its default build. The existing Tauri app uses the same code and opts into
the optional SQLite type derives. No SQLite schema or persisted enum values
are changed. The absolute path detector retains the existing filesystem
existence check; further service extraction will provide explicit platform
and storage interfaces rather than duplicate logic.

The original unit tests move with their code; independent contract tests
exercise public types, privacy, and classification. Integration tests remain
in the app. Run standalone in a disposable guest, then the existing app
tests and installer smoke. Do not claim full native feature parity yet.
