fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    let var = |k| std::env::var(k).unwrap_or_default();
    // Games look up `NP_GetData`, not the stdcall-decorated `NP_GetData@4`.
    if var("CARGO_CFG_TARGET_ARCH") == "x86"
        && var("CARGO_CFG_TARGET_OS") == "windows"
        && var("CARGO_CFG_TARGET_ENV") == "gnu"
    {
        println!("cargo::rustc-link-arg-cdylib=-Wl,--kill-at");
    }
}
