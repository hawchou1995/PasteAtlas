//! Explicit, local-only OCR for a single image file copied as a file path.
//! Files are mutable, so results are not cached in history or sent to providers.
use super::{MAX_BYTES, Recognition, SERIAL, safe_text, engine_format};
use crate::{core::{AppError, Result}, db::{DatabaseState, items::find_item_by_id, models::{ClipboardItem, ClipboardKind}}, settings::{Language, SettingsStore}};
use std::{io::Read, path::{Path, PathBuf}};
use tauri::{AppHandle, Manager};

pub(super) fn format(path: &Path) -> Option<image::ImageFormat> {
    use image::ImageFormat::*;
    Some(match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "png" | "apng" => Png,
        "jpg" | "jpeg" => Jpeg,
        "bmp" => Bmp,
        "tif" | "tiff" => Tiff,
        _ => return None,
    })
}

fn path_for(item: &ClipboardItem) -> Result<PathBuf> {
    if item.kind != ClipboardKind::Files || item.is_sensitive || item.file_types.as_deref() != Some("f")
        || item.content.lines().count() != 1 || item.content.contains(['\r','\n'])
    { return Err(AppError::Clipboard("OCR requires a single non-sensitive image file".into())); }
    let path = PathBuf::from(&item.content);
    if !path.is_absolute() || format(&path).is_none() {
        return Err(AppError::Clipboard("File OCR supports local PNG, JPEG, BMP and TIFF only".into()));
    }
    Ok(path)
}

fn allowed(app: &AppHandle, item: &ClipboardItem) -> bool {
    app.try_state::<SettingsStore>().is_some_and(|store| store.with_current(|s| {
        Ok(s.clipboard.capture.files && s.clipboard.capture.image_ocr
            && s.clipboard.capture.ocr_plugins.enabled(crate::settings::OcrProvider::Native)
            && !item.source_app_id.as_ref().is_some_and(|source| s.clipboard.filters.excluded_app_ids.contains(source)))
    }).unwrap_or(false))
}

pub(super) async fn candidate(app: &AppHandle, id: &str) -> Result<Option<ClipboardItem>> {
    let pool=app.state::<DatabaseState>().pool().await;
    Ok(find_item_by_id(&pool,id).await?.filter(|i| i.kind == ClipboardKind::Files))
}

#[cfg(target_os="windows")]
fn local_file(path: &Path) -> Result<Vec<u8>> {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    use std::path::{Component, Prefix};
    use windows::{core::PCWSTR, Win32::Storage::FileSystem::GetDriveTypeW};
    let failure = || AppError::Clipboard("Choose a regular image on a local disk (not a network or linked file)".into());
    // Reject UNC, device paths, alternate data streams, traversal, and mapped network drives.
    let mut components = path.components();
    let Some(Component::Prefix(prefix)) = components.next() else { return Err(failure()); };
    let Prefix::Disk(drive) = prefix.kind() else { return Err(failure()); };
    if !matches!(components.next(), Some(Component::RootDir))
        || components.any(|c| !matches!(c,Component::Normal(s) if !s.to_string_lossy().contains(':')))
    { return Err(failure()); }
    let root=[drive as u16, ':' as u16, '\\' as u16, 0];
    if !matches!(unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) },2|3) { return Err(failure()); }
    for entry in path.ancestors().filter(|p| !p.as_os_str().is_empty()) {
        let m=std::fs::symlink_metadata(entry).map_err(|_|failure())?;
        if m.file_attributes() & 0x400 != 0 || m.file_type().is_symlink() { return Err(failure()); }
    }
    let f=std::fs::OpenOptions::new().read(true).custom_flags(0x00200000).open(path).map_err(|_|failure())?;
    let m=f.metadata().map_err(|_|failure())?;
    if !m.is_file() || m.file_attributes() & 0x400 != 0 || m.len()==0 || m.len()>MAX_BYTES as u64 {
        return Err(AppError::Clipboard("Image file missing or exceeds 12 MB".into()));
    }
    let mut bytes=Vec::new();
    f.take((MAX_BYTES+1) as u64).read_to_end(&mut bytes).map_err(|_|failure())?;
    if bytes.is_empty() || bytes.len()>MAX_BYTES {
        return Err(AppError::Clipboard("Image file missing or exceeds 12 MB".into()));
    }
    if image::guess_format(&bytes).ok()!=format(path) {
        return Err(AppError::Clipboard("Image file format does not match its extension".into()));
    }
    Ok(bytes)
}

#[cfg(not(target_os="windows"))]
fn local_file(_path: &Path) -> Result<Vec<u8>> {
    Err(AppError::Clipboard("File OCR is currently available on Windows only".into()))
}

