fn main() {
    // Large native UI setup frames need additional reserve in unoptimized builds.
    println!("cargo::rustc-link-arg-bin=glassdrift=/STACK:4194304");
    println!("cargo::rerun-if-changed=assets/windows/glassdrift.rc");
    println!("cargo::rerun-if-changed=assets/windows/glassdrift.manifest");
    println!("cargo::rerun-if-changed=assets/glassdrift.ico");
    embed_resource::compile("assets/windows/glassdrift.rc", embed_resource::NONE)
        .manifest_required()
        .expect("compile GlassDrift Windows resources");
}
