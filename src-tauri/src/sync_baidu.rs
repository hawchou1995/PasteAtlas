//! Baidu Netdisk app-folder path planning only (no remote transfer or authorization).
//! A future transport must verify the returned directory authorization before use.
use crate::{cloud_sync::object_name_valid, core::{AppError, Result}};

fn failure() -> AppError {
    AppError::Other(anyhow::anyhow!("Invalid Netdisk app-folder snapshot path"))
}

/// Conservative single-segment app folder; only a canonical immutable snapshot name.
/// A well-formed path is not proof of an OAuth grant.
pub(crate) fn planned_path(app_folder: &str, snapshot_name: &str) -> Result<String> {
    let app = app_folder.strip_prefix("/apps/").ok_or_else(failure)?;
    if app.is_empty()
        || app.len() > 128
        || app.trim() != app
        || !app.chars().all(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_'))
        || !object_name_valid(snapshot_name)
    {
        return Err(failure());
    }
    Ok(format!("{app_folder}/{snapshot_name}"))
}


#[cfg(test)]
mod tests {
    use super::*;
    const NAME: &str = "paste3000-a0024ef4-eb13-4ed8-aa12-0f005a1b2c3d.paste3000sync";

    #[test]
    fn exact_app_directory_and_snapshot_name() {
        let path = planned_path("/apps/Paste3000", NAME).unwrap();
        assert_eq!(path, format!("/apps/Paste3000/{NAME}"));
        assert!(planned_path("/apps/My Paste 3000", NAME).is_ok());
    }

    #[test]
    fn refuse_root_nested_traversal_encoded_and_user_paths() {
        for path in [
            "/", "/apps", "/apps/", "/apps/..", "/apps/.hidden", "/apps/App/sub",
            "/apps/App\\sub", "/apps/%2e%2e", "/apps/App?", "/apps/App ", "/My Documents",
        ] {
            assert!(planned_path(path, NAME).is_err(), "must reject {path}");
        }
        for name in ["../file", "file.txt", "https://example.invalid/file"] {
            assert!(planned_path("/apps/Paste3000", name).is_err());
        }
    }
}
