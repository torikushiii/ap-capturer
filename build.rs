fn main() {
    let icon_path = "src/assets/icon.ico";
    println!("cargo:rerun-if-changed={icon_path}");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        winresource::WindowsResource::new()
            .set_icon(icon_path)
            .compile()
            .expect("embedding icon.ico");
        // The desktop app always needs WinDivert, so ask Windows to elevate
        // it on launch (UAC prompt on double-click). `kibo` stays unelevated:
        // its replay/live commands do not need administrator rights. Release
        // only: the bin's unit-test harness links with the same arguments and
        // would otherwise need elevation to run under `cargo test`.
        if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc")
            && std::env::var("PROFILE").as_deref() == Ok("release")
        {
            println!("cargo:rustc-link-arg-bin=ap-capture=/MANIFEST:EMBED");
            println!(
                "cargo:rustc-link-arg-bin=ap-capture=/MANIFESTUAC:level='requireAdministrator' uiAccess='false'"
            );
        }
    }
}
