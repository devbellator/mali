fn main() {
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
    cc::Build::new()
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
