// Packs the installer.
//
//   ALPHA_POS_EXE      required: the release alpha-pos.exe to install. It is
//                      zstd-compressed into the installer binary.
//   ALPHA_POS_VERSION  optional: the version shown and registered; defaults to
//                      [workspace.package] version in the repo's Cargo.toml.
//
//   ALPHA_POS_BRAND_KIT optional: the cafe's kit, as for the app ("shehir" =
//                      Şehir Cafe, "sultan" = Sultan Tandir: its icon, name
//                      and colours); default
//                      Smart Food's (every Alpha POS build's own look).
//
// Also takes the 256 px logo out of the kit's .ico and, for Windows targets,
// embeds the icon, version info and manifest.

use std::io::Write;
use std::path::{Path, PathBuf};

fn main() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());

    // The app.
    println!("cargo:rerun-if-env-changed=ALPHA_POS_EXE");
    let exe = match std::env::var_os("ALPHA_POS_EXE") {
        Some(path) if !path.is_empty() => PathBuf::from(path),
        _ => fail(
            "ALPHA_POS_EXE is not set. Point it at the release alpha-pos.exe to embed, e.g.\n  \
             ALPHA_POS_EXE=$PWD/dist/windows/alpha-pos.exe (tools/build-installer.sh does this)",
        ),
    };
    println!("cargo:rerun-if-changed={}", exe.display());
    let app = std::fs::read(&exe).unwrap_or_else(|e| fail(&format!("ALPHA_POS_EXE={}: {e}", exe.display())));
    if !app.starts_with(b"MZ") {
        fail(&format!("ALPHA_POS_EXE={} is not a Windows .exe", exe.display()));
    }
    write(&out.join("payload.zst"), &compress(&app).unwrap_or_else(|e| fail(&format!("zstd: {e}"))));
    println!("cargo:rustc-env=ALPHA_POS_PAYLOAD_SIZE={}", app.len());

    // Its version.
    println!("cargo:rerun-if-env-changed=ALPHA_POS_VERSION");
    let version = match std::env::var("ALPHA_POS_VERSION") {
        Ok(v) if !v.trim().is_empty() => v.trim().to_string(),
        _ => workspace_version(&root.join("Cargo.toml")),
    };
    println!("cargo:rustc-env=ALPHA_POS_VERSION={version}");

    // The cafe's kit (crates/app/src/brand.rs).
    println!("cargo:rerun-if-env-changed=ALPHA_POS_BRAND_KIT");
    let kit = std::env::var("ALPHA_POS_BRAND_KIT").map(|k| k.trim().to_lowercase()).unwrap_or_default();
    let kit = if kit.is_empty() { "smartfood".to_string() } else { kit };
    let brand = match kit.as_str() {
        "smartfood" => Brand { ico: "assets/brand/alpha-pos.ico", product: "Alpha POS", setup: "AlphaPOS-Setup" },
        "shehir" => Brand { ico: "assets/brand/shehir/shehir.ico", product: "Sehir Cafe", setup: "SehirCafe-AlphaPOS-Setup" },
        "sultan" => Brand { ico: "assets/brand/sultan/sultan.ico", product: "Sultan Tandir", setup: "SultanTandir-AlphaPOS-Setup" },
        other => fail(&format!("ALPHA_POS_BRAND_KIT={other} is not a brand kit (smartfood, shehir, sultan)")),
    };
    println!("cargo:rustc-env=ALPHA_POS_KIT={kit}");

    // The logo: the 256 px PNG inside the kit's app icon (scaled to the screen at run time).
    let ico_path = root.join(brand.ico);
    println!("cargo:rerun-if-changed={}", ico_path.display());
    let ico = std::fs::read(&ico_path).unwrap_or_else(|e| fail(&format!("{}: {e}", ico_path.display())));
    let logo = ico_png(&ico, 256).unwrap_or_else(|| fail(&format!("{} has no 256 px PNG image (tools/make-ico.py makes one)", brand.ico)));
    write(&out.join("logo.png"), logo);

    let config = slint_build::CompilerConfiguration::new()
        .with_library_paths(std::collections::HashMap::from([("kit".to_string(), root.join(format!("crates/setup/ui/kit-{kit}.slint")))]));
    slint_build::compile_with_config("ui/setup.slint", config).expect("Slint UI failed to compile");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        windows_resources(&ico_path, &version, &out, &brand);
    }
}

