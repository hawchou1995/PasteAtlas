# Encrypted sync v1

This is an explicit, one-shot, append-only encrypted text snapshot transport, disabled in the background. It is not a full-history replication engine or a signed update mechanism.

## Scope and privacy

- The Preferences sync dialog requires an explicit group and reviewed text selection before export. The native command re-reads current rows and rejects changes, hidden groups, known sensitive sources, recognized secrets, and rich content. At most eight plain-text items, 512 UTF-8 bytes each; no images, OCR, attachments, files, note metadata, source IDs, settings, API keys or browser session credentials.
- Each native transfer prompts for the exact reviewed texts and destination. The passphrase is separate from a provider credential (12–128 UTF-8 bytes, prefer a randomly generated long passphrase); no passphrase or provider credentials are persisted to settings. Encryption/decryption belongs to a blocking worker, only on request; no client or timer at application startup.
- Envelope: ASCII magic PASTE3000SYNC1, 16-byte random salt, 24-byte random nonce, authenticated XChaCha20-Poly1305 ciphertext. Argon2id v19 uses 64 MiB, 3 iterations, parallelism 1; header authenticated as associated data. Limit is 64 KiB including header and tag. Plain, unsupported, tampered, oversized and wrong-passphrase snapshots fail closed.
- Restore decrypts locally, displays the exact texts and requires a separate native approval before appending to the user's selected visible group (or ungrouped). Deduplication and append run in a single transaction; duplicate rows are skipped unchanged including timestamps, counters, notes and flags. No overwrite, deletion, remote merge or OS clipboard change. The preview can be cleared and is not persisted.
- Secret detection is conservative, not a guarantee; do not select confidential work material, credentials or any information you must not transfer. Network services see ciphertext plus ordinary request metadata, never a decryption key.

## Transport capabilities

**Local encrypted file**: choose the destination with the native file dialog; new .paste3000sync file only, no overwrite. You can transfer this file with your existing approved cloud storage client. Restore only reads a regular, explicitly selected file of that extension. On the destination device, enter the same passphrase to review and append.

**WebDAV**: one-shot HTTPS only, dedicated app credential entered each time. Use a pre-existing folder and a unique object name paste3000-<UUID>.paste3000sync. The UI can append a new random filename to a valid folder URL. Upload uses PUT with If-None-Match: * and accepts only explicit new-object status 201. Download GET only. A standards-compliant server must honor the conditional header; don't reuse an existing path. No directory listing, DELETE, redirect, automatic retry, system proxy or browser authentication. Connect timeout 10 seconds; overall request timeout 30 seconds, response at most 64 KiB. Valid certificate required; never disable certificate verification. Private WebDAV deployments may require their own trusted certificate setup.

**S3 / Google Drive / Baidu Netdisk**: the same ciphertext can be transferred manually via approved clients. Direct adapters, when present in this branch, have separate capability and authorization requirements. Do not claim live account support from unit tests: S3 requires scope-limited object credentials or operation-specific signed URLs; new writes must be conditional. Google Drive must have an app-specific approved scope and an independently registered OAuth desktop client; never reuse an existing browser session or broader drive-wide token. Baidu requires the registered application and official authorized app folder, and must not use undocumented browser session endpoints.

## References, not copied code

- [WebDAV RFC 4918](https://www.rfc-editor.org/rfc/rfc4918)
- [Amazon S3 conditional writes](https://docs.aws.amazon.com/AmazonS3/latest/userguide/conditional-writes.html)
- [Google Drive application data folder](https://developers.google.com/workspace/drive/api/guides/appdata)
- [Google native OAuth authorization](https://developers.google.com/identity/protocols/oauth2/native-app)
- [Baidu Netdisk official SDK](https://github.com/baidu-netdisk/baidu-drive-sdk-go)
- [ScriptCat cloud sync](https://github.com/scriptscat/scriptcat): GPLv3; design reference only, no code imported. Its provider race/conflict discussion informed append-only behavior.
- [Tampermonkey help, sync](https://www.tampermonkey.net/faq.php?ext=gcal&q=Q105&version=5.3.6216): design reference only.

## Verification

Native unit tests cover encryption roundtrip, tampering, wrong passphrase, unique ciphertext, size/secret rejection, file no-overwrite, URL restrictions, synthetic conditional PUT request preparation (no actual network), atomic append/deduplication. No actual cloud accounts or production clipboard data are used. Before enabling a direct integration for actual accounts, test the provider's immutable-write semantics with synthetic data in a disposable guest and verify consent, expiry, conflict and cancellation.
