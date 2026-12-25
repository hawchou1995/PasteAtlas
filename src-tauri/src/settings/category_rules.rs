//! Tauri host adapter for the shared local category-rule engine.
use crate::core::{AppError, Result};
use crate::db::models::ClipboardItem;
use paste3000_core::category_rules::{self as shared, CategoryRule, RuleCandidate};

#[derive(Default)]
pub struct CompiledRules(shared::CompiledRules);

impl CompiledRules {
    pub fn compile(rules: &[CategoryRule]) -> Result<Self> {
        shared::CompiledRules::compile(rules).map(Self).map_err(|e| AppError::Other(anyhow::Error::new(e)))
    }
    pub fn first_match(&self, sample: &str) -> Result<Option<usize>> {
        self.0.first_match(sample).map_err(|e| AppError::Other(anyhow::Error::new(e)))
    }
    pub fn matching_groups<'a>(&'a self, item: &'a ClipboardItem) -> impl Iterator<Item = &'a str> + 'a {
        self.0.matching_groups(RuleCandidate { kind: item.kind, is_sensitive: item.is_sensitive, has_group: item.group_id.is_some(), search_text: item.search_text.as_deref() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use paste3000_core::category_rules::{MAX_RULES, MAX_PATTERN_BYTES, MAX_MATCH_BYTES};
    use crate::db::models::ClipboardKind;
    use crate::clipboard::{build_item, ClipboardPayload, ImageStore, TextPayload};

    fn rule(pattern: &str, group: &str, enabled: bool) -> CategoryRule {
        CategoryRule { name: group.into(), pattern: pattern.into(), group_id: group.into(), enabled }
    }

    #[test]
    fn compile_and_preview_order_and_validation() {
        let rules = CompiledRules::compile(&[
            rule(".*", "disabled", false),
            rule(r"^PA-\d+$", "parts", true),
            rule("PA", "other", true),
        ]).unwrap();
        assert_eq!(rules.first_match("PA-123").unwrap(), Some(1));
        assert_eq!(rules.first_match("nothing").unwrap(), None);
        assert!(rules.first_match(&"x".repeat(MAX_MATCH_BYTES + 1)).is_err());
        assert!(CompiledRules::compile(&[rule("(", "bad", false)]).is_err());
        assert!(CompiledRules::compile(&[rule(&"x".repeat(MAX_PATTERN_BYTES + 1), "bad", true)]).is_err());
        assert!(CompiledRules::compile(&vec![rule("x", "g", true); MAX_RULES + 1]).is_err());
    }

    #[test]
    fn capture_matching_respects_privacy_manual_groups_and_bounds() {
        let rules = CompiledRules::compile(&[rule("^PA-", "first", true), rule("123", "second", true)]).unwrap();
        let temp = std::env::temp_dir().join(format!("pasteatlas-category-test-{}", uuid::Uuid::new_v4()));
        let store = ImageStore::for_test(temp);
        let payload = ClipboardPayload::Text(TextPayload { text: "PA-123".into(), html: None, rtf: None });
        let mut item = build_item(&store, &payload).unwrap().unwrap();
        assert_eq!(rules.matching_groups(&item).collect::<Vec<_>>(), ["first", "second"]);
        item.group_id = Some("manual".into());
        assert!(rules.matching_groups(&item).next().is_none());
        item.group_id = None;
        item.is_sensitive = true;
        assert!(rules.matching_groups(&item).next().is_none());
        item.is_sensitive = false;
        item.search_text = Some("PA-".to_owned() + &"x".repeat(MAX_MATCH_BYTES));
        assert!(rules.matching_groups(&item).next().is_none());
        item.kind = ClipboardKind::Files;
        item.search_text = Some("PA-123".to_owned());
        assert!(rules.matching_groups(&item).next().is_none());
    }
}
