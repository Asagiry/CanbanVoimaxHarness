fn main() {
    println!("cargo:rerun-if-changed=windows.rc");
    println!("cargo:rerun-if-changed=../cvh-core/assets/icon.ico");
    embed_resource::compile("windows.rc", embed_resource::NONE)
        .manifest_optional()
        .expect("could not embed the CVH application icon");
}
