fn main() {
    println!("cargo:rerun-if-changed=build.rs");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    // Unoptimized GPUI builders use large, finite stack frames. The Windows
    // linker default is only 1 MiB; one screenshot toolbar frame alone exceeds
    // that budget. Reserve 8 MiB for the UI/main thread, keeping the linker's
    // default commit size so unused stack pages do not consume physical memory.
    // Scope this to our executable rather than changing dependency compilation
    // flags or RUST_MIN_STACK (which does not configure the main thread).
    let flag = match std::env::var("CARGO_CFG_TARGET_ENV").as_deref() {
        Ok("msvc") => "/STACK:8388608",
        Ok("gnu") => "-Wl,--stack,8388608",
        _ => return,
    };
    println!("cargo:rustc-link-arg-bin=dock-mapper={flag}");
}
