//! app data 目录解析的单一入口。
//!
//! 所有持久化位置都从这里取根，集中三件本来散落各模块的事：
//! - `app_local_data_dir().context(...)` 这段解析样板（原先在 settings/window/db/storage/app_store 各写一份）；
//! - `db/`、`resources/`、`config/`、`state/` 这些语义目录名；
//! - 开发 / 生产环境的数据隔离：dev 数据落 `dev/`、release 数据落 `prod/`，互不污染，
//!   便于后续导入导出 / 备份 / 迁移按环境整目录操作。
//! - 自定义数据目录：`<app_local_data>/<env>/storage.json` 始终作为启动锚点，
//!   真实数据根由该 bootstrap manifest 指向。
//!
//! 只解析路径、不建目录：创建行为是各调用方特化的（settings/window/db 建自己的目录、
//! 图片/图标写时懒建），塞进这里会改掉懒建语义。叶子文件名（`clipboard.db` /
//! `settings.json` 等）仍由各模块自己拥有——要统一的是「根在哪」。

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::Context;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};

use crate::core::Result;

use paste3000_core::paths::{storage_identity_path, storage_manifest_path, DataEnvironment, DataFolder};

/// 存储 manifest 格式版本。
const STORAGE_MANIFEST_VERSION: u16 = 1;

/// Tauri 在 dev 构建设置 cfg!(dev)，保持与既有环境区分完全一致。
const fn environment() -> DataEnvironment {
    DataEnvironment::from_dev(cfg!(dev))
}

