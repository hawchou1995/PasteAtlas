//! Shared pure list-summary privacy presentation.
//! The host still owns authorization, settings, content and UI enrichment.

use crate::ClipboardKind;

/// Apply the existing text-only list redaction condition and mutate only
/// the summary on a match. Return true to suppress color preview as before.
pub fn redact_list_summary(
    summary: &mut Option<String>,
    kind: ClipboardKind,
    is_sensitive: bool,
    redact_sensitive: bool,
) -> bool {
    if !redact_sensitive || !is_sensitive || kind != ClipboardKind::Text {
        return false;
    }
    if let Some(summary) = summary.as_mut() {
        *summary = mask_sensitive_text(summary);
    }
    true
}

/// Preserve the existing line-wise sensitive text redaction.
pub fn mask_sensitive_text(text: &str) -> String {
    text.split('\n')
        .map(mask_sensitive_line)
        .collect::<Vec<_>>()
        .join("\n")
}

/// 遮罩单行敏感文本；短文本全量替换，长文本保留前后 4 个字符。
fn mask_sensitive_line(line: &str) -> String {
    const VISIBLE_EDGE_CHARS: usize = 4;
    const MAX_MASK_CHARS: usize = 8;

    let chars: Vec<char> = line.chars().collect();
    let len = chars.len();
    if len == 0 {
        return String::new();
    }
    if len <= VISIBLE_EDGE_CHARS * 2 {
        return "*".repeat(len);
    }

    let head = chars[..VISIBLE_EDGE_CHARS].iter().collect::<String>();
    let tail = chars[len - VISIBLE_EDGE_CHARS..].iter().collect::<String>();
    let mask_len = (len - VISIBLE_EDGE_CHARS * 2).min(MAX_MASK_CHARS);

    [head, "*".repeat(mask_len), tail].concat()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summary_policy_preserves_host_contract() {
        for (kind, sensitive, enabled, expected) in [
            (ClipboardKind::Text,true,true,true),
            (ClipboardKind::Text,true,false,false),
            (ClipboardKind::Text,false,true,false),
            (ClipboardKind::Image,true,true,false),
        ] {
            let mut summary = Some("secret!!".to_owned());
            assert_eq!(redact_list_summary(&mut summary,kind,sensitive,enabled),expected);
            assert_eq!(summary.as_deref(), Some(if expected {"********"} else {"secret!!"}));
        }
        let mut absent = None;
        assert!(redact_list_summary(&mut absent, ClipboardKind::Text, true, true));
        assert_eq!(absent,None);
    }

    #[test]
    fn exact_existing_mask_unicode_and_multiline() {
        assert_eq!(mask_sensitive_text("abcd1234xyz\nshort"),"abcd***4xyz\n*****");
        assert_eq!(mask_sensitive_text(""),"");
        assert_eq!(mask_sensitive_text("secret"),"******");
    }
}
