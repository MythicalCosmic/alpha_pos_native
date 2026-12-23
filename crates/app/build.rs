use std::path::Path;

/// The brand kits this till can be built as (crates/app/src/brand.rs).
const KITS: [&str; 3] = ["smartfood", "shehir", "sultan"];

fn main() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    // The cafe a build is for (crates/app/src/brand.rs).
    for var in ["ALPHA_POS_BRAND_KIT", "ALPHA_POS_BRAND", "ALPHA_POS_UPDATE_URL", "ALPHA_POS_SMART_COIN"] {
        println!("cargo:rerun-if-env-changed={var}");
    }
    let kit = std::env::var("ALPHA_POS_BRAND_KIT").map(|k| k.trim().to_lowercase()).unwrap_or_default();
    let kit = if kit.is_empty() { "smartfood".to_string() } else { kit };
    if !KITS.contains(&kit.as_str()) {
        panic!("ALPHA_POS_BRAND_KIT={kit} is not a brand kit; use one of {KITS:?}");
    }
    // One cafe's tills never take another cafe's releases.
    if kit != "smartfood" && std::env::var("ALPHA_POS_UPDATE_URL").is_ok_and(|u| u.to_lowercase().contains("smartfood")) {
        panic!("ALPHA_POS_UPDATE_URL points at Smart Food's update channel in a {kit} build");
    }
    let loyalty = kit == "smartfood"
        && !std::env::var("ALPHA_POS_SMART_COIN").is_ok_and(|v| v.eq_ignore_ascii_case("off") || v == "0" || v.eq_ignore_ascii_case("false"));
    println!("cargo:rustc-env=ALPHA_POS_KIT={kit}");
    println!("cargo:rustc-env=ALPHA_POS_LOYALTY={}", if loyalty { "on" } else { "off" });
    // The receipt logo built into this kit (a cafe's own logo.png replaces it).
    let receipt_logo = match kit.as_str() {
        "shehir" => root.join("assets/brand/shehir/receipt-logo.png"),
        "sultan" => root.join("assets/brand/sultan/receipt-logo.png"),
        _ => root.join("assets/brand/receipt-logo.png"),
    };
    println!("cargo:rerun-if-changed={}", receipt_logo.display());
    println!("cargo:rustc-env=ALPHA_POS_RECEIPT_LOGO={}", receipt_logo.canonicalize().unwrap_or(receipt_logo).display());

    // The kit's screens: `import { … } from "@brand";` in ui/*.slint.
    let brand = root.join(format!("ui/brand/{kit}.slint"));
    let config = slint_build::CompilerConfiguration::new()
        .with_style("fluent".into())
        .with_default_translation_context(slint_build::DefaultTranslationContext::None)
        .with_bundled_translations("../../lang")
        .with_library_paths(std::collections::HashMap::from([("brand".to_string(), brand)]));
    println!("cargo:rerun-if-changed=../../lang");
    println!("cargo:rerun-if-changed=../../ui/brand");
    slint_build::compile_with_config("../../ui/app.slint", config).expect("Slint UI failed to compile");
    windows_resources(&root, &kit);
}

/// Windows builds only: the exe icon, version info (Explorer > Properties >
/// Details, the Task Manager name) and the application manifest. Cross builds
/// use llvm-mingw's llvm-windres from tools/build-windows.sh.
fn windows_resources(root: &Path, kit: &str) {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    // ASCII only: llvm-windres reads these strings as code page 1252.
    let (icon, product, description) = match kit {
        "shehir" => (root.join("assets/brand/shehir/shehir.ico"), "Sehir Cafe", "Sehir Cafe - Alpha POS"),
        "sultan" => (root.join("assets/brand/sultan/sultan.ico"), "Sultan Tandir", "Sultan Tandir - Alpha POS"),
        _ => (root.join("assets/brand/alpha-pos.ico"), "Alpha POS", "Alpha POS"),
    };
    println!("cargo:rerun-if-changed={}", icon.display());
    let manifest = std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("alpha-pos.manifest");
    std::fs::write(&manifest, WINDOWS_MANIFEST).expect("write the Windows manifest");
    let mut res = winresource::WindowsResource::new();
    res.set_icon(&icon.to_string_lossy())
        .set_manifest_file(&manifest.to_string_lossy())
        .set("ProductName", product)
        .set("FileDescription", description)
        .set("CompanyName", "Alpha POS")
        .set("LegalCopyright", "Copyright (C) Alpha POS")
        .set("OriginalFilename", "alpha-pos.exe")
        .set("InternalName", "alpha-pos");
    res.compile().expect("Windows resources failed to compile (cross builds: use tools/build-windows.sh)");
}

/// No admin rights, Windows 10/11 behaviour, per-monitor DPI from the start,
/// themed common controls.
const WINDOWS_MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
      </requestedPrivileges>
    </security>
  </trustInfo>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
      <supportedOS Id="{1f676c76-80e1-4239-95bb-83d0f6d0da78}"/>
      <supportedOS Id="{4a2f28e3-53b9-4441-ba9c-d69d4a4a6e38}"/>
      <supportedOS Id="{35138b9a-5d96-4fbd-8e2d-a2440225f93a}"/>
    </application>
  </compatibility>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/pm</dpiAware>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
    </windowsSettings>
  </application>
  <dependency>
    <dependentAssembly>
      <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
    </dependentAssembly>
  </dependency>
</assembly>
"#;
