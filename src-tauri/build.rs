fn main() {
    println!("cargo:rerun-if-env-changed=PASTEATLAS_UPDATE_PUBKEY");
    tauri_build::build()
}
