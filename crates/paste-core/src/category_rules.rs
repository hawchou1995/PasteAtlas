//! Bounded, local regular-expression categorization. Compile at configuration changes only.

use regex::{Regex, RegexBuilder};

use crate::ClipboardKind;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CategoryRule {
    pub name: String,
    pub pattern: String,
    pub group_id: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleError(String);
impl std::fmt::Display for RuleError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str(&self.0) }
}
impl std::error::Error for RuleError {}
type Result<T> = std::result::Result<T, RuleError>;

/// The host projects only the fields needed for categorization.
#[derive(Clone, Copy)]
pub struct RuleCandidate<'a> {
    pub kind: ClipboardKind,
    pub is_sensitive: bool,
    pub has_group: bool,
    pub search_text: Option<&'a str>,
}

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
        item: RuleCandidate<'a>,
    ) -> impl Iterator<Item = &'a str> + 'a {
        let text = if item.kind != ClipboardKind::Text
            || item.is_sensitive
            || item.has_group
        {
            None
        } else {
            item.search_text
                .filter(|text| text.len() <= MAX_MATCH_BYTES)
        };
        let rules = if text.is_some() { self.0.as_slice() } else { &[] };
        rules.iter()
            .filter(move |(_, _, regex)| text.is_some_and(|text| regex.is_match(text)))
            .map(|(_, group, _)| group.as_str())
    }
}

fn invalid(message: &str) -> RuleError { RuleError(message.to_owned()) }

#[cfg(test)]
mod tests {
    use super::*;
    fn rule(pattern: &str, group: &str, enabled: bool) -> CategoryRule {
        CategoryRule { name: group.into(), pattern: pattern.into(), group_id: group.into(), enabled }
    }
    #[test]
    fn preserve_priority_and_validation() {
        let rules = CompiledRules::compile(&[rule(".*", "disabled", false), rule(r"^PA-\d+$", "parts", true), rule("PA", "other", true)]).unwrap();
        assert_eq!(rules.first_match("PA-123").unwrap(), Some(1));
        assert_eq!(rules.first_match("nothing").unwrap(), None);
        assert!(rules.first_match(&"x".repeat(MAX_MATCH_BYTES+1)).is_err());
        assert!(CompiledRules::compile(&[rule("(", "bad", false)]).is_err());
        assert!(CompiledRules::compile(&[rule(&"x".repeat(MAX_PATTERN_BYTES+1), "bad", true)]).is_err());
        assert!(CompiledRules::compile(&vec![rule("x", "g", true); MAX_RULES+1]).is_err());
    }
    #[test]
    fn candidate_privacy_and_lazy_order() {
        let rules = CompiledRules::compile(&[rule("^PA-", "first", true), rule("123", "second", true)]).unwrap();
        let candidate = RuleCandidate { kind: ClipboardKind::Text, is_sensitive: false, has_group: false, search_text: Some("PA-123") };
        assert_eq!(rules.matching_groups(candidate).collect::<Vec<_>>(), ["first", "second"]);
        assert!(rules.matching_groups(RuleCandidate { has_group: true, ..candidate }).next().is_none());
        assert!(rules.matching_groups(RuleCandidate { is_sensitive: true, ..candidate }).next().is_none());
        assert!(rules.matching_groups(RuleCandidate { kind: ClipboardKind::Image, ..candidate }).next().is_none());
        assert!(rules.matching_groups(RuleCandidate { search_text: None, ..candidate }).next().is_none());
        let long = "x".repeat(MAX_MATCH_BYTES+1);
        assert!(rules.matching_groups(RuleCandidate { search_text: Some(&long), ..candidate }).next().is_none());
    }
    #[test]
    fn category_rule_serialization_remains_compatible() {
        let value = serde_json::to_value(rule("^PA-", "parts", true)).unwrap();
        assert_eq!(value, serde_json::json!({"name":"parts","pattern":"^PA-","groupId":"parts","enabled":true}));
        assert!(serde_json::from_value::<CategoryRule>(value).is_ok());
    }
}
