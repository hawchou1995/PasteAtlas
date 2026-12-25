use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use tauri::{path::BaseDirectory, AppHandle, Manager, State, WebviewWindow};

use crate::{
    clipboard::contains_secret,
    core::{paths, Result},
    db::DatabaseState,
    settings::{CategoryRule, CompiledRules},
};

const SHARE: &str = "share.json";
const PENDING: &str = "proposal.json";
const SHARE_FORMAT: &str = "pasteatlas.mcp-share.v1";
const PROPOSAL_FORMAT: &str = "pasteatlas.mcp-proposal.v1";
const TTL_MS: i64 = 10 * 60 * 1000;
const MAX_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct SharedGroup {
    id: String,
    name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Share {
    format: String,
    grant_id: String,
    expires_at: i64,
    groups: Vec<SharedGroup>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase", deny_unknown_fields)]
enum Action {
    CreateGroup { name: String },
    RenameGroup { group_id: String, name: String },
    CategoryRule { group_id: String, name: String, pattern: String },
    Theme { name: String, css: String },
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

fn directory(app: &AppHandle, create: bool) -> Result<PathBuf> {
    let root = paths::bootstrap_dir(app)?.join("mcp-collaboration");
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

fn validate_share(share: &Share, current: i64) -> Result<()> {
    if share.format != SHARE_FORMAT
        || !uuid(&share.grant_id)
        || share.expires_at <= current
        || share.expires_at > current + TTL_MS
        || share.groups.len() > 32
        || share.groups.iter().any(|g| !uuid(&g.id) || !safe_name(&g.name))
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

/// Explicit selection only: this command never queries clipboard items or OS clipboard.
#[tauri::command]
pub async fn mcp_publish_share(
    app: AppHandle,
    window: WebviewWindow,
    db: State<'_, DatabaseState>,
    group_ids: Vec<String>,
) -> Result<ShareSetup> {
    require_preference(&window)?;
    if group_ids.len() > 32 || group_ids.iter().any(|id| !uuid(id)) {
        return Err(denied());
    }
    let groups = crate::db::groups::list_groups(&db.pool().await).await?;
    let selected: Vec<_> = groups
        .into_iter()
        .filter(|g| group_ids.contains(&g.id) && !g.is_hidden && safe_name(&g.name))
        .map(|g| SharedGroup { id: g.id, name: g.name })
        .collect();
    if selected.len() != group_ids.len() {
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
        groups: selected,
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
    Ok(ShareSetup {
        expires_at: share.expires_at,
        command: "node".into(),
        args: vec![helper.to_string_lossy().into_owned(), root.to_string_lossy().into_owned()],
    })
}

/// Review only. Inert proposal data is never executed or applied here.
#[tauri::command]
pub fn mcp_read_proposal(app: AppHandle, window: WebviewWindow) -> Result<Option<Proposal>> {
    require_preference(&window)?;
    let root = directory(&app, false)?;
    let share: Share = read_fixed(&root.join(SHARE))?;
    validate_share(&share, now())?;
    if !root.join(PENDING).exists() {
        return Ok(None);
    }
    let p: Proposal = read_fixed(&root.join(PENDING))?;
    validate_proposal(&p, &share, now())?;
    Ok(Some(p))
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

#[tauri::command]
pub fn mcp_revoke_share(app: AppHandle, window: WebviewWindow) -> Result<()> {
    require_preference(&window)?;
    let root = paths::bootstrap_dir(&app)?.join("mcp-collaboration");
    match fs::symlink_metadata(&root) {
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
            groups: vec![SharedGroup { id: g.clone(), name: "Synthetic group".into() }],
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
}
