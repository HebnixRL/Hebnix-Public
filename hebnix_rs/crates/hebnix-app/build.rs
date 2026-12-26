// build script:
//  - embed a per-monitor-v2 dpi manifest (applies before any window exists,
//    dodges the ambiguous default-dpi mode behind the mixed-dpi drag bugs)
//  - embed hebnix.ico as the exe icon plus a per-bin version block

use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=hebnix.rc");
    println!("cargo:rerun-if-changed=assets/hebnix.ico");

    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        use embed_manifest::{embed_manifest, manifest::{DpiAwareness, ExecutionLevel, HeapType}, new_manifest};

        embed_manifest(
            new_manifest("Hebnix.HebnixApp")
                .requested_execution_level(ExecutionLevel::AsInvoker)
                .dpi_awareness(DpiAwareness::PerMonitorV2Only)
                // about 10 MB less private memory than the default heap
                .heap_type(HeapType::SegmentHeap),
        )
        .expect("failed to embed application manifest");

        embed_version_resources();
    }
}

fn embed_version_resources() {
    let version = app_version();

    let mut parts: Vec<u16> = version
        .split(['.', '-', '+'])
        .filter_map(|p| p.parse().ok())
        .collect();

    parts.resize(4, 0);

    for (bin, description) in [("hebnix", "Hebnix")] {
        let rc = write_version_rc(bin, description, &version, &parts);

        embed_resource::compile_for(rc, [bin], embed_resource::NONE)
            .manifest_optional()
            .expect("failed to embed version resource");
    }
}

/// packaging/stamp-version.sh writes the same version into Cargo.toml and
/// app.rs's APP_VERSION. Reading app.rs here reran this script on every app.rs edit.
fn app_version() -> String {
    std::env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.0.0".into())
}

fn write_version_rc(bin: &str, description: &str, version: &str, parts: &[u16]) -> PathBuf {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let icon = manifest_dir.join("assets").join("hebnix.ico");

    let source = std::fs::read_to_string(manifest_dir.join("hebnix.rc")).unwrap_or_default();

    let base = source.replace(
        "\"assets/hebnix.ico\"",
        &format!("\"{}\"", icon.display().to_string().replace('\\', "\\\\")),
    );

    let out =
        PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR")).join(format!("{bin}.rc"));

    let body = format!(
        r#"{base}
1 VERSIONINFO
FILEVERSION {major},{minor},{patch},{build}
PRODUCTVERSION {major},{minor},{patch},{build}
FILEOS 0x40004L
FILETYPE 0x1L
BEGIN
    BLOCK "StringFileInfo"
    BEGIN
        BLOCK "040904b0"
        BEGIN
            VALUE "CompanyName", "Hebnix"
            VALUE "FileDescription", "{description}"
            VALUE "FileVersion", "{version}"
            VALUE "InternalName", "{bin}"
            VALUE "OriginalFilename", "{bin}.exe"
            VALUE "ProductName", "Hebnix"
            VALUE "ProductVersion", "{version}"
        END
    END
    BLOCK "VarFileInfo"
    BEGIN
        VALUE "Translation", 0x409, 1200
    END
END
"#,
        major = parts[0],
        minor = parts[1],
        patch = parts[2],
        build = parts[3],
    );

    std::fs::write(&out, body).expect("failed to write generated version resource");

    out
}