const fn env_dir() -> &'static str {
    environment().name()
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageLocation {
    pub current_path: String,
    pub default_path: String,
    pub is_custom: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StorageManifest {
    version: u16,
    environment: String,
    data_dir: PathBuf,
    updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StorageIdentity {
    version: u16,
    environment: String,
    created_at: DateTime<Utc>,
}

/// `<app_local_data>/<env>`：固定启动锚点。自定义数据目录启用后，这里仍保留
/// `storage.json` 用于解析真实数据根。
pub fn bootstrap_dir(app: &AppHandle) -> Result<PathBuf> {
    let dir = app
        .path()
        .app_local_data_dir()
        .context("failed to resolve app local data dir")?;
    Ok(environment().bootstrap_dir(&dir))
}

/// 默认数据根。未启用自定义数据目录时，真实数据仍落在 `<app_local_data>/<env>`。
pub fn default_data_dir(app: &AppHandle) -> Result<PathBuf> {
    bootstrap_dir(app)
}

/// 用户选择父目录后创建 EcoPaste 自有数据子目录。
pub fn custom_data_dir(parent: &Path) -> PathBuf {
    environment().custom_data_dir(parent)
}

/// 返回当前真实数据根、默认数据根，以及是否处于自定义目录。
pub fn storage_location(app: &AppHandle) -> Result<StorageLocation> {
    let current = app_data_dir(app)?;
    let default = default_data_dir(app)?;
    Ok(StorageLocation {
        is_custom: current != default,
        current_path: current.to_string_lossy().into_owned(),
        default_path: default.to_string_lossy().into_owned(),
    })
}

/// `<data_root>`：当前环境所有持久化位置的根；其下按语义拆分为 db、resources、
/// config 与 state。真实根由 bootstrap manifest 决定。
pub fn app_data_dir(app: &AppHandle) -> Result<PathBuf> {
    resolve_data_dir(bootstrap_dir(app)?)
}

// Pure filesystem boundary, exercised without launching Tauri or the clipboard listener.
fn resolve_data_dir(bootstrap: PathBuf) -> Result<PathBuf> {
    // Read and validate first: a broken manifest is not permission to create an empty history.
    if let Some(data_dir) = configured_data_dir(&bootstrap)? {
        return Ok(data_dir);
    }

    fs::create_dir_all(&bootstrap)
        .with_context(|| format!("failed to create bootstrap dir at {bootstrap:?}"))?;

    // Never replace an existing manifest, even if another process created it after our read.
    // create_new is atomic as an existence check. Incomplete writes fail closed on restart.
    let manifest_path = storage_manifest_path(&bootstrap);
    let json = serde_json::to_string_pretty(&storage_manifest(bootstrap.clone()))
        .context("failed to serialize storage manifest")?;
    use std::io::Write;
    match fs::OpenOptions::new().write(true).create_new(true).open(&manifest_path) {
        Ok(mut file) => {
            file.write_all(json.as_bytes())
                .with_context(|| format!("failed to initialize storage manifest {manifest_path:?}"))?;
            file.sync_all()
                .with_context(|| format!("failed to sync storage manifest {manifest_path:?}"))?;
            Ok(bootstrap)
        }
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
            configured_data_dir(&bootstrap)?.context("storage manifest changed during startup")
                .map_err(Into::into)
        }
        Err(err) => Err(anyhow::Error::new(err)
            .context(format!("failed to create storage manifest {manifest_path:?}"))
            .into()),
    }
}

/// Read-only, shared validation for normal startup and Windows' early elevation check.
/// Only an absent manifest returns None; an invalid/unavailable pointer is an error.
pub(crate) fn configured_data_dir(bootstrap: &Path) -> Result<Option<PathBuf>> {
    if !bootstrap.is_absolute() {
        return Err(anyhow::anyhow!("storage bootstrap folder is not absolute: {bootstrap:?}").into());
    }
    let manifest_path = storage_manifest_path(bootstrap);
    let Some(manifest) = read_storage_manifest(&manifest_path)? else {
        return Ok(None);
    };

    if manifest.environment != env_dir() || manifest.version != STORAGE_MANIFEST_VERSION {
        return Err(anyhow::anyhow!("storage manifest metadata mismatch at {manifest_path:?}").into());
    }
    if !manifest.data_dir.is_absolute() {
        return Err(anyhow::anyhow!("configured storage folder is not absolute: {:?}", manifest.data_dir).into());
    }
    let metadata = fs::metadata(&manifest.data_dir)
        .with_context(|| format!("configured storage folder is unavailable: {:?}", manifest.data_dir))?;
    if !metadata.is_dir() {
        return Err(anyhow::anyhow!("configured storage folder is not a directory: {:?}", manifest.data_dir).into());
    }
    if manifest.data_dir != bootstrap && !has_valid_storage_identity(&manifest.data_dir)? {
        return Err(anyhow::anyhow!("configured storage identity is missing or incompatible: {:?}", manifest.data_dir).into());
    }
    Ok(Some(manifest.data_dir))
}

/// 将当前真实数据根切换到指定目录。调用方负责在写入前完成数据迁移。
pub fn set_app_data_dir(app: &AppHandle, data_dir: PathBuf) -> Result<()> {
    let bootstrap = bootstrap_dir(app)?;
    fs::create_dir_all(&bootstrap)
        .with_context(|| format!("failed to create bootstrap dir at {bootstrap:?}"))?;

    write_storage_identity(&data_dir)?;
    write_storage_manifest(
        &storage_manifest_path(&bootstrap),
        &storage_manifest(data_dir),
    )
}

/// 写入真实数据根 identity manifest，供迁移目标目录校验。
pub fn write_storage_identity(data_dir: &Path) -> Result<()> {
    fs::create_dir_all(data_dir)
        .with_context(|| format!("failed to create storage dir at {data_dir:?}"))?;
    let identity = StorageIdentity {
        version: STORAGE_MANIFEST_VERSION,
        environment: env_dir().to_owned(),
        created_at: Utc::now(),
    };
    let path = storage_identity_path(data_dir);
    let json =
        serde_json::to_string_pretty(&identity).context("failed to serialize storage identity")?;

    fs::write(&path, json).with_context(|| format!("failed to write storage identity {path:?}"))?;
    Ok(())
}

/// 校验目标目录是否可作为 EcoPaste 数据根：空目录允许使用，已有 identity 时必须匹配。
pub fn validate_storage_target(data_dir: &Path) -> Result<()> {
    let identity_path = storage_identity_path(data_dir);
    if identity_path.exists() {
        let content = fs::read_to_string(&identity_path)
            .with_context(|| format!("failed to read storage identity {identity_path:?}"))?;
        let identity: StorageIdentity =
            serde_json::from_str(&content).context("failed to parse storage identity")?;
        if identity.version == STORAGE_MANIFEST_VERSION && identity.environment == env_dir() {
            return Ok(());
        }

        return Err(anyhow::anyhow!("目标目录不是当前环境的 EcoPaste 数据目录").into());
    }

    if data_dir.exists()
        && fs::read_dir(data_dir)
            .with_context(|| format!("failed to read storage target {data_dir:?}"))?
            .next()
            .is_some()
    {
        return Err(anyhow::anyhow!("目标 EcoPaste 数据目录已存在且不是有效数据目录").into());
    }

    Ok(())
}

/// `<app_data_dir>/db`：SQLite 主库与 sidecar 的目录。
pub fn db_dir(app: &AppHandle) -> Result<PathBuf> {
    Ok(DataFolder::Database.under(&app_data_dir(app)?))
}

/// `<app_data_dir>/resources`：图片、应用图标等资源文件的公共父目录。
pub fn resources_dir(app: &AppHandle) -> Result<PathBuf> {
    Ok(DataFolder::Resources.under(&app_data_dir(app)?))
}

/// `<app_data_dir>/config`：用户偏好配置目录。
pub fn config_dir(app: &AppHandle) -> Result<PathBuf> {
    Ok(DataFolder::Config.under(&app_data_dir(app)?))
}

/// `<app_data_dir>/state`：窗口位置等本机运行状态目录。
pub fn state_dir(app: &AppHandle) -> Result<PathBuf> {
    Ok(DataFolder::State.under(&app_data_dir(app)?))
}

fn storage_manifest(data_dir: PathBuf) -> StorageManifest {
    StorageManifest {
        version: STORAGE_MANIFEST_VERSION,
        environment: env_dir().to_owned(),
        data_dir,
        updated_at: Utc::now(),
    }
}

fn read_storage_manifest(path: &Path) -> Result<Option<StorageManifest>> {
    // exists() conflates missing paths with permission/IO errors. A dangling link is
    // also an existing manifest and must not be replaced.
    let content = match fs::read_to_string(path) {
        Ok(content) => content,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            match fs::symlink_metadata(path) {
                Err(meta_err) if meta_err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
                _ => return Err(anyhow::Error::new(err)
                    .context(format!("failed to read storage manifest {path:?}")).into()),
            }
        }
        Err(err) => return Err(anyhow::Error::new(err)
            .context(format!("failed to read storage manifest {path:?}")).into()),
    };
    Ok(Some(
        serde_json::from_str(&content).with_context(|| format!("failed to parse {path:?}"))?,
    ))
}

