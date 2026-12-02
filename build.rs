fn main() {
    println!("cargo:rustc-check-cfg=cfg(mali_updates)");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    for file in [
        "native/mac.m",
        "native/pocket.h",
        "native/pocket.m",
        "native/wake.m",
        "native/wake.h",
        "native/credentials.m",
        "native/Info.plist",
    ] {
        println!("cargo:rerun-if-changed={file}");
    }
    println!("cargo:rerun-if-env-changed=MALI_SPARKLE_DIR");
    let mut native = cc::Build::new();
    if let Some(dir) = std::env::var_os("MALI_SPARKLE_DIR") {
        let dir = std::path::PathBuf::from(dir);
        native
            .flag(format!("-F{}", dir.display()))
            .define("MALI_SPARKLE", None)
            .file("native/updates.m");
        println!("cargo:rerun-if-changed=native/updates.m");
        println!("cargo:rustc-cfg=mali_updates");
        println!("cargo:rustc-link-search=framework={}", dir.display());
        println!("cargo:rustc-link-arg-bin=mali=-framework");
        println!("cargo:rustc-link-arg-bin=mali=Sparkle");
        println!("cargo:rustc-link-arg-bin=mali=-Wl,-rpath,@executable_path/../Frameworks");
    }
    native
        .files([
            "native/mac.m",
            "native/pocket.m",
            "native/wake.m",
            "native/credentials.m",
        ])
        .flag("-fobjc-arc")
        .flag("-fblocks")
        .compile("mali_mac");
    for framework in [
        "AppKit",
        "Foundation",
        "AVFoundation",
        "Speech",
        "Security",
        "ServiceManagement",
    ] {
        println!("cargo:rustc-link-lib=framework={framework}");
    }
    let root = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    println!(
        "cargo:rustc-link-arg-bin=mali=-Wl,-sectcreate,__TEXT,__info_plist,{root}/native/Info.plist"
    );
}
