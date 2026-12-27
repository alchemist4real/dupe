fn main() {
    println!("cargo:rerun-if-env-changed=DUPE_RELAY");
    tauri_build::build()
}
