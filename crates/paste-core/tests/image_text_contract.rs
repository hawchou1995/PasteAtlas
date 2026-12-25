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
