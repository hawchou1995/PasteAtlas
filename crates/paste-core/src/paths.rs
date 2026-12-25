//! Pure data-layout decisions shared by the Tauri and native hosts.
//! These helpers never create directories, read manifests, or resolve OS paths.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DataEnvironment {
    Dev,
    Prod,
}

impl DataEnvironment {
    pub const fn from_dev(dev: bool) -> Self {
        if dev {
            Self::Dev
        } else {
            Self::Prod
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Dev => "dev",
            Self::Prod => "prod",
        }
    }

    pub fn bootstrap_dir(self, app_local_data: &Path) -> PathBuf {
        app_local_data.join(self.name())
    }

    pub fn custom_data_dir(self, parent: &Path) -> PathBuf {
        parent.join("PasteAtlasData").join(self.name())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DataFolder {
    Database,
    Resources,
    Config,
    State,
}

impl DataFolder {
    pub fn under(self, data_root: &Path) -> PathBuf {
        data_root.join(match self {
            Self::Database => "db",
            Self::Resources => "resources",
            Self::Config => "config",
            Self::State => "state",
        })
    }
}

pub fn storage_manifest_path(bootstrap: &Path) -> PathBuf {
    bootstrap.join("storage.json")
}

pub fn storage_identity_path(data_root: &Path) -> PathBuf {
    data_root.join(".pasteatlas-storage.json")
}
