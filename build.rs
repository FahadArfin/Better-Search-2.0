fn main() {
    println!("cargo:rerun-if-changed=better-search.rc");
    println!("cargo:rerun-if-changed=assets/better-search.ico");
    println!("cargo:rerun-if-changed=video.manifest");
    embed_resource::compile_for("better-search.rc", ["better-search"], embed_resource::NONE)
        .manifest_required()
        .unwrap();
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bin=better-search=/MANIFEST:EMBED");
        println!("cargo:rustc-link-arg-bin=better-search=/MANIFESTINPUT:video.manifest");
        println!(
            "cargo:rustc-link-arg-bin=better-search=/MANIFESTDEPENDENCY:type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'"
        );
    }
}