fn write_storage_manifest(path: &Path, manifest: &StorageManifest) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("failed to create manifest dir at {parent:?}"))?;
    }

    let json =
        serde_json::to_string_pretty(manifest).context("failed to serialize storage manifest")?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, json).with_context(|| format!("failed to write {tmp:?}"))?;
    fs::rename(&tmp, path).with_context(|| format!("failed to promote {tmp:?} to {path:?}"))?;
    Ok(())
}

fn has_valid_storage_identity(data_dir: &Path) -> Result<bool> {
    let identity_path = storage_identity_path(data_dir);
    let content = match fs::read_to_string(&identity_path) {
        Ok(content) => content,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(err) => return Err(anyhow::Error::new(err)
            .context(format!("failed to read storage identity {identity_path:?}")).into()),
    };
    let identity: StorageIdentity =
        serde_json::from_str(&content).context("failed to parse storage identity")?;
    Ok(identity.version == STORAGE_MANIFEST_VERSION && identity.environment == env_dir())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            let path = std::env::temp_dir()
                .join(format!("ecopaste-storage-paths-{}", uuid::Uuid::new_v4()));
            fs::create_dir_all(&path).unwrap();

            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).ok();
        }
    }

    #[test]
    fn missing_custom_root_preserves_pointer_and_recovers() {
        let temp = TempDir::new();
        let bootstrap = temp.path().join("bootstrap");
        let root = temp.path().join("custom 数据 path");
        write_storage_identity(&root).unwrap();
        fs::write(root.join("history.marker"), "synthetic saved history").unwrap();
        let manifest_path = storage_manifest_path(&bootstrap);
        write_storage_manifest(&manifest_path, &storage_manifest(root.clone())).unwrap();
        let manifest = fs::read(&manifest_path).unwrap();
        let disconnected = temp.path().join("disconnected");
        fs::rename(&root, &disconnected).unwrap();

        let result = resolve_data_dir(bootstrap.clone());
        assert!(result.is_err(), "must refuse a missing configured custom root");
        assert_eq!(fs::read(&manifest_path).unwrap(), manifest);
        assert!(!bootstrap.join("db").exists());
        assert!(!bootstrap.join("config").exists());
        assert!(!root.exists());

        fs::rename(&disconnected, &root).unwrap();
        assert_eq!(resolve_data_dir(bootstrap).unwrap(), root);
        assert_eq!(fs::read(&manifest_path).unwrap(), manifest);
        assert_eq!(fs::read_to_string(root.join("history.marker")).unwrap(), "synthetic saved history");
    }

    #[test]
    fn unreadable_custom_identity_preserves_pointer() {
        let temp = TempDir::new();
        let bootstrap = temp.path().join("bootstrap");
        let root = temp.path().join("custom");
        write_storage_identity(&root).unwrap();
        let manifest_path = storage_manifest_path(&bootstrap);
        write_storage_manifest(&manifest_path, &storage_manifest(root.clone())).unwrap();
        let manifest = fs::read(&manifest_path).unwrap();
        fs::write(storage_identity_path(&root), "not json").unwrap();
        assert!(resolve_data_dir(bootstrap.clone()).is_err());
        assert_eq!(fs::read(&manifest_path).unwrap(), manifest);
        assert!(!bootstrap.join("db").exists());
    }

    #[test]
    fn malformed_manifest_is_not_replaced() {
        let temp = TempDir::new();
        let bootstrap = temp.path().join("bootstrap");
        fs::create_dir_all(&bootstrap).unwrap();
        let manifest = storage_manifest_path(&bootstrap);
        fs::write(&manifest, "temporarily unreadable manifest").unwrap();
        assert!(resolve_data_dir(bootstrap).is_err());
        assert_eq!(fs::read_to_string(manifest).unwrap(), "temporarily unreadable manifest");
    }

    #[test]
    fn absent_manifest_is_read_only_until_normal_startup() {
        let temp = TempDir::new();
        let bootstrap = temp.path().join("not-created");
        assert_eq!(configured_data_dir(&bootstrap).unwrap(), None);
        assert!(!bootstrap.exists());
        assert_eq!(resolve_data_dir(bootstrap.clone()).unwrap(), bootstrap);
        let pointer = storage_manifest_path(&bootstrap);
        let bytes = fs::read(&pointer).unwrap();
        assert_eq!(configured_data_dir(&bootstrap).unwrap(), Some(bootstrap.clone()));
        assert_eq!(resolve_data_dir(bootstrap.clone()).unwrap(), bootstrap);
        assert_eq!(fs::read(pointer).unwrap(), bytes);
    }

    #[test]
    fn incompatible_and_relative_pointers_are_preserved() {
        let temp = TempDir::new();
        let bootstrap = temp.path().join("bootstrap");
        let root = temp.path().join("custom");
        write_storage_identity(&root).unwrap();
        let pointer = storage_manifest_path(&bootstrap);
        let mut wrong_version = storage_manifest(root.clone());
        wrong_version.version += 1;
        let mut wrong_environment = storage_manifest(root);
        wrong_environment.environment = "other".into();
        for manifest in [wrong_version, wrong_environment, storage_manifest(PathBuf::from("relative"))] {
            write_storage_manifest(&pointer, &manifest).unwrap();
            let original = fs::read(&pointer).unwrap();
            assert!(configured_data_dir(&bootstrap).is_err());
            assert!(resolve_data_dir(bootstrap.clone()).is_err());
            assert_eq!(fs::read(&pointer).unwrap(), original);
            assert!(!bootstrap.join("db").exists());
        }
    }

    #[test]
    fn file_at_data_root_and_missing_identity_are_rejected() {
        let temp = TempDir::new();
        let bootstrap = temp.path().join("bootstrap");
        let root = temp.path().join("custom");
        fs::write(&root, "not a directory").unwrap();
        let pointer = storage_manifest_path(&bootstrap);
        write_storage_manifest(&pointer, &storage_manifest(root.clone())).unwrap();
        let original = fs::read(&pointer).unwrap();
        assert!(configured_data_dir(&bootstrap).is_err());
        fs::remove_file(&root).unwrap();
        fs::create_dir(&root).unwrap();
        assert!(configured_data_dir(&bootstrap).is_err());
        assert!(resolve_data_dir(bootstrap.clone()).is_err());
        assert_eq!(fs::read(&pointer).unwrap(), original);
        assert!(!bootstrap.join("db").exists());
    }

    #[test]
    fn directory_at_manifest_path_is_not_overwritten() {
        let temp = TempDir::new();
        let bootstrap = temp.path().join("bootstrap");
        let pointer = storage_manifest_path(&bootstrap);
        fs::create_dir_all(&pointer).unwrap();
        assert!(configured_data_dir(&bootstrap).is_err());
        assert!(resolve_data_dir(bootstrap.clone()).is_err());
        assert!(pointer.is_dir());
        assert!(!bootstrap.join("db").exists());
    }

    #[test]
    fn empty_storage_target_is_allowed() {
        let temp = TempDir::new();

        validate_storage_target(temp.path()).unwrap();
    }

    #[test]
    fn custom_data_dir_uses_named_data_container() {
        let temp = TempDir::new();

        assert_eq!(
            custom_data_dir(temp.path()),
            temp.path().join("PasteAtlasData").join(env_dir())
        );
    }

    #[test]
    fn storage_target_with_matching_identity_is_allowed() {
        let temp = TempDir::new();

        write_storage_identity(temp.path()).unwrap();

        validate_storage_target(temp.path()).unwrap();
    }

    #[test]
    fn storage_target_with_mismatched_identity_is_rejected() {
        let temp = TempDir::new();
        let identity = StorageIdentity {
            version: STORAGE_MANIFEST_VERSION,
            environment: "other".to_owned(),
            created_at: Utc::now(),
        };
        fs::write(
            storage_identity_path(temp.path()),
            serde_json::to_string_pretty(&identity).unwrap(),
        )
        .unwrap();

        assert!(validate_storage_target(temp.path()).is_err());
    }

    #[test]
    fn non_empty_storage_target_without_identity_is_rejected() {
        let temp = TempDir::new();
        fs::write(temp.path().join("random.txt"), "not EcoPaste").unwrap();

        assert!(validate_storage_target(temp.path()).is_err());
    }
}
