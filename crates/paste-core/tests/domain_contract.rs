use paste3000_core::{ClipboardKind, ClipboardSubKind, Platform, detect, secrets};

#[test]
fn persisted_enum_serde_contract_is_unchanged() {
    for (value, expected) in [
        (ClipboardKind::Text, r#""text""#),
        (ClipboardKind::Image, r#""image""#),
        (ClipboardKind::Files, r#""files""#),
    ] {
        assert_eq!(serde_json::to_string(&value).unwrap(), expected);
        assert_eq!(serde_json::from_str::<ClipboardKind>(expected).unwrap(), value);
    }
    for (value, expected) in [
        (ClipboardSubKind::Rtf, r#""rtf""#),
        (ClipboardSubKind::Html, r#""html""#),
        (ClipboardSubKind::Url, r#""url""#),
        (ClipboardSubKind::Email, r#""email""#),
        (ClipboardSubKind::Color, r#""color""#),
        (ClipboardSubKind::Path, r#""path""#),
    ] {
        assert_eq!(serde_json::to_string(&value).unwrap(), expected);
        assert_eq!(serde_json::from_str::<ClipboardSubKind>(expected).unwrap(), value);
    }
    assert_eq!(serde_json::to_string(&Platform::Macos).unwrap(), r#""macos""#);
    assert_eq!(serde_json::to_string(&Platform::Windows).unwrap(), r#""windows""#);
}

#[test]
fn shared_content_rules_preserve_clipboard_contract() {
    assert!(secrets::contains_secret(&["sk", "-syntheticFixture0123456789ABCDEFGHIJ"].concat()));
    assert!(!secrets::contains_secret("ordinary clipboard text"));
    assert_eq!(detect::detect_text_sub_kind("https://example.com"), Some(ClipboardSubKind::Url));
    assert_eq!(detect::detect_text_sub_kind("#abc"), Some(ClipboardSubKind::Color));
    assert!(detect::retain_html(Some("<span>same</span>".into()), "same", true).is_none());
    assert_eq!(detect::retain_html(Some("<b>same</b>".into()), "same", true).as_deref(), Some("<b>same</b>"));
}
