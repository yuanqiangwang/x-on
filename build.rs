fn main() {
    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    let ico = std::path::Path::new(&manifest_dir).join("assets/icon.ico");
    let manifest = std::path::Path::new(&manifest_dir).join("assets/xon.manifest");
    let out_dir = std::env::var("OUT_DIR").unwrap();
    let rc_path = std::path::Path::new(&out_dir).join("xon-resources.rc");
    let ico_str = ico.to_string_lossy().replace('\\', "\\\\");
    let manifest_str = manifest.to_string_lossy().replace('\\', "\\\\");
    // Type 24 = RT_MANIFEST, id 1 = CREATEPROCESS_MANIFEST_RESOURCE_ID.
    let rc = format!("1 ICON \"{ico_str}\"\n1 24 \"{manifest_str}\"\n");
    std::fs::write(&rc_path, rc).unwrap();
    if let Err(e) = embed_resource::compile(rc_path.to_string_lossy().as_ref(), embed_resource::NONE).manifest_required() {
        panic!("resource compile failed: {e:?}");
    }
    println!("cargo:rerun-if-changed={}", ico.display());
    println!("cargo:rerun-if-changed={}", manifest.display());
}
