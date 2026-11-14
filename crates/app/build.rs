fn main() {
    let config = slint_build::CompilerConfiguration::new()
        .with_style("fluent".into())
        .with_default_translation_context(slint_build::DefaultTranslationContext::None)
        .with_bundled_translations("../../lang");
    println!("cargo:rerun-if-changed=../../lang");
    // The cafe a build is for (crates/app/src/brand.rs).
    for var in ["ALPHA_POS_BRAND", "ALPHA_POS_UPDATE_URL", "ALPHA_POS_SMART_COIN"] {
        println!("cargo:rerun-if-env-changed={var}");
    }
    slint_build::compile_with_config("../../ui/app.slint", config).expect("Slint UI failed to compile");
    windows_resources();
}

/// Windows builds only: the exe icon, version info (Explorer > Properties >
/// Details, the Task Manager name) and the application manifest. Cross builds
/// use llvm-mingw's llvm-windres from tools/build-windows.sh.
fn windows_resources() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let icon = root.join("assets/brand/alpha-pos.ico");
    println!("cargo:rerun-if-changed={}", icon.display());
    let manifest = std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("alpha-pos.manifest");
    std::fs::write(&manifest, WINDOWS_MANIFEST).expect("write the Windows manifest");
    let mut res = winresource::WindowsResource::new();
    res.set_icon(&icon.to_string_lossy())
        .set_manifest_file(&manifest.to_string_lossy())
        .set("ProductName", "Alpha POS")
        .set("FileDescription", "Alpha POS")
        .set("CompanyName", "Alpha POS")
        // ASCII only: llvm-windres reads these strings as code page 1252.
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
