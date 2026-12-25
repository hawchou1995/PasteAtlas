//! Optional loopback OCR engines, invoked only after an explicit native confirmation.
use super::{layout, safe_text, Recognition, Word, MAX_TEXT, MAX_WORDS, MAX_BYTES, MAX_PIXELS};
use crate::core::{AppError, Result};
use crate::settings::OcrProvider;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde_json::{json, Value};
use std::time::Duration;

const MAX_RESPONSE: usize = 2 * 1024 * 1024;
fn invalid() -> AppError {
    AppError::Clipboard("Local OCR provider returned an invalid or oversized result".into())
}

pub(super) fn endpoint(provider: OcrProvider, port: u16) -> Result<String> {
    let (default, route) = match provider {
        OcrProvider::Native | OcrProvider::PaddleV6 => return Err(invalid()),
        OcrProvider::PaddleX => (8080, "/ocr"),
        OcrProvider::UmiOcr => (1224, "/api/ocr"),
    };
    let port = if port == 0 { default } else { port };
    if port < 1024 {
        return Err(AppError::Clipboard("OCR provider port must be 1024–65535 or 0 (default)".into()));
    }
    Ok(format!("http://127.0.0.1:{port}{route}"))
}

fn coordinates(points: &Value) -> Result<[f32; 4]> {
    let points = points.as_array().filter(|p| p.len() == 4).ok_or_else(invalid)?;
    let mut min_x = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for point in points {
        let xy = point.as_array().filter(|p| p.len() == 2).ok_or_else(invalid)?;
        let x = xy[0].as_f64().ok_or_else(invalid)? as f32;
        let y = xy[1].as_f64().ok_or_else(invalid)? as f32;
        if !x.is_finite() || !y.is_finite() { return Err(invalid()); }
        min_x = min_x.min(x); max_x = max_x.max(x);
        min_y = min_y.min(y); max_y = max_y.max(y);
    }
    Ok([min_x, min_y, max_x, max_y])
}

fn word(text: &Value, rect: [f32; 4], w: u32, h: u32) -> Result<Word> {
    let text = text.as_str().filter(|text| !text.trim().is_empty()
        && text.len() <= MAX_TEXT && !text.chars().any(char::is_control))
        .ok_or_else(invalid)?;
    let [left, top, right, bottom] = rect;
    if rect.iter().any(|v| !v.is_finite()) || left < 0.0 || top < 0.0
        || right > w as f32 || bottom > h as f32 || right <= left || bottom <= top {
        return Err(invalid());
    }
    Ok(Word { text: text.to_owned(), x: left, y: top, width: right-left, height: bottom-top, tokens: Vec::new() })
}

fn parse(provider: OcrProvider, body: &[u8], w: u32, h: u32) -> Result<Recognition> {
    if body.len() > MAX_RESPONSE { return Err(invalid()); }
    let data: Value = serde_json::from_slice(body).map_err(|_| invalid())?;
    let mut words = Vec::new();
    match provider {
        OcrProvider::PaddleX => {
            if data["errorCode"].as_i64() != Some(0) { return Err(invalid()); }
            let pages = data.pointer("/result/ocrResults").and_then(Value::as_array)
                .filter(|p| p.len()==1).ok_or_else(invalid)?;
            let result = &pages[0]["prunedResult"];
            let texts = result["rec_texts"].as_array().filter(|v| v.len() <= MAX_WORDS).ok_or_else(invalid)?;
            let boxes = result["rec_polys"].as_array().filter(|v| v.len() == texts.len()).ok_or_else(invalid)?;
            for (text, points) in texts.iter().zip(boxes) {
                words.push(word(text, coordinates(points)?, w, h)?);
            }
        }
        OcrProvider::UmiOcr => {
            if data["code"].as_i64() != Some(100) { return Err(invalid()); }
            let values = data["data"].as_array().filter(|v| v.len() <= MAX_WORDS).ok_or_else(invalid)?;
            for value in values {
                words.push(word(&value["text"], coordinates(&value["box"])?, w, h)?);
            }
        }
        OcrProvider::Native | OcrProvider::PaddleV6 => return Err(invalid()),
    }
    if words.iter().map(|w| w.text.len()).sum::<usize>() > MAX_TEXT { return Err(invalid()); }
    let text = layout(&words);
    if !safe_text(&text) { return Err(invalid()); }
    Ok(Recognition { text, width: w, height: h, words })
}

/// Prepare verified PNG and request bytes on a blocking worker, before final eligibility checks.
pub(super) struct PreparedRequest {
    provider: OcrProvider,
    url: String,
    width: u32,
    height: u32,
    body: Vec<u8>,
}

