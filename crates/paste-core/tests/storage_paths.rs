use paste3000_core::paths::{
    storage_identity_path, storage_manifest_path, DataEnvironment, DataFolder,
};
use std::path::Path;

#[test]
fn data_layout_preserves_existing_dev_prod_and_custom_paths() {
    let base = Path::new("synthetic app root 数据");
    for (dev, name) in [(true, "dev"), (false, "prod")] {
        let environment = DataEnvironment::from_dev(dev);
        assert_eq!(environment.name(), name);
        let bootstrap = environment.bootstrap_dir(base);
        let custom = environment.custom_data_dir(base);
        assert_eq!(bootstrap, base.join(name));
        assert_eq!(custom, base.join("PasteAtlasData").join(name));
        assert_eq!(storage_manifest_path(&bootstrap), bootstrap.join("storage.json"));
        assert_eq!(storage_identity_path(&custom), custom.join(".pasteatlas-storage.json"));

        for (directory, component) in [
            (DataFolder::Database, "db"),
            (DataFolder::Resources, "resources"),
            (DataFolder::Config, "config"),
            (DataFolder::State, "state"),
        ] {
            assert_eq!(directory.under(&bootstrap), bootstrap.join(component));
            assert_eq!(directory.under(&custom), custom.join(component));
        }
    }
}
