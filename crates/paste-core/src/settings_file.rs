//! Settings persistence with an explicit application-owned file path.
//! No UI, environment discovery, network, or sharing authorization.
use std::{fs, io::{self, Write}, path::Path};
use crate::settings::Settings;

pub fn read(path: &Path) -> io::Result<Option<Settings>> {
    if !path.exists() { return Ok(None); }
    let content = fs::read_to_string(path)?;
    parse(&content).map(Some)
}
/// Accept a UTF-8 BOM from editors such as Windows PowerShell without silently
/// falling back to defaults. Bytes are not rewritten while reading.
pub fn parse(content: &str) -> io::Result<Settings> {
    serde_json::from_str(content.strip_prefix('\u{feff}').unwrap_or(content))
        .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))
}
fn context(err: io::Error, message: String) -> io::Error {
    io::Error::new(err.kind(), format!("{message}: {err}"))
}
/// Write and flush the sibling temporary file, then atomically promote it.
/// The caller holds its settings writer lock and controls the path.
pub fn write_atomic(path: &Path, settings: &Settings) -> io::Result<()> {
    let json = serde_json::to_string_pretty(settings)
        .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, format!("failed to serialize settings: {err}")))?;
    let tmp = path.with_extension("json.tmp");
    {
        let mut file = fs::File::create(&tmp)
            .map_err(|e| context(e, format!("failed to create tmp settings at {tmp:?}")))?;
        file.write_all(json.as_bytes())
            .map_err(|e| context(e, format!("failed to write tmp settings at {tmp:?}")))?;
        // A failed flush must not replace the previously committed settings.
        file.sync_all().map_err(|e| context(e, format!("failed to flush tmp settings at {tmp:?}")))?;
    }
    fs::rename(&tmp, path).map_err(|e| context(e, format!("failed to promote tmp settings to {path:?}")))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn atomic_round_trip_and_failed_temp_write_preserve_old_settings() {
        let dir=std::env::temp_dir().join(format!("paste3000-settings-{}",uuid::Uuid::new_v4()));
        fs::create_dir(&dir).unwrap();
        let path=dir.join("settings.json");
        assert!(read(&path).unwrap().is_none());
        let initial=Settings::default();
        write_atomic(&path,&initial).unwrap();
        assert_eq!(read(&path).unwrap(),Some(initial.clone()));
        let original=fs::read(&path).unwrap();
        let temp=path.with_extension("json.tmp");
        fs::create_dir(&temp).unwrap();
        let mut modified=initial.clone();
        modified.general.auto_start=true;
        assert!(write_atomic(&path,&modified).is_err());
        assert_eq!(fs::read(&path).unwrap(),original);
        fs::remove_dir(&temp).unwrap();
        write_atomic(&path,&modified).unwrap();
        assert_eq!(read(&path).unwrap(),Some(modified));
        assert!(!temp.exists());
        let mut bom=vec![0xef,0xbb,0xbf];
        bom.extend_from_slice(&fs::read(&path).unwrap());
        fs::write(&path,&bom).unwrap();
        assert!(read(&path).unwrap().unwrap().general.auto_start);
        assert_eq!(fs::read(&path).unwrap(),bom);
        fs::write(&path,b"{invalid").unwrap();
        assert_eq!(read(&path).unwrap_err().kind(),io::ErrorKind::InvalidData);
        fs::remove_file(&path).unwrap();
        fs::remove_dir(&dir).unwrap();
    }
}
