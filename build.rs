fn main() {
    let icon_path = "src/assets/icon.ico";
    println!("cargo:rerun-if-changed={icon_path}");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        winresource::WindowsResource::new()
            .set_icon(icon_path)
            .compile()
            .expect("embedding icon.ico");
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
