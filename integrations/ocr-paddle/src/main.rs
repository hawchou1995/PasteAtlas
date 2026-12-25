//! Single-request native OCR worker. The host must enforce consent and a process deadline.
use image::{ImageFormat, ImageReader, Limits};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use simd_paddle_ocr_rs::{
    ExecutionTarget, OcrModelSet, RunOptions, cpu::CpuContext,
    image::{ImageView, PixelFormat}, ocr::OcrOptions,
};
use std::{
    error::Error,
    fs::{self, File},
    io::{self, Cursor, Read, Write},
    path::Path,
    sync::Arc,
};

const MAX_PNG: usize = 12 * 1024 * 1024;
const MAX_EDGE: u32 = 4096;
const MAX_PIXELS: u64 = 12_000_000;
const MAX_TEXT: usize = 16 * 1024;
const MAX_LINES: usize = 2000;
const MAX_OUTPUT: usize = 512 * 1024;
const MAX_TOKENS: usize = 4096;
type Result<T> = std::result::Result<T, Box<dyn Error>>;

#[derive(Debug, Deserialize)]
struct Manifest {
    schema: u32,
    models: Vec<Model>,
}

#[derive(Debug, Deserialize)]
struct Model {
    preset: String,
    detector: String,
    recognizer: String,
    dictionary: String,
    files: Vec<Asset>,
}

#[derive(Debug, Deserialize)]
struct Asset {
    name: String,
    size: usize,
    sha256: String,
}

#[derive(Serialize)]
struct TokenBox {
    text: String,
    score: f32,
    points: [[f32; 2]; 4],
}

#[derive(Serialize)]
struct Word {
    text: String,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    confidence: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    tokens: Option<Vec<TokenBox>>,
}

#[derive(Serialize)]
struct Response {
    version: u32,
    text: String,
    width: u32,
    height: u32,
    // One axis-aligned bounding box per detected text line, not per individual word.
    words: Vec<Word>,
    #[serde(skip_serializing_if = "Option::is_none")]
    token_geometry: Option<&'static str>,
}

fn read_input(reader: impl Read) -> Result<Vec<u8>> {
    let mut input = Vec::new();
    reader.take((MAX_PNG + 1) as u64).read_to_end(&mut input)?;
    if input.len() > MAX_PNG || !input.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err("expected one bounded PNG".into());
    }
    Ok(input)
}

fn decoded_png(input: &[u8]) -> Result<image::RgbImage> {
    let (width, height) = ImageReader::with_format(Cursor::new(input), ImageFormat::Png)
        .into_dimensions()?;
    if width == 0 || height == 0 || width > MAX_EDGE || height > MAX_EDGE
        || u64::from(width) * u64::from(height) > MAX_PIXELS
    {
        return Err("image dimensions out of range".into());
    }
    let mut decoder = ImageReader::with_format(Cursor::new(input), ImageFormat::Png);
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_EDGE);
    limits.max_image_height = Some(MAX_EDGE);
    limits.max_alloc = Some(96 * 1024 * 1024);
    decoder.limits(limits);
    let rgba = decoder.decode()?.into_rgba8();
    // Composite transparent screenshot pixels on white to keep transparent dark text readable.
    Ok(image::RgbImage::from_fn(width, height, |x, y| {
        let [r, g, b, a] = rgba.get_pixel(x, y).0;
        let blend = |v: u8| (255 - (u16::from(255 - v) * u16::from(a) + 127) / 255) as u8;
        image::Rgb([blend(r), blend(g), blend(b)])
    }))
}

fn manifest_model(preset: &str) -> Result<Model> {
    if !matches!(preset, "tiny" | "small" | "medium") {
        return Err("unknown preset".into());
    }
    let manifest: Manifest = serde_json::from_str(include_str!("../models.json"))?;
    if manifest.schema != 1 {
        return Err("unsupported manifest".into());
    }
    manifest.models.into_iter().find(|m| m.preset == preset)
        .ok_or_else(|| "missing preset manifest".into())
}

fn checked_meta(path: &Path, dir: bool) -> Result<fs::Metadata> {
    let md = fs::symlink_metadata(path)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if md.file_attributes() & 0x400 != 0 {
            return Err("reparse points not accepted".into());
        }
    }
    if md.file_type().is_symlink() || (if dir { !md.is_dir() } else { !md.is_file() }) {
        return Err("unexpected asset type".into());
    }
    Ok(md)
}

