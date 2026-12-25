use paste3000_core::image_text::{GeometryPrecision, ImageTransform, PixelRect, TextSpan};

#[test]
fn rejects_out_of_bounds_and_invalid_rectangles() {
    assert!(PixelRect::new(0.0, 0.0, 10.0, 10.0, 100.0, 100.0).is_some());
    assert!(PixelRect::new(95.0, 0.0, 10.0, 10.0, 100.0, 100.0).is_none());
    assert!(PixelRect::new(f64::NAN, 0.0, 10.0, 10.0, 100.0, 100.0).is_none());
    assert!(PixelRect::new(0.0, 0.0, 0.0, 10.0, 100.0, 100.0).is_none());
}

#[test]
fn contain_transform_roundtrips_at_zoom_and_pan() {
    let t = ImageTransform::contain(1200.0, 800.0, 600.0, 600.0, 1.5, 17.0, -9.0).unwrap();
    let (x, y) = t.source_to_view(300.0, 120.0);
    let (sx, sy) = t.view_to_source(x, y).unwrap();
    assert!((sx - 300.0).abs() < 1e-8 && (sy - 120.0).abs() < 1e-8);
    assert!(t.view_to_source(f64::INFINITY, 0.0).is_none());
    assert!(ImageTransform::contain(0.0, 800.0, 600.0, 600.0, 1.0, 0.0, 0.0).is_none());
}

#[test]
fn cluster_selection_does_not_split_combining_or_emoji_sequence() {
    let rect = PixelRect::new(10.0, 10.0, 120.0, 20.0, 200.0, 100.0).unwrap();
    let text = "\u{6c49}e\u{0301}\u{1f469}\u{200d}\u{1f4bb}";
    let span = TextSpan::new(text, rect, GeometryPrecision::Line, None).unwrap();
    assert_eq!(span.grapheme_count(), 3);
    assert_eq!(span.selected_text(1..2), Some("e\u{0301}"));
    assert_eq!(span.selected_text(2..3), Some("\u{1f469}\u{200d}\u{1f4bb}"));
    assert_eq!(span.selected_text(3..4), None);
    assert_eq!(span.selected_text(1..1), Some(""));
}

#[test]
fn renderer_advances_are_validated_and_preserve_estimated_precision() {
    let rect = PixelRect::new(10.0, 10.0, 100.0, 20.0, 200.0, 100.0).unwrap();
    assert!(TextSpan::new("ab", rect, GeometryPrecision::Line, Some(&[1.0])).is_none());
    assert!(TextSpan::new("ab", rect, GeometryPrecision::Line, Some(&[1.0, f64::NAN])).is_none());
    let span = TextSpan::new("ab", rect, GeometryPrecision::Line, Some(&[1.0, 3.0])).unwrap();
    let selected = span.selection_rect(0..1).unwrap();
    assert!((selected.width() - 25.0).abs() < 1e-8);
    assert!(span.is_character_geometry_estimated());
}

#[test]
fn cross_span_selection_keeps_explicit_separators_and_is_direction_independent() {
    use paste3000_core::image_text::{ImageTextDocument, SpanSeparator, TextAnchor};
    let a = PixelRect::new(0.0, 0.0, 30.0, 10.0, 200.0, 200.0).unwrap();
    let b = PixelRect::new(40.0, 0.0, 30.0, 10.0, 200.0, 200.0).unwrap();
    let c = PixelRect::new(0.0, 20.0, 30.0, 10.0, 200.0, 200.0).unwrap();
    let doc = ImageTextDocument::new(vec![
        (SpanSeparator::None, TextSpan::new("ABC", a, GeometryPrecision::Word, None).unwrap()),
        (SpanSeparator::Tab, TextSpan::new("DEF", b, GeometryPrecision::Word, None).unwrap()),
        (SpanSeparator::Newline, TextSpan::new("GHI", c, GeometryPrecision::Line, None).unwrap()),
    ]).unwrap();
    let from = TextAnchor { span: 0, boundary: 1 };
    let to = TextAnchor { span: 2, boundary: 2 };
    let selection = doc.select(from, to).unwrap();
    assert_eq!(selection.text, "BC\tDEF\nGH");
    assert_eq!(selection.rects.len(), 3);
    assert_eq!(doc.select(to, from), Some(selection));
    assert!(doc.select(from, TextAnchor { span: 3, boundary: 0 }).is_none());
    assert!(doc.select(from, TextAnchor { span: 2, boundary: 4 }).is_none());
    assert_eq!(doc.select(from, from).unwrap().text, "");
}

#[test]
fn undo_and_clear_are_annotation_only_and_grouped_by_user_action() {
    use paste3000_core::image_text::{AnnotationLayer, AnnotationStyle, TextSelection};
    let rect = PixelRect::new(0.0, 0.0, 30.0, 10.0, 200.0, 200.0).unwrap();
    let selection = TextSelection { text: "a\nb".into(), rects: vec![rect, rect] };
    let mut layer = AnnotationLayer::default();
    assert!(layer.add(&selection, AnnotationStyle::Highlight));
    assert!(layer.add(&selection, AnnotationStyle::WavyUnderline));
    assert_eq!(layer.annotations().count(), 4);
    assert!(layer.undo());
    assert_eq!(layer.annotations().count(), 2);
    assert!(layer.annotations().all(|a| a.style == AnnotationStyle::Highlight));
    layer.clear();
    assert_eq!(layer.annotations().count(), 0);
    assert!(!layer.undo());
    assert_eq!(selection.rects, vec![rect, rect]);
    assert!(!layer.add(&TextSelection { text: String::new(), rects: Vec::new() }, AnnotationStyle::StraightUnderline));
}