pub(super) fn prepare(provider: OcrProvider, port: u16, bytes: Vec<u8>) -> Result<PreparedRequest> {
    if bytes.len() > MAX_BYTES { return Err(invalid()); }
    let (w, h) = image::ImageReader::with_format(std::io::Cursor::new(&bytes), image::ImageFormat::Png)
        .into_dimensions().map_err(|_| invalid())?;
    if w == 0 || h == 0 || w > 4096 || h > 4096 || u64::from(w)*u64::from(h) > MAX_PIXELS { return Err(invalid()); }
    let url = endpoint(provider, port)?;
    let encoded = STANDARD.encode(bytes);
    let payload = match provider {
        OcrProvider::PaddleX => json!({"file":encoded,"fileType":1,"useDocOrientationClassify":false,
            "useDocUnwarping":false,"visualize":false}),
        OcrProvider::UmiOcr => json!({"base64":encoded,"options":{"data.format":"dict","tbpu.parser":"multi_none"}}),
        OcrProvider::Native | OcrProvider::PaddleV6 => return Err(invalid()),
    };
    let body = serde_json::to_vec(&payload).map_err(|_| invalid())?;
    Ok(PreparedRequest { provider, url, width: w, height: h, body })
}

pub(super) async fn send(prepared: PreparedRequest) -> Result<Recognition> {
    let PreparedRequest { provider, url, width, height, body } = prepared;
    // Build per manual request: never initialize network or a model on app startup.
    if rustls::crypto::CryptoProvider::get_default().is_none() {
        let _ = rustls::crypto::ring::default_provider().install_default();
    }
    let network = |_| AppError::Clipboard("Local OCR provider unavailable or timed out. Check its service/port or choose built-in OCR.".into());
    let client = reqwest::Client::builder().no_proxy()
        .connect_timeout(Duration::from_secs(3)).timeout(Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::none()).build().map_err(network)?;
    let mut response = client.post(url).header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(body).send().await.map_err(network)?;
    if !response.status().is_success() || response.content_length().is_some_and(|len| len > MAX_RESPONSE as u64) {
        return Err(invalid());
    }
    let mut response_body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(network)? {
        if chunk.len() > MAX_RESPONSE - response_body.len() { return Err(invalid()); }
        response_body.extend_from_slice(&chunk);
    }
    tauri::async_runtime::spawn_blocking(move || parse(provider, &response_body, width, height))
        .await.map_err(|_| AppError::Clipboard("OCR worker stopped".into()))?
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn endpoint_is_fixed_loopback_and_rejects_reserved_ports() {
        assert_eq!(endpoint(OcrProvider::PaddleX, 0).unwrap(), "http://127.0.0.1:8080/ocr");
        assert_eq!(endpoint(OcrProvider::UmiOcr, 17000).unwrap(), "http://127.0.0.1:17000/api/ocr");
        assert!(endpoint(OcrProvider::UmiOcr, 80).is_err());
        assert!(endpoint(OcrProvider::Native, 0).is_err());
        assert!(endpoint(OcrProvider::PaddleV6, 0).is_err());
    }
    #[test]
    fn adapters_keep_geometry_and_reject_unsafe_words() {
        let box1 = json!([[10,10],[30,10],[30,20],[10,20]]);
        let box2 = json!([[90,10],[110,10],[110,20],[90,20]]);
        let paddle = json!({"errorCode":0,"result":{"ocrResults":[{"prunedResult":{"rec_texts":["Name","Qty"],"rec_polys":[box1.clone(),box2.clone()]}}]}});
        let umi = json!({"code":100,"data":[{"text":"Name","box":box1.clone()},{"text":"Qty","box":box2}]});
        for (provider, body) in [(OcrProvider::PaddleX,paddle),(OcrProvider::UmiOcr,umi)] {
            let result = parse(provider, body.to_string().as_bytes(), 160, 80).unwrap();
            assert_eq!(result.text, "Name\tQty");
            assert_eq!(result.words[1].x, 90.0);
        }
        let secret = json!({"code":100,"data":[{"text":"password: test","box":box1}]});
        assert!(parse(OcrProvider::UmiOcr, secret.to_string().as_bytes(),160,80).is_err());
        let outside = json!({"code":100,"data":[{"text":"Name","box":[[10,10],[200,10],[200,20],[10,20]]}]});
        assert!(parse(OcrProvider::UmiOcr, outside.to_string().as_bytes(),160,80).is_err());
        assert!(parse(OcrProvider::PaddleX, b"{}",160,80).is_err());
        assert!(parse(OcrProvider::UmiOcr, &vec![0;MAX_RESPONSE+1],160,80).is_err());
    }
    // One synthetic localhost fixture per request. No installed provider or user image.
    fn mock_server(response: String) -> (u16, std::thread::JoinHandle<(String, Value)>) {
        use std::io::{BufRead, BufReader, Read, Write};
        use std::net::TcpListener;
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        listener.set_nonblocking(true).unwrap();
        let thread = std::thread::spawn(move || {
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            let stream = loop {
                match listener.accept() {
                    Ok((stream, _)) => break stream,
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock && std::time::Instant::now() < deadline => {
                        std::thread::sleep(Duration::from_millis(10))
                    }
                    Err(e) => panic!("mock OCR server accept: {e}"),
                }
            };
            stream.set_nonblocking(false).unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
            stream.set_write_timeout(Some(Duration::from_secs(3))).unwrap();
            let mut reader = BufReader::new(stream);
            let mut request_line = String::new();
            reader.read_line(&mut request_line).unwrap();
            let mut content_length = None;
            let mut content_type = false;
            for _ in 0..64 {
                let mut line = String::new();
                assert_ne!(reader.read_line(&mut line).unwrap(), 0);
                if line == "\r\n" { break; }
                if let Some((key, value)) = line.split_once(':') {
                    if key.eq_ignore_ascii_case("Content-Length") {
                        content_length = Some(value.trim().parse::<usize>().unwrap());
                    }
                    if key.eq_ignore_ascii_case("Content-Type") {
                        content_type = value.trim() == "application/json";
                    }
                }
            }
            assert!(content_type);
            let length = content_length.unwrap();
            assert!(length < 64 * 1024);
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            let payload: Value = serde_json::from_slice(&body).unwrap();
            reader.get_mut().write_all(response.as_bytes()).unwrap();
            (request_line, payload)
        });
        (port, thread)
    }

    fn synthetic_png() -> Vec<u8> {
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(160, 80).write_to(&mut png, image::ImageFormat::Png).unwrap();
        png.into_inner()
    }

    #[tokio::test]
    async fn posts_exact_selected_png_and_fixed_schema_to_local_provider() {
        let png = synthetic_png();
        let points = json!([[10,10],[30,10],[30,20],[10,20]]);
        let fixtures = [
            (OcrProvider::PaddleX, "/ocr", "file",
                json!({"errorCode":0,"result":{"ocrResults":[{"prunedResult":{"rec_texts":["Name"],"rec_polys":[points.clone()]}}]}})),
            (OcrProvider::UmiOcr, "/api/ocr", "base64", json!({"code":100,"data":[{"text":"Name","box":points}]})),
        ];
        for (provider, route, field, response) in fixtures {
            let response = response.to_string();
            let wire = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}", response.len());
            let (port, thread) = mock_server(wire);
            let document = send(prepare(provider, port, png.clone()).unwrap()).await.unwrap();
            let (request_line, payload) = thread.join().unwrap();
            assert_eq!(request_line, format!("POST {route} HTTP/1.1\r\n"));
            assert_eq!(STANDARD.decode(payload[field].as_str().unwrap()).unwrap(), png);
            let mut expected = match provider {
                OcrProvider::PaddleX => json!({"fileType":1,"useDocOrientationClassify":false,"useDocUnwarping":false,"visualize":false}),
                OcrProvider::UmiOcr => json!({"options":{"data.format":"dict","tbpu.parser":"multi_none"}}),
                OcrProvider::Native | OcrProvider::PaddleV6 => unreachable!(),
            };
            expected[field] = Value::String(STANDARD.encode(&png));
            assert_eq!(payload, expected);
            assert_eq!(document.text, "Name");
            assert_eq!((document.width, document.height), (160, 80));
        }
    }

    #[tokio::test]
    async fn never_follows_a_redirect_even_to_another_loopback_port() {
        let target = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        target.set_nonblocking(true).unwrap();
        let target_port = target.local_addr().unwrap().port();
        let (port, thread) = mock_server(format!(
            "HTTP/1.1 307 Temporary Redirect\r\nLocation: http://127.0.0.1:{target_port}/never\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        ));
        assert!(send(prepare(OcrProvider::PaddleX, port, synthetic_png()).unwrap()).await.is_err());
        assert_eq!(thread.join().unwrap().0, "POST /ocr HTTP/1.1\r\n");
        assert_eq!(target.accept().unwrap_err().kind(), std::io::ErrorKind::WouldBlock);
    }

}