fn verified_asset(root: &Path, model: &Model, name: &str) -> Result<Vec<u8>> {
    let entry = model.files.iter().find(|f| f.name == name)
        .ok_or("unknown manifest asset")?;
    // Filenames originate from the compiled manifest; reject path separators anyway.
    if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        || name == "." || name == ".." || entry.size == 0 || entry.size > 100 * 1024 * 1024
    {
        return Err("invalid model manifest".into());
    }
    let path = root.join(name);
    if checked_meta(&path, false)?.len() != entry.size as u64 {
        return Err("asset length mismatch".into());
    }
    let mut bytes = Vec::with_capacity(entry.size);
    File::open(path)?.take((entry.size + 1) as u64).read_to_end(&mut bytes)?;
    if bytes.len() != entry.size || format!("{:x}", Sha256::digest(&bytes)) != entry.sha256 {
        return Err("asset digest mismatch".into());
    }
    // The parser consumes these exact verified bytes, not a re-opened filesystem path.
    Ok(bytes)
}

/// Bound and clip source coordinates; collapsed or malformed quads are not usable.
fn bounded_quad(mut points: [[f32; 2]; 4], width: u32, height: u32) -> Option<[[f32; 2]; 4]> {
    for point in &mut points {
        if !point.iter().all(|value| value.is_finite()) { return None; }
        point[0] = point[0].clamp(0.0, width as f32);
        point[1] = point[1].clamp(0.0, height as f32);
    }
    let area = (0..4).map(|i| {
        let a = points[i]; let b = points[(i+1)%4]; a[0] as f64 * b[1] as f64 - a[1] as f64 * b[0] as f64
    }).sum::<f64>().abs() / 2.0;
    (area > 0.01).then_some(points)
}

fn recognize(preset: &str, input: &[u8], geometry: bool) -> Result<Response> {
    let image = decoded_png(input)?;
    let (width, height) = image.dimensions();
    let model = manifest_model(preset)?;
    let exe = std::env::current_exe()?;
    let models_dir = exe.parent().ok_or("missing executable directory")?.join("models");
    checked_meta(&models_dir, true)?;
    let root = models_dir.join(preset);
    checked_meta(&root, true)?;
    let models = OcrModelSet::from_readers(
        Cursor::new(verified_asset(&root, &model, &model.detector)?),
        Cursor::new(verified_asset(&root, &model, &model.recognizer)?),
        Cursor::new(verified_asset(&root, &model, &model.dictionary)?),
        None,
    )?;
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1).clamp(1, 4);
    let plan = models.builder()
        .execution_target(ExecutionTarget::Cpu)
        .direction_classification(false)
        .cpu_context(Arc::new(CpuContext::new(threads)?))
        .ocr_options(OcrOptions { max_total_result_bytes: MAX_OUTPUT })
        .build()?;
    let view = ImageView::new(image.as_raw(), width as usize, height as usize, 0, PixelFormat::Rgb24)?;
    let mut request = plan.request()?;
    let result = request.run(view, RunOptions { capture_spans: geometry, ..RunOptions::default() })?.try_to_owned()?;
    if result.lines.len() > MAX_LINES || result.text.len() > MAX_TEXT {
        return Err("OCR result too large".into());
    }

    let mut words = Vec::with_capacity(result.lines.len());
    let mut total = 0usize;
    let mut token_total = 0usize;
    for line in result.lines {
        let points = line.detection.points;
        if !line.recognition_score.is_finite() ||
            points.iter().flatten().any(|v| !v.is_finite())
        {
            return Err("invalid OCR geometry".into());
        }
        if line.text.trim().is_empty() || line.recognition_score < 0.5 {
            continue;
        }
        let bounds = |axis: usize, max: u32| {
            let lo = points.iter().map(|p| p[axis]).fold(f32::INFINITY, f32::min).clamp(0.0, max as f32);
            let hi = points.iter().map(|p| p[axis]).fold(f32::NEG_INFINITY, f32::max).clamp(0.0, max as f32);
            (lo, hi)
        };
        let (x, right) = bounds(0, width);
        let (y, bottom) = bounds(1, height);
        if right <= x || bottom <= y {
            continue;
        }
        total = total.checked_add(line.text.len() + 1).ok_or("result length overflow")?;
        if total > MAX_TEXT {
            return Err("OCR result too large".into());
        }
        let tokens = if geometry {
            line.estimate_character_boxes().ok().and_then(|boxes| {
                if boxes.is_empty() || boxes.len() > MAX_TOKENS.saturating_sub(token_total) { return None; }
                // A CTC token may contain more than one user-perceived grapheme.
                // Never attach a partial or mismatched alignment to a recognized line.
                if boxes.iter().map(|b| b.text).collect::<String>() != line.text { return None; }
                let tokens = boxes.into_iter().map(|b| {
                    if b.text.is_empty() || b.text.len() > 64 || !b.score.is_finite() || !(0.0..=1.0).contains(&b.score) { return None; }
                    Some(TokenBox { text: b.text.to_owned(), score: b.score, points: bounded_quad(b.points, width, height)? })
                }).collect::<Option<Vec<_>>>()?;
                token_total += tokens.len();
                Some(tokens)
            })
        } else { None };
        words.push(Word { text: line.text, x, y, width: right - x, height: bottom - y,
            confidence: line.recognition_score.clamp(0.0, 1.0), tokens });
    }
    let text = words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join("\n");
    Ok(Response { version: 1, text, width, height, words, token_geometry: geometry.then_some("ctc-estimate") })
}

