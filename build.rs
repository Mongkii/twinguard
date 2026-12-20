fn main() {
    println!("cargo:rerun-if-changed=src/qr.m");
    cc::Build::new()
        .file("src/qr.m")
        .flag("-fobjc-arc")
        .flag("-fblocks")
        .compile("qr");
    for framework in ["AppKit", "CoreImage", "CoreGraphics", "Foundation"] {
        println!("cargo:rustc-link-lib=framework={framework}");
    }
}
