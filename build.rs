fn main() {
    println!("cargo:rerun-if-changed=apple/CloudWorkspace.h");
    println!("cargo:rerun-if-changed=apple/CloudWorkspace.m");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        cc::Build::new()
            .file("apple/CloudWorkspace.m")
            .flag("-fobjc-arc")
            .compile("boar_cloudkit");
        for framework in ["AppKit", "CloudKit", "Foundation", "Security"] {
            println!("cargo:rustc-link-lib=framework={framework}");
        }
    }
}
