//! Manual cloud OCR orchestration. No capture, MCP, fallback, or background entry.
use super::{cloud::{self, CloudCredentials, CloudProvider}, positioned_html, verified_bytes, validate_layout_source, LayoutExport, MAX_BYTES, MAX_PIXELS, Reservation, SERIAL};
use crate::{clipboard::ImageStore, core::{AppError, Result}, db::{DatabaseState, items::{find_item_by_id,replace_image_ocr_text}, models::ClipboardKind}, settings::{Language,OcrPluginState,SettingsStore}};
use std::{sync::Mutex,time::{Duration,Instant}};
use tauri::{AppHandle,Emitter,Manager};

struct CachedLayout {
    id:String,
    hash:String,
    provider:CloudProvider,
    html:String,
    expires:Instant,
}
static LAST_LAYOUT:Mutex<Option<CachedLayout>>=Mutex::new(None);

fn enabled(app:&AppHandle, provider:CloudProvider)->bool {
    app.try_state::<SettingsStore>().is_some_and(|store|store.with_current(|settings|{
        let c=&settings.clipboard.capture;
        let p=&c.ocr_plugins;
        let state=match provider {
            CloudProvider::BaiduAccurate=>p.baidu,
            CloudProvider::TencentAccurate=>p.tencent,
            CloudProvider::AlibabaGeneral=>p.alibaba,
            CloudProvider::GoogleVision=>p.google,
            CloudProvider::AzureRead=>p.azure,
        };
        Ok(c.image && c.image_ocr && state==OcrPluginState::Enabled)
    }).unwrap_or(false))
}
fn unavailable()->AppError {AppError::Clipboard("Cloud OCR plugin disabled, uninstalled, or source changed".into())}
pub(super) async fn validate(app:&AppHandle,id:&str,hash:&str,provider:CloudProvider)->Result<()> {
    validate_layout_source(app,id,hash).await?;
    if !enabled(app,provider) { return Err(unavailable()); }
    Ok(())
}

pub(crate) async fn recognize(app:AppHandle,id:String,provider:CloudProvider,credentials:CloudCredentials)->Result<String> {
    let _reservation=Reservation::new()?;
    if !enabled(&app,provider) { return Err(unavailable()); }
    let pool=app.state::<DatabaseState>().pool().await;
    let item=find_item_by_id(&pool,&id).await?.filter(|i|i.kind==ClipboardKind::Image && !i.is_sensitive)
        .ok_or_else(|| AppError::Clipboard("Cloud OCR requires a selected non-sensitive saved image".into()))?;
    validate(&app,&id,&item.content_hash,provider).await?;
    if item.search_text.as_ref().is_some_and(|text|!super::safe_text(text)) {
        return Err(AppError::Clipboard("Image OCR text possibly sensitive; cloud OCR blocked".into()));
    }
    if !item.size.is_some_and(|n|n>0 && n<=MAX_BYTES as i64)
        || !matches!((item.width,item.height),(Some(w),Some(h)) if w>0 && h>0 && w<=4096 && h<=4096 && (w as u64)*(h as u64)<=MAX_PIXELS)
    {return Err(AppError::Clipboard("Cloud OCR image exceeds allowed limits".into()));}
    let hash=item.content.strip_suffix(".png").filter(|h|h.len()==64 && h.bytes().all(|b|b.is_ascii_hexdigit()&&!b.is_ascii_uppercase()))
        .ok_or_else(||AppError::Clipboard("Invalid image identity".into()))?.to_owned();
    let host=cloud::destination(provider,&credentials)?;
    let language=app.state::<SettingsStore>().with_current(|s|Ok(s.appearance.language))?;
    let message=if language==Language::ZhCN {
        format!("将刚才选中的单张图片（{} × {}）发送给 {} 进行一次云 OCR？\n可能产生服务商费用，服务商可能保留图片。请确认图片没有个人敏感或单位机密信息。不会自动重试或发送其他剪贴板内容。",item.width.unwrap_or(0),item.height.unwrap_or(0),host)
    } else {
        format!("Send only the selected {} × {} image to {} for one cloud OCR request? This may incur charges and the provider may retain the image. Confirm it contains no sensitive or confidential information. No automatic retries or other history will be sent.",item.width.unwrap_or(0),item.height.unwrap_or(0),host)
    };
    use tauri_plugin_dialog::{DialogExt,MessageDialogButtons};
    let dialog=app.clone();
    let confirmed=tauri::async_runtime::spawn_blocking(move||dialog.dialog().message(message).buttons(MessageDialogButtons::OkCancel).blocking_show())
        .await.map_err(|_|AppError::Clipboard("Cloud OCR confirmation failed".into()))?;
    if !confirmed {return Err(AppError::Clipboard("Cloud OCR cancelled".into()));}
    let _serial=SERIAL.acquire().await.map_err(|_|unavailable())?;
    validate(&app,&id,&item.content_hash,provider).await?;
    let path=app.state::<ImageStore>().origin_path(&item.content);
    let prepared=tauri::async_runtime::spawn_blocking(move||cloud::prepare(provider,credentials,verified_bytes(&path,&hash)?))
        .await.map_err(|_|unavailable())??;
    validate(&app,&id,&item.content_hash,provider).await?;
    let doc=cloud::send(prepared).await?;
    validate(&app,&id,&item.content_hash,provider).await?;
    // A successful response replaces the previously observed index exactly;
    // failure or revocation keeps the prior OCR instead of clearing it.
    let previous=item.search_text.as_deref();
    if !replace_image_ocr_text(&pool,&id,&item.content_hash,previous,Some(&doc.text)).await? {return Err(unavailable());}
    if validate(&app,&id,&item.content_hash,provider).await.is_err() {
        let _=replace_image_ocr_text(&pool,&id,&item.content_hash,Some(&doc.text),previous).await;
        return Err(unavailable());
    }
    let html=positioned_html(&doc).ok();
    *LAST_LAYOUT.lock().map_err(|_|unavailable())?=html.map(|html|CachedLayout{id:id.clone(),hash:item.content_hash.clone(),provider,html,expires:Instant::now()+Duration::from_secs(600)});
    tauri::async_runtime::spawn(async {
        tokio::time::sleep(Duration::from_secs(600)).await;
        if let Ok(mut guard)=LAST_LAYOUT.lock() {
            if guard.as_ref().is_some_and(|r|r.expires<=Instant::now()) {*guard=None;}
        }
    });
    let _=app.emit("clipboard://ocr-indexed",serde_json::json!({"id":id}));
    Ok(doc.text)
}

pub(crate) async fn layout(app:&AppHandle,id:&str,provider:CloudProvider)->Result<LayoutExport> {
    let result={
        let mut guard=LAST_LAYOUT.lock().map_err(|_|unavailable())?;
        if guard.as_ref().is_some_and(|r|r.expires<=Instant::now()) { *guard=None; }
        let cached=guard.as_ref().filter(|r|r.id==id && r.provider==provider)
            .ok_or_else(||AppError::Clipboard("Cloud OCR layout unavailable or expired; recognize again manually".into()))?;
        LayoutExport{html:cached.html.clone(),content_hash:cached.hash.clone(),file_digest:None,cloud_provider:Some(provider)}
    };
    validate(app,id,&result.content_hash,provider).await?;
    Ok(result)
}