pub(super) async fn validate_digest(app: &AppHandle, id: &str, row_hash: &str, digest: &str) -> Result<()> {
    let item=candidate(app,id).await?.filter(|i| i.content_hash==row_hash && !i.is_sensitive && allowed(app,i))
        .ok_or_else(|| AppError::Clipboard("File OCR source no longer eligible".into()))?;
    let path=path_for(&item)?;
    let expected=digest.to_owned();
    tauri::async_runtime::spawn_blocking(move || {
        let bytes=local_file(&path)?;
        if blake3::hash(&bytes).to_hex().as_str()!=expected {
            return Err(AppError::Clipboard("Image file changed; recognize it again".into()));
        }
        Ok(())
    }).await.map_err(|_| AppError::Clipboard("OCR file validation stopped".into()))?
}

pub(super) async fn run(app: AppHandle, item: ClipboardItem) -> Result<(Recognition,String)> {
    if !cfg!(target_os="windows") || !allowed(&app,&item) {
        return Err(AppError::Clipboard("Local file OCR unavailable or disabled".into()));
    }
    let path=path_for(&item)?;
    let language=app.state::<SettingsStore>().with_current(|s| Ok(s.appearance.language))?;
    // Approval names the current disk file, not an untrusted arbitrary IPC path.
    let message=if language==Language::ZhCN {
        format!("确认在本机识别当前磁盘文件？\n{}\n不会上传，也不会自动将结果写入历史。",path.display())
    } else {
        format!("Recognize this current disk file locally?\n{}\nNo upload or automatic OCR history indexing.",path.display())
    };
    use tauri_plugin_dialog::{DialogExt,MessageDialogButtons};
    let dialog=app.clone();
    let confirmed=tauri::async_runtime::spawn_blocking(move || dialog.dialog().message(message).buttons(MessageDialogButtons::OkCancel).blocking_show())
        .await.map_err(|_| AppError::Clipboard("OCR confirmation failed".into()))?;
    if !confirmed { return Err(AppError::Clipboard("OCR cancelled".into())); }
    let _serial=SERIAL.acquire().await.map_err(|_| AppError::Clipboard("OCR unavailable".into()))?;
    let current=candidate(&app,&item.id).await?.filter(|i| i.content_hash==item.content_hash && i.content==item.content && !i.is_sensitive && allowed(&app,i))
        .ok_or_else(|| AppError::Clipboard("File OCR source no longer eligible".into()))?;
    let path=path_for(&current)?;
    let fmt=format(&path).ok_or_else(|| AppError::Clipboard("Unsupported image type".into()))?;
    let (doc,digest)=tauri::async_runtime::spawn_blocking(move || {
        let bytes=local_file(&path)?;
        let digest=blake3::hash(&bytes).to_hex().to_string();
        Ok::<_,AppError>((engine_format(&bytes,fmt)?,digest))
    }).await.map_err(|_| AppError::Clipboard("OCR worker stopped".into()))??;
    if !safe_text(&doc.text) {
        return Err(AppError::Clipboard("OCR empty, oversized, or possibly sensitive".into()));
    }
    validate_digest(&app,&item.id,&item.content_hash,&digest).await?;
    Ok((doc,digest))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn supported_format_is_narrow() {
        assert_eq!(format(Path::new("screen.JPG")),Some(image::ImageFormat::Jpeg));
        assert_eq!(format(Path::new("scan.png")),Some(image::ImageFormat::Png));
        assert_eq!(format(Path::new("a.svg")),None);
        assert_eq!(format(Path::new("a.exe")),None);
    }
    #[cfg(target_os="windows")]
    #[test]
    fn local_file_validates_magic_and_rejects_unsafe_paths() {
        let tmp=tempfile::tempdir().unwrap();
        let png=tmp.path().join("sample.png");
        image::DynamicImage::new_rgb8(4,4).save(&png).unwrap();
        assert!(local_file(&png).is_ok());
        let jpeg=tmp.path().join("sample.jpg");
        image::DynamicImage::new_rgb8(4,4).save(&jpeg).unwrap();
        assert!(local_file(&jpeg).is_ok());
        let before=blake3::hash(&local_file(&jpeg).unwrap());
        image::DynamicImage::new_rgb8(8,8).save(&jpeg).unwrap();
        assert_ne!(before,blake3::hash(&local_file(&jpeg).unwrap()));
        let fake=tmp.path().join("fake.jpg");
        std::fs::copy(&png,&fake).unwrap();
        assert!(local_file(&fake).is_err());
        assert!(local_file(Path::new(r"\\server\share\image.png")).is_err());
        assert!(local_file(Path::new(r"C:\folder\file.png:alt")).is_err());
    }
}
