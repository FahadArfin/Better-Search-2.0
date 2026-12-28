fn main() {
    println!("cargo:rerun-if-changed=version.rc.in");
    let version = env!("CARGO_PKG_VERSION");
    for binary in ["better-search", "bs"] {
        let path = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap())
            .join(format!("{binary}-version.rc"));
        let resource = include_str!("version.rc.in")
            .replace("@NUMERIC@", &version.replace('.', ","))
            .replace("@VERSION@", version)
            .replace("@BINARY@", binary);
        std::fs::write(&path, resource).unwrap();
        embed_resource::compile_for(path, [binary], embed_resource::NONE)
            .manifest_required()
            .unwrap();
    }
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
