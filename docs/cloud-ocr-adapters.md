# Official cloud OCR adapters

Manual request only; no cloud calls have been made during development. This module does not implement plugin settings, consent UI, secret storage, clipboard capture, provider entitlement checks, or history persistence. Wire it behind the app's per-request native approval; include provider, exact destination host, current selected PNG and explicit notice of provider billing/data handling. Never dispatch from capture, background, MCP, or a provider fallback. Re-check source, exclusions, image digest, plugin installation and selected provider immediately before the invocation and before returning or storing recognition. For mutable file preview cards, keep local-only until the app introduces a separate reviewed immutable snapshot handoff.

## Supported protocol adapters

| Provider | Operation | Credential required for each request |
|---|---|---|
| Baidu OCR | high-accuracy with location, `POST /rest/2.0/ocr/v1/accurate` | A pre-issued access token |
| Tencent OCR | GeneralAccurateOCR, API 2018-11-19, TC3-HMAC-SHA256 | SecretId, SecretKey, optional STS session token |
| Alibaba OCR | RecognizeGeneral, 2021-07-07, ACS3-HMAC-SHA256, binary body | AccessKey ID/secret, optional STS security token |
| Google Vision | DOCUMENT_TEXT_DETECTION | OAuth access token and user billing project ID |
| Azure AI Vision | synchronous Read, 2024-02-01 | Cognitive Services Azure resource **name** and subscription key |

Use scoped/short-lived credentials, not broad account/root keys. User must have enabled the vendor service and billing project directly with its official console. This app does not provision credentials or perform automatic account login. No cloud token is intentionally saved; native IPC deserialization, HTTP and OS memory can contain transient copies, so this is not a guarantee of memory erasure. Baidu's official API requires the token in the query; request URLs, raw error bodies and credentials must never be logged. Disable verbose network logging. Construct Azure host only from a validated resource label and fixed vendor suffix; custom API endpoints are not accepted. Alibaba uses the official Hangzhou public endpoint. All calls enforce HTTPS, TLS certificate verification, no system proxy/redirects/retries, a bounded response, a single image and per-provider conservative input caps. No image URL is sent.

## Integration

`mod cloud;` in `ocr.rs`; add direct `ring = "0.17"` to manifest and root crate dependency list in Cargo.lock (ring 0.17.14 is already resolved in existing lock). `CloudProvider` and `CloudCredentials` deserialize camelCase (credentials tagged with `type`, e.g. `{"type":"baiduAccessToken","token":"…"}`); no Debug or Serialize. Call `destination(provider,&credentials)` before showing native consent, prepare on a blocking worker via `prepare(provider,credentials,verified_png)`, then call `send(prepared)` only once after checking current approval and eligibility. It yields the existing Recognition struct containing text and bounded pixel geometry. Keep the credential UI clear after each call, including errors and cancellation. Never read a real clipboard or call cloud endpoints in tests.

Only general OCR parsing is provided. Azure Document Intelligence layout/table, Google Document AI, PaddleOCR-VL specialized document parsing, vendor-specific table/receipt/handwriting modes, region overrides, retry/re-authorize flow, and validated live account compatibility remain separate follow-up work. No exact original document layout recreation is promised; coordinates from resized/rotated provider images are rejected if dimensions mismatch. Tensor inference quality may vary.

## Official reference links

- Baidu: https://ai.baidu.com/ai-doc/OCR/tk3h7y2aq
- Tencent: https://cloud.tencent.com/document/api/866/34937 and https://cloud.tencent.com/document/product/239/30598
- Alibaba: https://help.aliyun.com/zh/ocr/developer-reference/api-ocr-api-2021-07-07-recognizegeneral and https://help.aliyun.com/en/sdk/product-overview/v3-request-structure-and-signature
- Google: https://docs.cloud.google.com/vision/docs/ocr and https://docs.cloud.google.com/vision/docs/request
- Azure: https://learn.microsoft.com/en-us/azure/ai-services/computer-vision/how-to/call-analyze-image-40 and https://learn.microsoft.com/en-us/azure/ai-services/computer-vision/concept-ocr
