//! Pure OCR document, privacy checks, reading order and image selection geometry.
//! Shared by native and Tauri renderers; no file, network, UI or OS access.
use crate::secrets::contains_secret;

pub const MAX_PIXELS: u64 = 12_000_000;
pub const MAX_TEXT: usize = 16 * 1024;
pub const MAX_WORDS: usize = 2_000;

#[derive(Clone)]
pub struct TokenBox { pub text: String, pub points: [[f32; 2];4] }

#[derive(Clone)]
pub struct Word {
    pub text: String,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub tokens: Vec<TokenBox>,
}

const MAX_HTML: usize = 512 * 1024;

pub struct Recognition {
    pub text: String,
    pub width: u32,
    pub height: u32,
    pub words: Vec<Word>,
}

impl Recognition {
    pub fn cached(text: String) -> Self {
        Self { text, width: 0, height: 0, words: Vec::new() }
    }
}

fn valid_word(w: &Word) -> bool {
    !w.text.trim().is_empty()
        && [w.x, w.y, w.width, w.height].iter().all(|v| v.is_finite())
        && w.width > 0.0 && w.height > 0.0
}

fn escape_html(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&#39;"),
            // Avoid control characters in HTML documents.
            c if c.is_control() => escaped.push(' '),
            c => escaped.push(c),
        }
    }
    escaped
}

