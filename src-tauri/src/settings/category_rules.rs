//! Bounded, local regular-expression categorization. Compile at configuration changes only.

use regex::{Regex, RegexBuilder};

use super::CategoryRule;
use crate::core::{AppError, Result};
use crate::db::models::{ClipboardItem, ClipboardKind};

pub const MAX_RULES: usize = 32;
pub const MAX_PATTERN_BYTES: usize = 512;
pub const MAX_MATCH_BYTES: usize = 16 * 1024;

#[derive(Default)]
pub struct CompiledRules(Vec<(usize, String, Regex)>);

impl CompiledRules {
    pub fn compile(rules: &[CategoryRule]) -> Result<Self> {
        if rules.len() > MAX_RULES {
            return Err(invalid("too many category rules (maximum 32)"));
        }
        let mut compiled = Vec::new();
        for (index, rule) in rules.iter().enumerate() {
            if rule.name.trim().is_empty()
                || rule.name.chars().count() > 32
                || rule.group_id.trim().is_empty()
                || rule.group_id.len() > 128
                || rule.pattern.trim().is_empty()
                || rule.pattern.len() > MAX_PATTERN_BYTES
            {
                return Err(invalid(&format!(
                    "invalid name, category or pattern length in rule {}",
                    index + 1
                )));
            }
            // Validate disabled rules too (so enabling them never silently fails).
            // Bound compile memory/automaton cache; unsupported syntax fails at save/preview.
            let regex = RegexBuilder::new(&rule.pattern)
                .size_limit(128 * 1024)
                .dfa_size_limit(256 * 1024)
                .nest_limit(64)
                .build()
                .map_err(|_| invalid(&format!("invalid or too complex regex in rule {}", index + 1)))?;
            if rule.enabled {
                compiled.push((index, rule.group_id.clone(), regex));
            }
        }
        Ok(Self(compiled))
    }

    pub fn first_match(&self, sample: &str) -> Result<Option<usize>> {
        if sample.len() > MAX_MATCH_BYTES {
            return Err(invalid("category rule sample exceeds 16 KiB"));
        }
        Ok(self
            .0
            .iter()
            .find(|(_, _, regex)| regex.is_match(sample))
            .map(|(index, _, _)| *index))
    }

    /// Match the plain search representation of accepted new text only. Do not truncate
    /// long text (doing so would change the meaning of anchors). Never inspect marked secrets.
    /// Iterate lazily in priority order: stop after the first target that still exists.
    pub fn matching_groups<'a>(
        &'a self,
        item: &'a ClipboardItem,
    ) -> impl Iterator<Item = &'a str> + 'a {
        let text = if item.kind != ClipboardKind::Text
            || item.is_sensitive
            || item.group_id.is_some()
        {
            None
        } else {
            item.search_text
                .as_deref()
                .filter(|text| text.len() <= MAX_MATCH_BYTES)
        };
        let rules = if text.is_some() { self.0.as_slice() } else { &[] };
        rules.iter()
            .filter(move |(_, _, regex)| text.is_some_and(|text| regex.is_match(text)))
            .map(|(_, group, _)| group.as_str())
    }
}

fn invalid(message: &str) -> AppError {
    AppError::Other(anyhow::anyhow!("{message}"))
}

#[cfg(test)]
mod tests {
    use super::*;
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