fn run() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let preset = args.next().ok_or("preset required")?;
    let geometry = match args.next().as_deref() {
        None => false,
        Some("--token-geometry") => true,
        _ => return Err("unexpected arguments".into()),
    };
    if args.next().is_some() { return Err("unexpected arguments".into()); }
    manifest_model(&preset)?;
    let input = read_input(io::stdin().lock())?;
    let mut result = recognize(&preset, &input, geometry)?;
    let mut output = serde_json::to_vec(&result)?;
    // Large optional geometry falls back to line boxes; original protocol limit stays unchanged.
    if geometry && output.len() > MAX_OUTPUT {
        for word in &mut result.words { word.tokens = None; }
        result.token_geometry = Some("line-fallback");
        output = serde_json::to_vec(&result)?;
    }
    if output.len() > MAX_OUTPUT {
        return Err("OCR output exceeds protocol limit".into());
    }
    let mut stdout = io::stdout().lock();
    stdout.write_all(&output)?;
    stdout.write_all(b"\n")?;
    stdout.flush()?;
    Ok(())
}

fn main() {
    // Never print OCR text, input data, file paths or upstream diagnostic strings on errors.
    if run().is_err() {
        eprintln!("local OCR failed: invalid input, missing/changed model, or inference error");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn geometry_quads_reject_nonfinite_and_collapsed_points() {
        assert!(bounded_quad([[0.,0.],[2.,0.],[2.,2.],[0.,2.]], 10, 10).is_some());
        assert!(bounded_quad([[f32::NAN,0.],[2.,0.],[2.,2.],[0.,2.]], 10, 10).is_none());
        assert!(bounded_quad([[20.,0.],[21.,0.],[21.,2.],[20.,2.]], 10, 10).is_none());
        assert_eq!(bounded_quad([[-1.,0.],[2.,0.],[2.,2.],[-1.,2.]], 10, 10).unwrap()[0], [0.,0.]);
    }

    #[test]
    fn manifest_has_only_expected_pins() {
        for preset in ["tiny", "small", "medium"] {
            let model = manifest_model(preset).unwrap();
            assert_eq!(model.files.len(), 3);
            for role in [&model.detector, &model.recognizer, &model.dictionary] {
                let asset = model.files.iter().find(|a| &a.name == role).unwrap();
                assert_eq!(asset.sha256.len(), 64);
                assert!(asset.sha256.bytes().all(|b| b.is_ascii_hexdigit()));
                assert!(asset.size > 0 && asset.size < 100 * 1024 * 1024);
            }
        }
        assert!(manifest_model("../small").is_err());
    }

    #[test]
    fn rejects_non_png_and_overlong_input() {
        assert!(read_input(&b"not png"[..]).is_err());
        let mut bytes = vec![0u8; MAX_PNG + 1];
        bytes[..8].copy_from_slice(b"\x89PNG\r\n\x1a\n");
        assert!(read_input(bytes.as_slice()).is_err());
    }

    #[test]
    fn synthetic_png_and_rgba_composite() {
        let source = image::RgbaImage::from_pixel(2, 3, image::Rgba([0, 0, 0, 0]));
        let mut output = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(source).write_to(&mut output, ImageFormat::Png).unwrap();
        let bytes = read_input(output.get_ref().as_slice()).unwrap();
        let decoded = decoded_png(&bytes).unwrap();
        assert_eq!(decoded.dimensions(), (2, 3));
        assert_eq!(decoded.get_pixel(0, 0).0, [255, 255, 255]);
        assert!(decoded_png(&bytes[..8]).is_err());
    }
}