/// What a kit's installer is called (ASCII: llvm-windres reads code page 1252).
struct Brand {
    ico: &'static str,
    product: &'static str,
    setup: &'static str,
}

/// One zstd frame with content size and checksum. The window covers the
/// whole exe (the setup's decoder accepts up to 64 MiB).
fn compress(data: &[u8]) -> std::io::Result<Vec<u8>> {
    let window_log = (usize::BITS - data.len().max(1).leading_zeros()).clamp(20, 26);
    let mut encoder = zstd::stream::Encoder::new(Vec::with_capacity(data.len() / 2), 19)?;
    encoder.include_checksum(true)?;
    encoder.include_contentsize(true)?;
    encoder.set_pledged_src_size(Some(data.len() as u64))?;
    encoder.long_distance_matching(true)?;
    encoder.window_log(window_log)?;
    encoder.write_all(data)?;
    encoder.finish()
}

fn windows_resources(icon: &Path, version: &str, out: &Path, brand: &Brand) {
    let manifest = out.join("setup.manifest");
    write(&manifest, WINDOWS_MANIFEST.as_bytes());
    let mut parts = version.split(['.', '-', '+']).map(|p| p.parse::<u16>().unwrap_or(0));
    let mut packed = 0u64;
    for shift in [48, 32, 16] {
        packed |= u64::from(parts.next().unwrap_or(0)) << shift;
    }
    let mut res = winresource::WindowsResource::new();
    res.set_icon(&icon.to_string_lossy())
        .set_manifest_file(&manifest.to_string_lossy())
        .set_version_info(winresource::VersionInfo::FILEVERSION, packed)
        .set_version_info(winresource::VersionInfo::PRODUCTVERSION, packed)
        .set("FileVersion", version)
        .set("ProductVersion", version)
        .set("ProductName", brand.product)
        .set("FileDescription", &format!("{} Setup", brand.product))
        .set("CompanyName", "Alpha POS")
        // ASCII only: llvm-windres reads these strings as code page 1252.
        .set("LegalCopyright", "Copyright (C) Alpha POS")
        .set("OriginalFilename", &format!("{}.exe", brand.setup))
        .set("InternalName", brand.setup);
    res.compile().expect("Windows resources failed to compile");
}

/// The image of `size` px in an .ico, when it is stored as PNG.
fn ico_png(ico: &[u8], size: u32) -> Option<&[u8]> {
    let u16_at = |at: usize| Some(u16::from_le_bytes(ico.get(at..at + 2)?.try_into().ok()?));
    let u32_at = |at: usize| Some(u32::from_le_bytes(ico.get(at..at + 4)?.try_into().ok()?));
    for i in 0..usize::from(u16_at(4)?) {
        let entry = 6 + 16 * i;
        let width = match *ico.get(entry)? {
            0 => 256,
            w => u32::from(w),
        };
        let (len, offset) = (u32_at(entry + 8)? as usize, u32_at(entry + 12)? as usize);
        let data = ico.get(offset..offset + len)?;
        if width == size && data.starts_with(b"\x89PNG") {
            return Some(data);
        }
    }
    None
}

fn workspace_version(cargo_toml: &Path) -> String {
    println!("cargo:rerun-if-changed={}", cargo_toml.display());
    let text = std::fs::read_to_string(cargo_toml).unwrap_or_default();
    let mut in_package = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            in_package = line == "[workspace.package]";
        } else if in_package {
            if let Some(value) = line.strip_prefix("version").and_then(|r| r.trim_start().strip_prefix('=')) {
                return value.trim().trim_matches('"').to_string();
            }
        }
    }
    fail("ALPHA_POS_VERSION is not set and the root Cargo.toml has no [workspace.package] version")
}

fn write(path: &Path, data: &[u8]) {
    std::fs::write(path, data).unwrap_or_else(|e| fail(&format!("{}: {e}", path.display())));
}

fn fail(message: &str) -> ! {
    eprintln!("\nalpha-pos-setup: {message}\n");
    std::process::exit(1);
}

/// No admin rights (also stops Windows treating "Setup" in the name as an
/// installer that needs elevation), Windows 10/11 behaviour, per-monitor DPI,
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
