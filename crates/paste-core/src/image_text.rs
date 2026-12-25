//! Image-space selection primitives shared by desktop renderers.
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
pub struct PixelRect {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}
impl PixelRect {
    pub fn new(x: f64, y: f64, width: f64, height: f64, source_width: f64, source_height: f64) -> Option<Self> {
        let values = [x, y, width, height, source_width, source_height];
        (values.iter().all(|v| v.is_finite()) && x >= 0.0 && y >= 0.0 && width > 0.0 && height > 0.0
            && x + width <= source_width && y + height <= source_height)
            .then_some(Self { x, y, width, height })
    }
    pub fn x(self) -> f64 { self.x }
    pub fn y(self) -> f64 { self.y }
    pub fn width(self) -> f64 { self.width }
    pub fn height(self) -> f64 { self.height }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ImageTransform {
    scale: f64,
    offset_x: f64,
    offset_y: f64,
    source_width: f64,
    source_height: f64,
}
impl ImageTransform {
    pub fn contain(source_width: f64, source_height: f64, view_width: f64, view_height: f64, zoom: f64, pan_x: f64, pan_y: f64) -> Option<Self> {
        if ![source_width, source_height, view_width, view_height, zoom].iter().all(|v| v.is_finite() && *v > 0.0)
            || !pan_x.is_finite() || !pan_y.is_finite() { return None; }
        let scale = (view_width / source_width).min(view_height / source_height) * zoom;
        let offset_x = (view_width - source_width * scale) / 2.0 + pan_x;
        let offset_y = (view_height - source_height * scale) / 2.0 + pan_y;
        (scale.is_finite() && scale > 0.0 && offset_x.is_finite() && offset_y.is_finite())
            .then_some(Self { scale, offset_x, offset_y, source_width, source_height })
    }
    pub fn source_to_view(self, x: f64, y: f64) -> (f64, f64) {
        (x * self.scale + self.offset_x, y * self.scale + self.offset_y)
    }
    /// Reject points outside the image, including letterbox areas.
    pub fn view_to_source(self, x: f64, y: f64) -> Option<(f64, f64)> {
        let x = (x - self.offset_x) / self.scale;
        let y = (y - self.offset_y) / self.scale;
        (x.is_finite() && y.is_finite() && x >= 0.0 && y >= 0.0 && x <= self.source_width && y <= self.source_height)
            .then_some((x, y))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GeometryPrecision { Line, Word, TokenEstimate }

pub fn grapheme_count(text: &str) -> usize { text.graphemes(true).count() }

#[derive(Debug, Clone)]
pub struct TextSpan {
    text: String,
    rect: PixelRect,
    precision: GeometryPrecision,
    byte_offsets: Vec<usize>,
    /// Normalized cumulative glyph widths. Every character position is estimated
    /// unless the engine provides actual glyph boxes (not supported by this type).
    fractions: Vec<f64>,
}
impl TextSpan {
    pub fn new(text: &str, rect: PixelRect, precision: GeometryPrecision, advances: Option<&[f64]>) -> Option<Self> {
        const MAX_SPAN_BYTES: usize = 16 * 1024;
        if text.is_empty() || text.len() > MAX_SPAN_BYTES { return None; }
        let mut byte_offsets: Vec<usize> = text.grapheme_indices(true).map(|(i, _)| i).collect();
        byte_offsets.push(text.len());
        let count = byte_offsets.len() - 1;
        let fractions = match advances {
            Some(values) => {
                if values.len() != count || !values.iter().all(|v| v.is_finite() && *v > 0.0) { return None; }
                let sum: f64 = values.iter().sum();
                if !sum.is_finite() || sum <= 0.0 { return None; }
                let mut offset = 0.0;
                std::iter::once(0.0).chain(values.iter().map(|value| { offset += *value / sum; offset.min(1.0) })).collect()
            }
            None => (0..=count).map(|i| i as f64 / count as f64).collect(),
        };
        Some(Self { text: text.to_owned(), rect, precision, byte_offsets, fractions })
    }
    pub fn grapheme_count(&self) -> usize { self.byte_offsets.len() - 1 }
    pub fn precision(&self) -> GeometryPrecision { self.precision }
    pub fn is_character_geometry_estimated(&self) -> bool { true }
    pub fn selected_text(&self, range: Range<usize>) -> Option<&str> {
        if range.start > range.end { return None; }
        self.text.get(*self.byte_offsets.get(range.start)?..*self.byte_offsets.get(range.end)?)
    }
    pub fn selection_rect(&self, range: Range<usize>) -> Option<PixelRect> {
        if range.start >= range.end { return None; }
        let start = *self.fractions.get(range.start)?;
        let end = *self.fractions.get(range.end)?;
        let width = (end - start) * self.rect.width;
        (width > 0.0).then_some(PixelRect { x: self.rect.x + start * self.rect.width, width, ..self.rect })
    }
    /// The caller must choose the relevant span, in OCR reading order.
    pub fn nearest_boundary(&self, x: f64) -> Option<usize> {
        if !x.is_finite() { return None; }
        let fraction = ((x - self.rect.x) / self.rect.width).clamp(0.0, 1.0);
        self.fractions.iter().enumerate().min_by(|(_, a), (_, b)| (*a - fraction).abs().total_cmp(&(*b - fraction).abs())).map(|(i, _)| i)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnnotationStyle { Highlight, StraightUnderline, WavyUnderline }
#[derive(Debug, Clone, PartialEq)]
pub struct Annotation { pub rect: PixelRect, pub style: AnnotationStyle }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpanSeparator { None, Space, Tab, Newline }
impl SpanSeparator {
    fn as_str(self) -> &'static str {
        match self { Self::None => "", Self::Space => " ", Self::Tab => "\t", Self::Newline => "\n" }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Deserialize)]
pub struct TextAnchor { pub span: usize, pub boundary: usize }

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct TextSelection { pub text: String, pub rects: Vec<PixelRect> }

/// The OCR adapter supplies spans in reading order and explicit separators.
/// This model intentionally never guesses reading order across columns.
#[derive(Debug, Clone)]
pub struct ImageTextDocument { spans: Vec<(SpanSeparator, TextSpan)> }
impl ImageTextDocument {
    pub fn new(spans: Vec<(SpanSeparator, TextSpan)>) -> Option<Self> {
        if spans.is_empty() || spans.len() > 2_000 { return None; }
        let bytes = spans.iter().map(|(separator, span)| separator.as_str().len() + span.text.len()).sum::<usize>();
        if bytes > 16 * 1024 { return None; }
        Some(Self { spans })
    }
    pub fn span_grapheme_count(&self, index: usize) -> Option<usize> {
        self.spans.get(index).map(|(_, span)| span.grapheme_count())
    }
    pub fn select(&self, a: TextAnchor, b: TextAnchor) -> Option<TextSelection> {
        let (start, end) = if a <= b { (a, b) } else { (b, a) };
        if start.boundary > self.spans.get(start.span)?.1.grapheme_count()
            || end.boundary > self.spans.get(end.span)?.1.grapheme_count() { return None; }
        let mut text = String::new();
        let mut rects = Vec::new();
        for i in start.span..=end.span {
            let (separator, span) = &self.spans[i];
            let left = if i == start.span { start.boundary } else { 0 };
            let right = if i == end.span { end.boundary } else { span.grapheme_count() };
            if i != start.span { text.push_str(separator.as_str()); }
            text.push_str(span.selected_text(left..right)?);
            if let Some(rect) = span.selection_rect(left..right) { rects.push(rect); }
        }
        Some(TextSelection { text, rects })
    }
}

/// In-memory annotations are separate from the source image. Each action adds
/// a single undo group (even when selection spans several OCR boxes).
#[derive(Debug, Default)]
pub struct AnnotationLayer { actions: Vec<Vec<Annotation>>, rect_count: usize }
impl AnnotationLayer {
    pub fn add(&mut self, selection: &TextSelection, style: AnnotationStyle) -> bool {
        if selection.rects.is_empty() || selection.rects.len() > 4_000_usize.saturating_sub(self.rect_count) { return false; }
        self.actions.push(selection.rects.iter().map(|rect| Annotation { rect: *rect, style }).collect());
        self.rect_count += selection.rects.len();
        true
    }
    pub fn undo(&mut self) -> bool {
        let Some(action) = self.actions.pop() else { return false; };
        self.rect_count -= action.len();
        true
    }
    pub fn clear(&mut self) { self.actions.clear(); self.rect_count = 0; }
    pub fn annotations(&self) -> impl Iterator<Item = &Annotation> { self.actions.iter().flatten() }
}
