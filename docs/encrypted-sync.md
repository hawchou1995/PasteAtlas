# Encrypted sync v1

This is an explicit, one-shot, append-only encrypted text snapshot transport, disabled in the background. It is not a full-history replication engine or a signed update mechanism.

## Scope and privacy

- The Preferences sync dialog requires an explicit group and reviewed text selection before export. The native command re-reads current rows and rejects changes, hidden groups, known sensitive sources, recognized secrets, and rich content. At most eight plain-text items, 512 UTF-8 bytes each; no images, OCR, attachments, files, note metadata, source IDs, settings, API keys or browser session credentials.
- Each native transfer prompts for the exact reviewed texts and destination. The passphrase is separate from a provider credential (12–128 UTF-8 bytes, prefer a randomly generated long passphrase), and repeated for uploads; no passphrase or provider credentials are persisted to settings. Encryption/decryption belongs to a blocking worker, only on request; no client or timer at application startup.
- Envelope: ASCII magic PASTE3000SYNC1, 16-byte random salt, 24-byte random nonce, authenticated XChaCha20-Poly1305 ciphertext. Argon2id v19 uses 64 MiB, 3 iterations, parallelism 1; header authenticated as associated data. Limit is 64 KiB including header and tag. Plain, unsupported, tampered, oversized and wrong-passphrase snapshots fail closed.
- Restore decrypts locally, displays the exact texts and requires a separate native approval before appending to the user's selected visible group (or ungrouped). Deduplication and append run in a single transaction; duplicate rows are skipped unchanged including timestamps, counters, notes and flags. No overwrite, deletion, remote merge or OS clipboard change. Decrypted text is reviewed in the native confirmation; the frontend receives only counts and approval state.
- Secret detection is conservative, not a guarantee; do not select confidential work material, credentials or any information you must not transfer. Network services see ciphertext plus ordinary request metadata, never a decryption key.

## Transport capabilities

**Local encrypted file**: choose the destination with the native file dialog; new .paste3000sync file only, no overwrite. You can transfer this file with your existing approved cloud storage client. Restore only reads a regular, explicitly selected file of that extension. On the destination device, enter the same passphrase to review and append.

**WebDAV**: one-shot HTTPS only, dedicated app credential entered each time. Use a pre-existing folder and a unique object name paste3000-<UUID>.paste3000sync. The UI can append a new random filename to a valid folder URL. Upload uses PUT with If-None-Match: * and accepts only explicit new-object status 201. Download GET only. A standards-compliant server must honor the conditional header; don't reuse an existing path. No directory listing, DELETE, redirect, automatic retry, system proxy or browser authentication. Connect timeout 10 seconds; overall request timeout 30 seconds, response at most 64 KiB. Valid certificate required; never disable certificate verification. Private WebDAV deployments may require their own trusted certificate setup.

**AWS S3**: use an operation-specific, short-lived (maximum 15 minutes) presigned HTTPS object URL on official AWS S3 endpoints. The upload URL must sign the conditional creation header; download requires its own URL. The app does not issue URLs, store credentials, accept S3-compatible arbitrary endpoints, or retry automatically.

**Google Drive**: use a separately registered application-specific OAuth client and an explicit short-lived `drive.appdata` authorization. Same app and UUID on both devices. The direct transport is limited to appDataFolder and marked encrypted snapshots; login, refresh and automatic authorization are not implemented. Drive names are not atomically unique across devices; conflicting listings fail closed and the app never deletes remote files. See [provider details](cloud-sync-drive.md).

**Baidu Netdisk**: direct authorization and transport are not implemented; the disabled option accurately indicates that. For now transfer the encrypted snapshot with an approved official cloud client. A later official registered application flow must verify the authorized app directory and avoid credential leakage in URLs/logs; no undocumented browser session endpoints.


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
