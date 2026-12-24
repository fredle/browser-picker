/// DLLs the program may use but a link with a rule does not: loaded on first
/// use instead of at every start.
const ON_FIRST_USE: &[&str] = &[
    "advapi32.dll",
    "combase.dll",
    "dwmapi.dll",
    "gdi32.dll",
    "imm32.dll",
    "normaliz.dll",
    "ole32.dll",
    "oleaut32.dll",
    "shell32.dll",
    "uiautomationcore.dll",
    "winhttp.dll",
];

fn main() {
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bins=delayimp.lib");
        for dll in ON_FIRST_USE {
            println!("cargo:rustc-link-arg-bins=/DELAYLOAD:{dll}");
        }
        // Not an error if one of them is not used at all.
        println!("cargo:rustc-link-arg-bins=/IGNORE:4199");
    }
    println!("cargo:rerun-if-changed=../../assets/browser_picker.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../../assets/browser_picker.ico");
        res.set("FileDescription", "Browser Picker");
        res.set("ProductName", "Browser Picker");
        res.set("OriginalFilename", "browser_picker.exe");
        if let Err(e) = res.compile() {
            // An icon is cosmetic - never fail the build over it.
            println!("cargo:warning=icon not embedded: {e}");
        }
    }
}
