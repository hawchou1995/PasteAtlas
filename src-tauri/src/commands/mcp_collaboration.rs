use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::OnceLock,
};

use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use tauri::{path::BaseDirectory, AppHandle, Manager, State, WebviewWindow};

use crate::{
    clipboard::contains_secret,
    core::{paths, Result},
    db::DatabaseState,
    settings::{CategoryRule, CompiledRules, SettingsStore},
};

const SHARE: &str = "share.json";
const PENDING: &str = "proposal.json";
const SHARE_FORMAT: &str = "pasteatlas.mcp-share.v1";
const PROPOSAL_FORMAT: &str = "pasteatlas.mcp-proposal.v1";
const TTL_MS: i64 = 10 * 60 * 1000;
const MAX_BYTES: usize = 64 * 1024;
const MAX_ITEMS: usize = 8;
const MAX_ITEM_BYTES: usize = 512;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SharedGroup {
    id: String,
    name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SharedItem {
    id: String,
    group_id: String,
    kind: SharedKind,
    text: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
enum SharedKind { Text, ImageOcr }

/// Native review-only row identity; never serialized into the Agent grant.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReviewedItem {
    item: SharedItem,
    content_hash: String,
    source_id: String,
}

#[derive(sqlx::FromRow)]
struct Candidate {
    id: String,
    group_id: String,
    text: String,
    kind: String,
    content_hash: String,
    source_id: String,
    source_name: String,
}

impl Candidate {
    fn review(self, excluded: &[String], allow_ocr: bool) -> Option<ReviewedItem> {
        let kind = match self.kind.as_str() {
            "text" => SharedKind::Text,
            "image" if allow_ocr && crate::ocr::safe_text(&self.text) => SharedKind::ImageOcr,
            _ => return None,
        };
        if !safe_text(&self.text) || !safe_source(&self.source_id, &self.source_name, excluded) {
            return None;
        }
        Some(ReviewedItem {
            item: SharedItem { id: self.id, group_id: self.group_id, kind, text: self.text },
            content_hash: self.content_hash,
            source_id: self.source_id,
        })
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Share {
    format: String,
    grant_id: String,
    expires_at: i64,
    app_version: String,
    groups: Vec<SharedGroup>,
    items: Vec<SharedItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase", deny_unknown_fields)]
enum Action {
    CreateGroup { name: String },
    RenameGroup { group_id: String, name: String },
    MoveItems { item_ids: Vec<String>, group_id: String },
    CategoryRule { group_id: String, name: String, pattern: String },
    Theme { name: String, css: String },
    ExtensionPack { manifest: serde_json::Value },
    Plugin { name: String, version: String, plugin_kind: String, description: String },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Proposal {
    format: String,
    id: String,
    grant_id: String,
    created_at: i64,
    action: Action,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProposalReview {
    proposal: Proposal,
    items: Vec<SharedItem>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareSetup {
    expires_at: i64,
    command: String,
    args: Vec<String>,
}

fn denied() -> crate::core::AppError {
    anyhow::anyhow!("No current approved MCP share or valid proposal").into()
}

fn require_preference(window: &WebviewWindow) -> Result<()> {
    if window.label() != crate::window::PREFERENCE_WINDOW_LABEL {
        return Err(denied());
    }
    Ok(())
}

/// Session files live beside, not under, the managed dev/prod data root (which can be backed up).
pub(crate) fn session_root(app: &AppHandle) -> Result<PathBuf> {
    let bootstrap = paths::bootstrap_dir(app)?;
    let parent = bootstrap.parent().ok_or_else(denied)?;
    let env = bootstrap.file_name().and_then(|x| x.to_str()).ok_or_else(denied)?;
    if !matches!(env, "dev" | "prod") { return Err(denied()); }
    Ok(parent.join(format!("mcp-session-{env}")).join("mcp-collaboration"))
}

fn directory(app: &AppHandle, create: bool) -> Result<PathBuf> {
    let root = session_root(app)?;
    if create && !root.exists() {
        fs::create_dir_all(&root).map_err(|_| denied())?;
    }
    let meta = fs::symlink_metadata(&root).map_err(|_| denied())?;
    if !meta.is_dir() || meta.file_type().is_symlink() {
        return Err(denied());
    }
    #[cfg(unix)]
    if create {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).map_err(|_| denied())?;
    }
    Ok(root)
}

fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn uuid(value: &str) -> bool {
    value.len() == 36 && uuid::Uuid::parse_str(value).is_ok()
}

fn safe_name(value: &str) -> bool {
    let len = value.chars().count();
    let lower = value.to_lowercase();
    let labeled = lower.split([':', '=', '：']).next()
        .is_some_and(|label| ["password", "passwd", "secret", "token", "otp", "verification code", "密码", "验证码"].iter().any(|word| label.trim().contains(*word)))
        && lower.contains([':', '=', '：']);
    (1..=32).contains(&len)
        && value.trim() == value
        && !value.chars().any(char::is_control)
        && !contains_secret(value)
        && !labeled
        && !(value.len() >= 4 && value.len() <= 8 && value.chars().all(|c| c.is_ascii_digit()))
}

fn bounded(value: &str, max: usize) -> bool {
    !value.trim().is_empty() && value.len() <= max && !value.contains('\0')
}

pub(crate) fn sync_safe_text(value: &str) -> bool { safe_text(value) }

fn safe_text(value: &str) -> bool {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    if !bounded(value, MAX_ITEM_BYTES) || contains_secret(value) {
        return false;
    }
    !RE.get_or_init(|| regex::Regex::new(
        r"(?i)[\x00-\x08\x0b\x0c\x0e-\x1f\x7f\x{200b}-\x{200f}\x{202a}-\x{202e}\x{2060}-\x{206f}\x{feff}]|\b\d{4,8}\b|\b(?:otp|verification code|one[ -]?time|passcode|password|passwd|secret|token|api[ _-]?key|bearer|cookie|authorization|recovery code|pin)\b|验证码|密码|口令|密钥|凭据|authorization|-----BEGIN|\b(?:sk-|ghp_|github_pat_|AKIA|ASIA|xox[baprs]-)[A-Za-z0-9_-]{8,}|\beyJ[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+"
    ).expect("fixed safe preview pattern")).is_match(value)
}

fn safe_source(id: &str, name: &str, excluded: &[String]) -> bool {
    if id.trim().is_empty() || name.trim().is_empty() || excluded.iter().any(|x| x.eq_ignore_ascii_case(id)) {
        return false;
    }
    let combined = format!("{} {}", id.to_lowercase(), name.to_lowercase());
    !["password", "keepass", "bitwarden", "1password", "lastpass", "dashlane", "enpass", "nordpass", "keeper", "roboform", "proton pass", "protonpass", "keychain", "credential", "authenticator", "authy", "密码", "口令", "凭据"]
        .iter().any(|word| combined.contains(*word))
}

// SQLx 0.9 only accepts audited static strings; keep the shared predicates
// identical across preview, grant revalidation and transactional moves.
macro_rules! safe_candidates {
    ($suffix:literal) => {
        concat!("SELECT c.id, c.group_id, CASE WHEN c.kind = 'text' THEN c.content ELSE c.search_text END AS text,
    c.kind, c.content_hash, a.id AS source_id, a.name AS source_name
    FROM clipboard_items c
    INNER JOIN clipboard_groups g ON g.id = c.group_id AND g.is_hidden = 0
    INNER JOIN clipboard_apps a ON a.id = c.source_app_id
    WHERE c.is_sensitive = 0 AND ((c.kind = 'text' AND c.sub_kind IS NULL
        AND length(CAST(c.content AS BLOB)) BETWEEN 1 AND 512)
        OR (? AND c.kind = 'image' AND length(CAST(c.search_text AS BLOB)) BETWEEN 1 AND 512))", $suffix)
    };
}
const SAFE_BY_ID: &str = safe_candidates!(" AND c.id = ?");
const SAFE_BY_GROUP: &str = safe_candidates!(" AND c.group_id = ? ORDER BY c.updated_at DESC LIMIT 20");

fn ocr_enabled(settings: &crate::settings::Settings) -> bool {
    settings.clipboard.capture.image && settings.clipboard.capture.image_ocr
}

fn excluded_sources(app: &AppHandle) -> Vec<String> {
    app.state::<SettingsStore>().snapshot().clipboard.filters.excluded_app_ids
}

async fn selected_item(pool: &SqlitePool, id: &str, excluded: &[String], allow_ocr: bool) -> Result<ReviewedItem> {
    sqlx::query_as::<_, Candidate>(SAFE_BY_ID).bind(allow_ocr).bind(id).fetch_optional(pool).await
        .map_err(|_| denied())?.and_then(|row| row.review(excluded, allow_ocr)).ok_or_else(denied)
}

/// One-shot cloud snapshot preparation: only the same reviewed, current, plain text.
pub(crate) async fn reviewed_sync_items(
    app: &AppHandle, pool: &SqlitePool, items: &[ReviewedItem],
) -> Result<Vec<String>> {
    if items.is_empty() || items.len() > MAX_ITEMS
        || items.iter().map(|row| &row.item.id).collect::<std::collections::HashSet<_>>().len() != items.len() {
        return Err(denied());
    }
    let settings = app.state::<SettingsStore>().snapshot();
    let excluded = &settings.clipboard.filters.excluded_app_ids;
    for row in items {
        if row.item.kind != SharedKind::Text || !uuid(&row.item.id)
            || selected_item(pool, &row.item.id, excluded, false).await? != *row {
            return Err(denied());
        }
    }
    app.state::<SettingsStore>().with_current(|current| {
        if excluded != &current.clipboard.filters.excluded_app_ids {
            return Err(denied());
        }
        Ok(items.iter().map(|row| row.item.text.clone()).collect())
    })
}

/// Review candidates in the user's chosen group, never an external agent query.
/// Unknown sources, rich text, hidden or marked-sensitive items are excluded before display.
#[tauri::command]
pub async fn mcp_preview_items(
    app: AppHandle, window: WebviewWindow, db: State<'_, DatabaseState>, group_id: String,
) -> Result<Vec<ReviewedItem>> {
    require_preference(&window)?;
    if !uuid(&group_id) { return Err(denied()); }
    let settings = app.state::<SettingsStore>().snapshot();
    let allow_ocr = ocr_enabled(&settings);
    let excluded = &settings.clipboard.filters.excluded_app_ids;
    let rows = sqlx::query_as::<_, Candidate>(SAFE_BY_GROUP).bind(allow_ocr).bind(group_id).fetch_all(&db.pool().await).await
        .map_err(|_| denied())?;
    // If settings changed while the query was running, fail closed rather than display old candidates.
    let current = app.state::<SettingsStore>().snapshot();
    if allow_ocr != ocr_enabled(&current) || excluded != &current.clipboard.filters.excluded_app_ids {
        return Err(denied());
    }
    Ok(rows.into_iter().filter_map(|row| row.review(excluded, allow_ocr)).collect())
}
fn read_fixed<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    let before = fs::symlink_metadata(path).map_err(|_| denied())?;
    if !before.is_file() || before.file_type().is_symlink() || before.len() > MAX_BYTES as u64 {
        return Err(denied());
    }
    let mut bytes = Vec::new();
    let file = fs::File::open(path).map_err(|_| denied())?;
    if !file.metadata().map_err(|_| denied())?.is_file() {
        return Err(denied());
    }
    file.take((MAX_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| denied())?;
    if bytes.len() > MAX_BYTES {
        return Err(denied());
    }
    serde_json::from_slice(&bytes).map_err(|_| denied())
}

fn remove_slot(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err(denied()),
    }
}

fn stable_version(value: &str) -> bool {
    value.split('.').count() == 3
        && value.split('.').all(|p| !p.is_empty() && p.len() <= 6 && p.bytes().all(|c| c.is_ascii_digit()))
}

/// Review-only envelope check. The helper validates the canonical manifest.
/// No native application is available until a complete independent native validator exists.
fn inert_pack(manifest: &serde_json::Value) -> bool {
    let Some(obj) = manifest.as_object() else { return false; };
    let keys = ["format", "id", "name", "version", "compatibility", "kind", "permissions", "payload"];
    obj.len() == keys.len() && keys.iter().all(|k| obj.contains_key(*k))
        && obj.get("format").and_then(|v| v.as_str()) == Some("paste3000.pack.v1")
        && obj.get("kind").and_then(|v| v.as_str()).is_some_and(|kind| matches!(kind, "theme" | "category-rules" | "text-transform" | "workflow"))
        && serde_json::to_vec(manifest).is_ok_and(|bytes| bytes.len() <= 32 * 1024)
}
fn validate_share(share: &Share, current: i64) -> Result<()> {
    if share.format != SHARE_FORMAT
        || !uuid(&share.grant_id)
        || share.expires_at <= current
        || share.expires_at > current + TTL_MS
        || !stable_version(&share.app_version)
        || share.groups.len() > 32
        || share.groups.iter().any(|g| !uuid(&g.id) || !safe_name(&g.name))
        || share.items.len() > MAX_ITEMS
        || share.items.iter().any(|item| !uuid(&item.id) || !safe_text(&item.text) || (item.kind == SharedKind::ImageOcr && !crate::ocr::safe_text(&item.text))
            || !share.groups.iter().any(|g| g.id == item.group_id))
        || share.items.iter().map(|item| &item.id).collect::<std::collections::HashSet<_>>().len() != share.items.len()
    {
        return Err(denied());
    }
    Ok(())
}

fn validate_proposal(p: &Proposal, s: &Share, current: i64) -> Result<()> {
    validate_share(s, current)?;
    if p.format != PROPOSAL_FORMAT || !uuid(&p.id) || p.grant_id != s.grant_id
        || p.created_at > current || p.created_at < current - TTL_MS
    {
        return Err(denied());
    }
    let shared = |id: &str| s.groups.iter().any(|g| g.id == id);
    let valid = match &p.action {
        Action::CreateGroup { name } => safe_name(name),
        Action::RenameGroup { group_id, name } => shared(group_id) && safe_name(name),
        Action::MoveItems { item_ids, group_id } => {
            shared(group_id) && (1..=MAX_ITEMS).contains(&item_ids.len())
                && item_ids.iter().collect::<std::collections::HashSet<_>>().len() == item_ids.len()
                && item_ids.iter().all(|id| s.items.iter().any(|item| item.kind == SharedKind::Text && &item.id == id && &item.group_id != group_id))
        }
        Action::CategoryRule { group_id, name, pattern } => {
            shared(group_id) && safe_name(name) && bounded(pattern, 512)
                && CompiledRules::compile(&[CategoryRule {
                    name: name.clone(),
                    group_id: group_id.clone(),
                    pattern: pattern.clone(),
                    enabled: true,
                }]).is_ok()
        }
        // These are inert drafts, never applied by this module.
        Action::Theme { name, css } => safe_name(name) && bounded(css, 4096),
        Action::ExtensionPack { manifest } => inert_pack(manifest),
        Action::Plugin { name, version, plugin_kind, description } => {
            safe_name(name)
                && version.split('.').count() == 3
                && version.split('.').all(|p| !p.is_empty() && p.len() <= 6 && p.bytes().all(|c| c.is_ascii_digit()))
                && matches!(plugin_kind.as_str(), "theme" | "categoryRules" | "textTransform" | "workflow")
                && bounded(description, 512)
        }
    };
    if !valid {
        return Err(denied());
    }
    Ok(())
}

/// Explicit selection only: compare each reviewed text against a current safe database row.
#[tauri::command]
pub async fn mcp_publish_share(
    app: AppHandle,
    window: WebviewWindow,
    db: State<'_, DatabaseState>,
    expected_groups: Vec<SharedGroup>,
    items: Vec<ReviewedItem>,
) -> Result<ShareSetup> {
    require_preference(&window)?;
    let group_ids: Vec<_> = expected_groups.iter().map(|g| g.id.clone()).collect();
    if group_ids.len() > 32 || expected_groups.iter().any(|g| !uuid(&g.id) || !safe_name(&g.name)) {
        return Err(denied());
    }
    let groups = crate::db::groups::list_groups(&db.pool().await).await?;
    let selected: Vec<_> = groups
        .into_iter()
        .filter(|g| group_ids.contains(&g.id) && !g.is_hidden && safe_name(&g.name))
        .map(|g| SharedGroup { id: g.id, name: g.name })
        .collect();
    if selected.len() != group_ids.len() || !expected_groups.iter().all(|g| selected.contains(g)) {
        return Err(denied());
    }
    if items.len() > MAX_ITEMS || items.iter().map(|item| &item.item.id).collect::<std::collections::HashSet<_>>().len() != items.len() {
        return Err(denied());
    }
    let settings = app.state::<SettingsStore>().snapshot();
    let allow_ocr = ocr_enabled(&settings);
    let excluded = &settings.clipboard.filters.excluded_app_ids;
    let pool = db.pool().await;
    for reviewed in &items {
        let item = &reviewed.item;
        if !uuid(&item.id) || !safe_text(&item.text) || !group_ids.contains(&item.group_id)
            || selected_item(&pool, &item.id, excluded, allow_ocr).await? != *reviewed {
            return Err(denied());
        }
    }
    // Serialize grant publication with privacy-setting changes. No async work under this lock.
    app.state::<SettingsStore>().with_current(|current| {
        if allow_ocr != ocr_enabled(current) || excluded != &current.clipboard.filters.excluded_app_ids {
            return Err(denied());
        }
        let root = directory(&app, true)?;
        // Replacing a grant invalidates all pending requests rather than carrying them to a new scope.
        remove_slot(&root.join(SHARE))?;
        remove_slot(&root.join(PENDING))?;
        let share = Share {
            format: SHARE_FORMAT.to_owned(),
            grant_id: uuid::Uuid::new_v4().to_string(),
            expires_at: now() + TTL_MS,
            app_version: app.package_info().version.to_string(),
            groups: selected,
            items: items.into_iter().map(|reviewed| reviewed.item).collect(),
        };
        let helper = app
            .path()
            .resolve("mcp/pasteatlas-collaboration.mjs", BaseDirectory::Resource)
            .map_err(|_| denied())?;
        if !helper.is_file() {
            return Err(denied());
        }
        let mut file = tempfile::NamedTempFile::new_in(&root).map_err(|_| denied())?;
        file.write_all(&serde_json::to_vec(&share).map_err(|_| denied())?).map_err(|_| denied())?;
        file.persist_noclobber(root.join(SHARE)).map_err(|_| denied())?;
        let expire_root = root.clone();
        let expire_id = share.grant_id.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(TTL_MS as u64)).await;
            if let Ok(current) = read_fixed::<Share>(&expire_root.join(SHARE)) {
                if current.grant_id == expire_id && current.expires_at <= now() {
                    let _ = remove_slot(&expire_root.join(SHARE));
                    let _ = remove_slot(&expire_root.join(PENDING));
                }
            }
        });
        Ok(ShareSetup {
            expires_at: share.expires_at,
            command: "node".into(),
            args: vec![helper.to_string_lossy().into_owned(), root.to_string_lossy().into_owned()],
        })
    })
}

/// Review only. Inert proposal data is never executed or applied here.
#[tauri::command]
pub fn mcp_read_proposal(app: AppHandle, window: WebviewWindow) -> Result<Option<ProposalReview>> {
    require_preference(&window)?;
    let root = directory(&app, false)?;
    let share: Share = read_fixed(&root.join(SHARE))?;
    validate_share(&share, now())?;
    if !root.join(PENDING).exists() {
        return Ok(None);
    }
    let p: Proposal = read_fixed(&root.join(PENDING))?;
    validate_proposal(&p, &share, now())?;
    let items = if let Action::MoveItems { item_ids, .. } = &p.action {
        share.items.into_iter().filter(|item| item_ids.contains(&item.id)).collect()
    } else { Vec::new() };
    Ok(Some(ProposalReview { proposal: p, items }))
}

/// Consume only the exact reviewed proposal, never a subsequently changed queue entry.
#[tauri::command]
pub fn mcp_finish_proposal(app: AppHandle, window: WebviewWindow, expected: Proposal) -> Result<()> {
    require_preference(&window)?;
    let root = directory(&app, false)?;
    let share: Share = read_fixed(&root.join(SHARE))?;
    let p: Proposal = read_fixed(&root.join(PENDING))?;
    validate_proposal(&p, &share, now())?;
    if p != expected {
        return Err(denied());
    }
    remove_slot(&root.join(PENDING))
}

/// Move the reviewed items transactionally with the same group-assignment semantics as the
/// desktop move command. Reject stale content/group/source/privacy state; no partial moves.
async fn apply_shared_moves(
    pool: &SqlitePool, s: &Share, ids: &[String], target: &str, excluded: &[String],
) -> Result<()> {
    let expected_name = |id: &str| s.groups.iter().find(|g| g.id == id).map(|g| g.name.as_str());
    let mut tx = pool.begin().await.map_err(|_| denied())?;
    let actual_target = sqlx::query_scalar::<_, String>(
        "SELECT name FROM clipboard_groups WHERE id = ? AND is_hidden = 0")
        .bind(target).fetch_optional(&mut *tx).await.map_err(|_| denied())?;
    if actual_target.as_deref() != expected_name(target) || actual_target.is_none() {
        return Err(denied());
    }
    for id in ids {
        let expected = s.items.iter().find(|item| &item.id == id).ok_or_else(denied)?;
        let source = sqlx::query_scalar::<_, String>(
            "SELECT name FROM clipboard_groups WHERE id = ? AND is_hidden = 0")
            .bind(&expected.group_id).fetch_optional(&mut *tx).await.map_err(|_| denied())?;
        if source.as_deref() != expected_name(&expected.group_id) || source.is_none() {
            return Err(denied());
        }
        let candidate = sqlx::query_as::<_, Candidate>(SAFE_BY_ID).bind(false).bind(id).fetch_optional(&mut *tx).await
            .map_err(|_| denied())?.ok_or_else(denied)?;
        let source_id = candidate.source_id.clone();
        if candidate.review(excluded, false).as_ref().map(|reviewed| &reviewed.item) != Some(expected) {
            return Err(denied());
        }
        let result = sqlx::query("UPDATE clipboard_items SET group_id = ?
            WHERE id = ? AND group_id = ? AND kind = 'text' AND sub_kind IS NULL
                AND is_sensitive = 0 AND content = ? AND source_app_id = ?")
            .bind(target).bind(id).bind(&expected.group_id).bind(&expected.text).bind(source_id)
            .execute(&mut *tx).await.map_err(|_| denied())?;
        if result.rows_affected() != 1 {
            return Err(denied());
        }
    }
    tx.commit().await.map_err(|_| denied())?;
    Ok(())
}

fn consume_move_grant(root: &Path) -> Result<()> {
    // Remove the share first. Any pending-file cleanup failure leaves no grant
    // for the helper or native commands to reuse.
    fs::remove_file(root.join(SHARE)).map_err(|_| denied())?;
    remove_slot(&root.join(PENDING))
}

/// Native review UI calls only after an explicit native confirmation dialog.
#[tauri::command]
pub async fn mcp_apply_move(
    app: AppHandle, window: WebviewWindow, db: State<'_, DatabaseState>, expected: Proposal,
) -> Result<()> {
    require_preference(&window)?;
    let root = directory(&app, false)?;
    let share: Share = read_fixed(&root.join(SHARE))?;
    let p: Proposal = read_fixed(&root.join(PENDING))?;
    validate_proposal(&p, &share, now())?;
    if p != expected { return Err(denied()); }
    let Action::MoveItems { item_ids, group_id } = &p.action else { return Err(denied()); };
    // The reviewed snapshot is single-use for moves. Revoke before the database
    // transaction, so cleanup errors cannot misreport an already committed move.
    // A stale or failed move also requires a fresh share.
    consume_move_grant(&root)?;
    apply_shared_moves(&db.pool().await, &share, item_ids, group_id, &excluded_sources(&app)).await
}
#[tauri::command]
pub fn mcp_revoke_share(app: AppHandle, window: WebviewWindow) -> Result<()> {
    require_preference(&window)?;
    revoke_local_share(&app)
}

/// Revoke a previous process grant at startup, and discard it on controlled exit.
pub fn revoke_local_share(app: &AppHandle) -> Result<()> {
    revoke_share_at(&session_root(app)?)
}

pub(crate) fn revoke_share_at(root: &Path) -> Result<()> {
    match fs::symlink_metadata(root) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(_) => return Err(denied()),
        Ok(meta) if !meta.is_dir() || meta.file_type().is_symlink() => return Err(denied()),
        Ok(_) => (),
    }
    // Grant is removed first, so a race can at worst leave an inert, stale pending file.
    remove_slot(&root.join(SHARE))?;
    remove_slot(&root.join(PENDING))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (Share, Proposal) {
        let g = uuid::Uuid::new_v4().to_string();
        let s = Share {
            format: SHARE_FORMAT.into(),
            grant_id: uuid::Uuid::new_v4().to_string(),
            expires_at: 60_000,
            app_version: "0.4.0".into(),
            groups: vec![SharedGroup { id: g.clone(), name: "Synthetic group".into() }],
            items: vec![],
        };
        let p = Proposal {
            format: PROPOSAL_FORMAT.into(),
            id: uuid::Uuid::new_v4().to_string(),
            grant_id: s.grant_id.clone(),
            created_at: 100,
            action: Action::RenameGroup { group_id: g, name: "Updated group".into() },
        };
        (s, p)
    }

    #[test]
    fn grant_scope_and_expiry() {
        let (mut s, p) = fixture();
        assert!(validate_proposal(&p, &s, 100).is_ok());
        assert!(validate_proposal(&p, &s, 60_000).is_err());
        s.groups.clear();
        assert!(validate_proposal(&p, &s, 100).is_err());
    }

    #[test]
    fn rules_are_compiled_locally_and_secret_group_names_denied() {
        let (s, mut p) = fixture();
        let group_id = s.groups[0].id.clone();
        p.action = Action::CategoryRule { group_id, name: "Part".into(), pattern: "(".into() };
        assert!(validate_proposal(&p, &s, 100).is_err());
        assert!(!safe_name("123456"));
        assert!(!safe_name("password: abc123"));
    }

    #[test]
    fn conservative_text_and_source_filters() {
        assert!(safe_text("Synthetic part note"));
        for value in ["OTP code: 123456", "password: synthetic", "example 123456", "token info", "验证码", "abc\u{202e}def"] {
            assert!(!safe_text(value), "{value}");
        }
        assert!(!safe_source("app.keepass", "KeePass", &[]));
        assert!(!safe_source("test.editor", "Synthetic editor", &["TEST.EDITOR".into()]));
        assert!(!safe_source("", "", &[]));
        assert!(safe_source("test.editor", "Synthetic editor", &[]));
    }

    #[test]
    fn move_grant_is_consumed_even_when_pending_cleanup_fails() {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join(SHARE), b"synthetic grant").unwrap();
        // A directory cannot be removed by remove_file, simulating cleanup failure.
        fs::create_dir(root.path().join(PENDING)).unwrap();
        assert!(consume_move_grant(root.path()).is_err());
        assert!(!root.path().join(SHARE).exists());
        fs::remove_dir(root.path().join(PENDING)).unwrap();
        fs::write(root.path().join(SHARE), b"synthetic grant").unwrap();
        fs::write(root.path().join(PENDING), b"synthetic proposal").unwrap();
        assert!(consume_move_grant(root.path()).is_ok());
        assert!(!root.path().join(SHARE).exists());
        assert!(!root.path().join(PENDING).exists());
        assert!(consume_move_grant(root.path()).is_err());
    }

    #[tokio::test]
    async fn saved_ocr_preview_requires_enabled_safe_current_image() {
        let pool = crate::db::test_support::memory_pool().await;
        let (s, _) = fixture();
        let g = &s.groups[0];
        sqlx::query("INSERT INTO clipboard_groups(id,name,icon,created_at,updated_at)
            VALUES(?,?, 'folder','2026-01-01T00:00:00Z','2026-01-01T00:00:00Z')")
            .bind(&g.id).bind(&g.name).execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO clipboard_apps(id,name,platform,created_at,updated_at)
            VALUES('test.editor','Synthetic editor','windows','2026-01-01T00:00:00Z','2026-01-01T00:00:00Z')")
            .execute(&pool).await.unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        sqlx::query("INSERT INTO clipboard_items(id,kind,group_id,source_app_id,content,content_hash,search_text,platform,created_at,updated_at)
            VALUES(?,'image',?,'test.editor','synthetic.png','synthetic-hash','Synthetic part note','windows','2026-01-01T00:00:00Z','2026-01-01T00:00:00Z')")
            .bind(&id).bind(&g.id).execute(&pool).await.unwrap();
        assert!(selected_item(&pool, &id, &[], false).await.is_err());
        assert!(selected_item(&pool, &id, &["test.editor".into()], true).await.is_err());
        let disabled_group = sqlx::query_as::<_, Candidate>(SAFE_BY_GROUP)
            .bind(false).bind(&g.id).fetch_all(&pool).await.unwrap();
        assert!(disabled_group.is_empty());
        let enabled_group = sqlx::query_as::<_, Candidate>(SAFE_BY_GROUP)
            .bind(true).bind(&g.id).fetch_all(&pool).await.unwrap();
        assert_eq!(enabled_group.len(), 1);
        let reviewed = selected_item(&pool, &id, &[], true).await.unwrap();
        assert_eq!(reviewed.item.kind, SharedKind::ImageOcr);
        assert_eq!(reviewed.item.text, "Synthetic part note");
        assert!(!serde_json::to_string(&reviewed.item).unwrap().contains("synthetic-hash"));
        sqlx::query("UPDATE clipboard_items SET content_hash='changed' WHERE id=?").bind(&id).execute(&pool).await.unwrap();
        assert_ne!(selected_item(&pool, &id, &[], true).await.unwrap(), reviewed);
        sqlx::query("UPDATE clipboard_items SET search_text='OTP 123456' WHERE id=?").bind(&id).execute(&pool).await.unwrap();
        assert!(selected_item(&pool, &id, &[], true).await.is_err());
        sqlx::query("UPDATE clipboard_items SET search_text='Synthetic part note', is_sensitive=1 WHERE id=?").bind(&id).execute(&pool).await.unwrap();
        assert!(selected_item(&pool, &id, &[], true).await.is_err());
    }

    #[tokio::test]
    async fn batch_move_is_atomic_on_stale_or_sensitive_fixture() {
        let pool = crate::db::test_support::memory_pool().await;
        let (mut share, _) = fixture();
        let source = share.groups[0].id.clone();
        let target = uuid::Uuid::new_v4().to_string();
        share.groups.push(SharedGroup { id: target.clone(), name: "Archive".into() });
        for g in &share.groups {
            sqlx::query("INSERT INTO clipboard_groups(id,name,icon,is_hidden,sort_order,created_at,updated_at)
                VALUES(?,?, 'folder',0,0,'2026-01-01T00:00:00Z','2026-01-01T00:00:00Z')")
                .bind(&g.id).bind(&g.name).execute(&pool).await.unwrap();
        }
        sqlx::query("INSERT INTO clipboard_apps(id,name,platform,created_at,updated_at)
            VALUES('test.editor','Synthetic editor','windows','2026-01-01T00:00:00Z','2026-01-01T00:00:00Z')")
            .execute(&pool).await.unwrap();
        for text in ["Synthetic item alpha", "Synthetic item beta"] {
            let id = uuid::Uuid::new_v4().to_string();
            sqlx::query("INSERT INTO clipboard_items(id,kind,group_id,source_app_id,content,content_hash,platform,created_at,updated_at)
                VALUES(?,'text',?,'test.editor',?,?, 'windows','2026-01-01T00:00:00Z','2026-01-01T00:00:00Z')")
                .bind(&id).bind(&source).bind(text).bind(&id).execute(&pool).await.unwrap();
            share.items.push(SharedItem { id, group_id: source.clone(), kind: SharedKind::Text, text: text.into() });
        }
        let ids: Vec<_> = share.items.iter().map(|item| item.id.clone()).collect();
        sqlx::query("UPDATE clipboard_items SET is_sensitive=1 WHERE id=?").bind(&ids[1]).execute(&pool).await.unwrap();
        assert!(apply_shared_moves(&pool, &share, &ids, &target, &[]).await.is_err());
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM clipboard_items WHERE group_id=?").bind(&source).fetch_one(&pool).await.unwrap();
        assert_eq!(count, 2);
        sqlx::query("UPDATE clipboard_items SET is_sensitive=0 WHERE id=?").bind(&ids[1]).execute(&pool).await.unwrap();
        assert!(apply_shared_moves(&pool, &share, &ids, &target, &[]).await.is_ok());
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM clipboard_items WHERE group_id=?").bind(&target).fetch_one(&pool).await.unwrap();
        assert_eq!(count, 2);
    }
}
