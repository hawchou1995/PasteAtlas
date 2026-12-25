//! Image-space selection primitives shared by desktop renderers.
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Debug, Clone, Copy, PartialEq)]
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
pub enum GeometryPrecision { Line, Word }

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