/// Self-contained original-pixel canvas with selectable OCR word boxes.
/// No remote resources, hyperlinks, executable content, or raw user CSS.
pub fn positioned_html(document: &Recognition) -> Result<String, &'static str> {
    use std::fmt::Write as _;
    let (width, height) = (document.width, document.height);
    if width == 0 || height == 0 || width > 4096 || height > 4096
        || u64::from(width) * u64::from(height) > MAX_PIXELS || document.words.len() > MAX_WORDS
        || !safe_text(&document.text)
    {
        return Err("Invalid OCR layout");
    }
    let mut rendered_text = String::new();
    for word in document.words.iter().filter(|word| valid_word(word)) {
        if rendered_text.len().saturating_add(word.text.len()).saturating_add(1) > MAX_TEXT {
            return Err("OCR layout text is too large");
        }
        rendered_text.push_str(&word.text);
        rendered_text.push(' ');
    }
    if !safe_text(&rendered_text) {
        return Err("OCR layout text is possibly sensitive or invalid");
    }
    let mut html = format!(r#"<!doctype html><html><head><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'"><title>OCR layout</title><style>html,body{{margin:0;background:white;color:black}}.page{{position:relative;overflow:hidden;background:white}}.word{{position:absolute;display:block;white-space:pre;overflow:hidden;line-height:1;font-family:Arial,sans-serif;box-sizing:border-box}}</style></head><body><main class="page" aria-label="Recognized text layout" style="width:{width}px;height:{height}px">"#);
    for w in &document.words {
        if !valid_word(w) { continue; }
        let left = w.x.floor().clamp(0.0, width as f32) as u32;
        let top = w.y.floor().clamp(0.0, height as f32) as u32;
        let right = (w.x + w.width).ceil().clamp(0.0, width as f32) as u32;
        let bottom = (w.y + w.height).ceil().clamp(0.0, height as f32) as u32;
        if right <= left || bottom <= top { continue; }
        let box_width = right - left;
        let box_height = bottom - top;
        let font = box_height.saturating_mul(8).div_ceil(10).max(1);
        // All interpolated CSS values are bounded integers. Text is escaped.
        let _ = write!(html, r#"<span class="word" style="left:{left}px;top:{top}px;width:{box_width}px;height:{box_height}px;font-size:{font}px">{}</span>"#, escape_html(&w.text));
        if html.len() > MAX_HTML {
            return Err("OCR layout is too large");
        }
    }
    html.push_str("</main></body></html>");
    if html.len() > MAX_HTML { return Err("OCR layout is too large"); }
    Ok(html)
}
fn ordered_rows(words: &[Word]) -> Vec<Vec<&Word>> {
    let mut words: Vec<&Word> = words.iter().filter(|w| valid_word(w)).collect();
    words.sort_by(|a, b| (a.y + a.height / 2.0).total_cmp(&(b.y + b.height / 2.0)));
    let mut rows: Vec<Vec<&Word>> = Vec::new();
    for w in words.into_iter().take(MAX_WORDS) {
        if let Some(row) = rows.last_mut() {
            let first = &row[0];
            if (first.y + first.height / 2.0 - w.y - w.height / 2.0).abs() <= 0.45 * first.height.min(w.height) {
                row.push(w);
                continue;
            }
        }
        rows.push(vec![w]);
    }
    for row in &mut rows { row.sort_by(|a, b| a.x.total_cmp(&b.x)); }
    rows
}

pub fn layout(words: &[Word]) -> String {
    ordered_rows(words).into_iter().map(|row| {
        let mut text = String::new();
        for (i, w) in row.iter().enumerate() {
            if i > 0 {
                let prev = &row[i - 1];
                let gap = w.x - prev.x - prev.width;
                text.push(if gap > 1.2 * w.height.max(prev.height) { '\t' } else { ' ' });
            }
            text.push_str(&w.text.replace(['\t', '\r', '\n'], " "));
        }
        text
    }).collect::<Vec<_>>().join("\n")
}

pub fn safe_text(text: &str) -> bool {
    if text.trim().is_empty() || text.len() > MAX_TEXT { return false; }
    let lower = text.to_lowercase();
    let joined: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    let compact = joined.to_lowercase();
    !contains_secret(text) && !contains_secret(&joined)
        && !["验证码", "动态口令", "一次性密码", "登录码", "密码", "verification code", "one-time password", "security code", "passcode", "password", "otp"].iter().any(|term| lower.contains(*term) || compact.contains(term.replace(' ', "").as_str()))
        && !(compact.chars().all(|c| c.is_ascii_digit()) && (4..=8).contains(&compact.len()))
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageSelectionSpan {
    pub text: String,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub separator: &'static str,
    pub grapheme_count: usize,
    #[serde(skip)]
    pub token_geometry: bool,
}

// AABB selection is supported for horizontal left-to-right token quads only.
fn horizontal_tokens(word: &Word, width: u32, height: u32) -> Option<Vec<(&str, crate::image_text::PixelRect)>> {
    use crate::image_text::{grapheme_count, PixelRect};
    if word.tokens.is_empty() || word.text.chars().any(|c| matches!(c as u32, 0x0590..=0x08ff | 0xfb1d..=0xfdff | 0xfe70..=0xfeff | 0x10800..=0x10fff | 0x1e800..=0x1eeff)) {
        return None;
    }
    if word.tokens.iter().map(|t| grapheme_count(&t.text)).sum::<usize>() != grapheme_count(&word.text) { return None; }
    let mut remainder=word.text.as_str();
    for token in &word.tokens {
        if token.text.is_empty() || token.text.chars().any(char::is_control) { return None; }
        remainder=remainder.strip_prefix(token.text.as_str())?;
    }
    if !remainder.is_empty() { return None; }
    let mut result = Vec::with_capacity(word.tokens.len());
    let mut right = 0.0f64;
    for t in &word.tokens {
        let [a,b,c,d] = t.points;
        let height_est = (c[1]-b[1]).min(d[1]-a[1]);
        if height_est <= 0.0 || b[0] <= a[0] || c[0] <= d[0]
            || (b[1]-a[1]).abs().max((c[1]-d[1]).abs()) > height_est*0.20
            || (d[0]-a[0]).abs().max((c[0]-b[0]).abs()) > height_est*0.20 {
            return None;
        }
        let (mut x,mut y,mut end_x,mut end_y) = (f32::INFINITY,f32::INFINITY,f32::NEG_INFINITY,f32::NEG_INFINITY);
        for [px,py] in t.points { x=x.min(px); y=y.min(py); end_x=end_x.max(px); end_y=end_y.max(py); }
        let rect=PixelRect::new(x.into(),y.into(),(end_x-x).into(),(end_y-y).into(),width.into(),height.into())?;
        if rect.x() + 0.5 < right { return None; }
        right=rect.x()+rect.width();
        result.push((t.text.as_str(),rect));
    }
    Some(result)
}

pub fn image_selection_spans(document: &Recognition) -> Result<Vec<ImageSelectionSpan>, &'static str> {
    use crate::image_text::PixelRect;
    let (width, height) = (document.width, document.height);
    let invalid = || "Invalid OCR image geometry";
    if width == 0 || height == 0 || width > 4096 || height > 4096
        || u64::from(width) * u64::from(height) > MAX_PIXELS || document.words.len() > MAX_WORDS
        || !safe_text(&document.text) { return Err(invalid()); }
    let mut spans = Vec::new();
    let mut joined = String::new();
    let mut remaining_extra = MAX_WORDS.saturating_sub(document.words.len());
    for row in ordered_rows(&document.words) {
        for (i, word) in row.iter().enumerate() {
            let separator = if spans.is_empty() { "" } else if i == 0 { "\n" }
                else if word.x - row[i-1].x - row[i-1].width > 1.2 * word.height.max(row[i-1].height) { "\t" } else { " " };
            let rect = PixelRect::new(word.x.into(), word.y.into(), word.width.into(), word.height.into(), width.into(), height.into()).ok_or_else(invalid)?;
            let text = word.text.replace(['\t', '\r', '\n'], " ");
            if joined.len().saturating_add(text.len()).saturating_add(separator.len()) > MAX_TEXT { return Err(invalid()); }
            joined.push_str(separator);
            joined.push_str(&text);
            if let Some(tokens) = horizontal_tokens(word,width,height)
                .filter(|tokens| tokens.len().saturating_sub(1) <= remaining_extra) {
                remaining_extra -= tokens.len().saturating_sub(1);
                for (i, (text, rect)) in tokens.into_iter().enumerate() {
                    spans.push(ImageSelectionSpan { text: text.to_owned(), x: rect.x(), y: rect.y(), width: rect.width(), height: rect.height(), separator: if i == 0 { separator } else { "" }, grapheme_count: 0, token_geometry: true });
                }
            } else {
                spans.push(ImageSelectionSpan { text, x: rect.x(), y: rect.y(), width: rect.width(), height: rect.height(), separator, grapheme_count: 0, token_geometry: false });
            }
        }
    }
    if !safe_text(&joined) { return Err(invalid()); }
    Ok(spans)
}

pub fn selection_model(spans: &[ImageSelectionSpan], width: u32, height: u32, line_geometry: bool) -> Option<crate::image_text::ImageTextDocument> {
    use crate::image_text::{GeometryPrecision, PixelRect, SpanSeparator, TextSpan};
    let entries = spans.iter().map(|span| {
        let precision = if span.token_geometry { GeometryPrecision::TokenEstimate } else if line_geometry { GeometryPrecision::Line } else { GeometryPrecision::Word };
        let separator = match span.separator { " " => SpanSeparator::Space, "\t" => SpanSeparator::Tab, "\n" => SpanSeparator::Newline, _ => SpanSeparator::None };
        let rect = PixelRect::new(span.x, span.y, span.width, span.height, width.into(), height.into())?;
        let span = TextSpan::new(&span.text, rect, precision, None)?;
        Some((separator, span))
    }).collect::<Option<Vec<_>>>()?;
    crate::image_text::ImageTextDocument::new(entries)
}


#[cfg(test)]
mod tests {
    use super::*;
    fn word(text: &str, x: f32, y: f32) -> Word { Word {text:text.into(),x,y,width:20.0,height:12.0,tokens:Vec::new()} }
    #[test]
    fn token_geometry_preserves_unequal_widths_and_falls_back_for_rotation() {
        let mut first = word("ABC",0.,0.);
        first.tokens=vec![
            TokenBox{text:"A".into(),points:[[0.,0.],[3.,0.],[3.,12.],[0.,12.]]},
            TokenBox{text:"BC".into(),points:[[3.,0.],[20.,0.],[20.,12.],[3.,12.]]},
        ];
        let mut doc=Recognition{text:"ABC".into(),width:100,height:100,words:vec![first]};
        let spans=image_selection_spans(&doc).unwrap();
        assert_eq!(spans.len(),2);
        assert_eq!(spans[0].width,3.);
        assert_eq!(spans[1].width,17.);
        assert_eq!(spans[1].separator,"");
        let model=selection_model(&spans,100,100,true).unwrap();
        use crate::image_text::TextAnchor;
        let sel=model.select(TextAnchor{span:0,boundary:1},TextAnchor{span:1,boundary:2}).unwrap();
        assert_eq!(sel.text,"BC");
        doc.words[0].tokens[1].points=[[3.,0.],[20.,8.],[20.,20.],[3.,12.]];
        let spans=image_selection_spans(&doc).unwrap();
        assert_eq!(spans.len(),1);
        assert!(!spans[0].token_geometry);
    }
    #[test]
    fn token_text_mismatch_and_split_grapheme_use_line_geometry() {
        let mut first=word("ABC",0.,0.);
        first.tokens=vec![TokenBox{text:"ABX".into(),points:[[0.,0.],[20.,0.],[20.,12.],[0.,12.]]}];
        let mut doc=Recognition{text:"ABC".into(),width:100,height:100,words:vec![first]};
        let spans=image_selection_spans(&doc).unwrap();
        assert_eq!(spans[0].text,"ABC");
        assert!(!spans[0].token_geometry);
        doc.text="é".into();
        doc.words[0].text=doc.text.clone();
        doc.words[0].tokens=vec![
            TokenBox{text:"e".into(),points:[[0.,0.],[10.,0.],[10.,12.],[0.,12.]]},
            TokenBox{text:"́".into(),points:[[10.,0.],[20.,0.],[20.,12.],[10.,12.]]},
        ];
        let spans=image_selection_spans(&doc).unwrap();
        assert_eq!(spans.len(),1);
        assert!(!spans[0].token_geometry);
    }
    #[test]
    fn image_selection_preserves_reading_order_and_separators() {
        let document = Recognition { text: "Name Qty Box 2".into(), width: 200, height: 100,
            words: vec![word("Qty", 80.0, 0.0), word("2", 80.0, 22.0), word("Name", 0.0, 0.0), word("Box", 0.0, 22.0)] };
        let spans = image_selection_spans(&document).unwrap();
        assert_eq!(spans.iter().map(|s| format!("{}{}", s.separator, s.text)).collect::<String>(), "Name\tQty\nBox\t2");
        assert_eq!((spans[1].x, spans[1].width), (80.0, 20.0));
    }

    #[test]
    fn image_selection_rejects_invalid_or_sensitive_geometry() {
        let mut document = Recognition { text: "Sample".into(), width: 100, height: 100, words: vec![word("Sample", 90.0, 0.0)] };
        assert!(image_selection_spans(&document).is_err());
        document.words = vec![word("password", 0.0, 0.0)];
        assert!(image_selection_spans(&document).is_err());
        document.words = vec![];
        assert!(image_selection_spans(&document).is_err());
    }

    #[test]
    fn reconstruct_two_column_layout() {
        assert_eq!(layout(&[word("Qty", 80.0, 0.0),word("2",80.0,22.0),word("Name",0.0,0.0),word("Box",0.0,22.0)]), "Name\tQty\nBox\t2");
    }
    #[test]
    fn words_in_same_cell_remain_words() {
        assert_eq!(layout(&[word("Part",0.0,4.0),word("No",24.0,5.0)]), "Part No");
    }
    #[test]
    fn rejects_possible_credential_or_otp() {
        assert!(!safe_text("verification code: 123456"));
        assert!(!safe_text("123456"));
        assert!(safe_text("Name\tQty\nBox\t2"));
        assert!(!safe_text(&"x".repeat(MAX_TEXT + 1)));
    }
    #[test]
    fn positioned_html_retains_original_relative_geometry_and_escapes_text() {
        let doc = Recognition {
            text: "Invoice & Qty".into(), width: 480, height: 160,
            words: vec![word("Invoice & '<tag>'", 20.0, 15.0), word("Qty", 310.0, 15.0),
                        word("2", 310.0, 80.0), word("<img src=x onerror=alert(1)>", 20.0, 80.0)],
        };
        let html = positioned_html(&doc).unwrap();
        assert!(html.contains("width:480px;height:160px"));
        assert!(html.contains("left:20px;top:15px;width:20px;height:12px"));
        assert!(html.contains("left:310px;top:80px;width:20px;height:12px"));
        assert!(html.contains("Invoice &amp; &#39;&lt;tag&gt;&#39;"));
        assert!(html.contains("&lt;img src=x onerror=alert(1)&gt;"));
        assert!(!html.contains("<img"));
        assert!(!html.contains("<script"));
        assert!(!html.contains("url("));
        assert!(html.contains("default-src 'none'"));
    }

    #[test]
    fn positioned_html_clips_out_of_page_boxes_and_rejects_invalid_dimensions() {
        let mut doc = Recognition {
            text: "Box".into(), width: 100, height: 100,
            words: vec![word("outside", 110.0, 20.0), word("Box", 90.0, 95.0)],
        };
        let html = positioned_html(&doc).unwrap();
        assert!(!html.contains(">outside<"));
        assert!(html.contains("left:90px;top:95px;width:10px;height:5px"));
        doc.width = 0;
        assert!(positioned_html(&doc).is_err());
    }
    #[test]
    fn positioned_html_rejects_sensitive_words_even_if_summary_is_benign() {
        let document = Recognition {
            text: "Invoice".into(), width: 100, height: 100,
            words: vec![word("password", 0.0, 0.0), word("example", 0.0, 20.0)],
        };
        assert!(positioned_html(&document).is_err());
    }
}
