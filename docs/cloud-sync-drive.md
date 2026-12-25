# Google Drive and Baidu Netdisk snapshot transports

This release adds a manual, bounded Google Drive adapter to the existing encrypted
snapshot transport. It does not register a third-party app, sign in to a user's
account, obtain or refresh tokens, or activate automatic cloud transfer. To use
it after it is wired into the reviewed native command, a user needs their own
registered OAuth client and a current, explicitly authorized
`https://www.googleapis.com/auth/drive.appdata` access token. Do not use another
application's credentials or broader Drive scope. Enter credentials only in
the app's approved one-shot credential field, not logs/chat/config files.
The adapter cannot independently verify the scope or client that issued a
manually supplied bearer token; its own requests are restricted to the hidden
application data space. A token issued to a different registered client cannot
access the same hidden app data. No token or refresh token is persisted.

- The native adapter accepts only a canonical UUID snapshot ID, not URLs, Drive
  file IDs, or paths. It creates a new encrypted object in `appDataFolder` with
  a fixed MIME type and private application marker.
- The exact-name lookup is restricted to the app-data space, marker and
  immutable name. Download accepts the file ID only from that lookup; rejects
  ambiguous or paginated results, objects outside the space, missing marker,
  invalid metadata and objects exceeding the envelope limit.
- No update, overwrite, delete, broad listing, arbitrary provider path, retries,
  or background network activity. Drive permits duplicate names; the preflight
  absence check and create operation are not atomic across devices. After
  creating, the adapter repeats the exact lookup and requires one complete,
  unambiguous result with the newly returned file ID and expected size.
  Incomplete searches, duplicate/paginated results, missing objects and
  mismatched IDs are conflicts/uncertain outcomes; do not retry automatically,
  and never delete either remote object. A competing create may occur after
  this check, so future imports still reject ambiguous results. The lookup's
  `'appDataFolder' in parents` syntax is explicitly documented in the Drive
  search guide linked below; live authorization and provider behavior remain
  unverified. Syntax/metadata checks are not decryption; authentication and
  import review are enforced by the shared snapshot core.
- The only Google endpoints are `www.googleapis.com` official Drive v3 file
  and upload resources, used by the shared HTTPS/no-proxy/no-redirect client.
  The Authorization header is marked sensitive, and failures do not include
  the response body or access token. The UI must never persist the credential.

Official references:
- [Application-specific data](https://developers.google.com/workspace/drive/api/guides/appdata)
- [Multipart uploads](https://developers.google.com/workspace/drive/api/guides/manage-uploads)
- [Drive file searches](https://developers.google.com/workspace/drive/api/guides/search-files)
- [Native app OAuth](https://developers.google.com/identity/protocols/oauth2/native-app)

## Baidu Netdisk (not connected; path planning only)

Baidu's official, Apache-2.0 [Go SDK](https://github.com/baidu-netdisk/baidu-drive-sdk-go)
documents developer-registered app credentials, directory-scoped OAuth with
registered loopback redirect, explicit user authorization and returned authorized
paths, and a three-step upload (precreate, block upload, create) with provider
required MD5 checks. Download is metadata to provider-issued temporary download
link; neither blindly forwarding credentials to a dynamic URL nor allowing
unvalidated redirects is acceptable. Its documented API injects the access
token into query parameters; the existing client must not be used until its
logging and intermediary behavior are verified to redact credentials.

The current foundation validates only the conservative intended
`/apps/<registered app folder>/<immutable UUID snapshot>.paste3000sync` path.
A well-formed path is **not** a verified authorization grant. Before live
support, implement directory authorization with the app's own registered
client (not a shared client secret in source), strictly match the actually
returned paths, use user-consented secure credentials, accidental overwrite
protection, response and length limits, explicit allowlisting/validation for
provider-issued download links, and secure query-token handling. No network
or OAuth implementation is provided for Baidu in this release, and it must
not be shown as connected or selectable for transfer. Chinese/custom app-folder
names outside the conservative segment policy need explicit validation review.

Only synthetic request planning and response fixtures are included. There has
been no contact with either user's actual cloud account. Rust test execution
requires the integrated native toolchain/CI; successful source review is not
live provider verification.
