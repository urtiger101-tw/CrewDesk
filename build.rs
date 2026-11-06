use std::{env, fs, path::PathBuf, process::Command};

fn main() {
    // The Slint shell compiles on every desktop target; the Windows icon below is extra.
    #[cfg(feature = "desktop")]
    slint_build::compile_with_config(
        "ui/main.slint",
        slint_build::CompilerConfiguration::new().with_style("fluent-dark".into()),
    )
    .expect("CrewDesk Slint UI must compile");
    println!("cargo:rerun-if-changed=assets/crewdesk/crewdesk.ico");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows")
        || env::var_os("CARGO_FEATURE_DESKTOP").is_none()
    {
        return;
    }

    let host = env::var("HOST").expect("Cargo must set HOST");
    let arch = if host.starts_with("x86_64-") {
        "x64"
    } else if host.starts_with("aarch64-") {
        "arm64"
    } else if host.starts_with("i686-") {
        "x86"
    } else {
        panic!(
            "CrewDesk desktop icon needs a Windows host and Windows SDK rc.exe; unsupported host: {host}"
        );
    };
    if !host.contains("-windows-") {
        panic!("CrewDesk desktop icon needs a Windows host with the Windows SDK resource compiler");
    }
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc") {
        panic!(
            "CrewDesk desktop icon requires a Windows MSVC target to link the SDK resource file"
        );
    }

    let program_files = env::var_os("ProgramFiles(x86)")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Program Files (x86)"));
    let sdk_bin = program_files.join(r"Windows Kits\10\bin");
    let mut versions: Vec<_> = fs::read_dir(&sdk_bin)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let version = entry.file_name().to_string_lossy().into_owned();
            let parts: Option<Vec<u32>> =
                version.split('.').map(|part| part.parse().ok()).collect();
            let rc = entry.path().join(arch).join("rc.exe");
            parts
                .filter(|parts| parts.len() == 4 && rc.is_file())
                .map(|parts| (parts, rc))
        })
        .collect();
    versions.sort_by(|a, b| a.0.cmp(&b.0));
    let rc = versions.last().map(|(_, path)| path).unwrap_or_else(|| {
        panic!("CrewDesk desktop icon requires Windows SDK rc.exe under {}\\<SDK version>\\{arch}\\rc.exe. Install the Windows 10 or 11 SDK and retry.", sdk_bin.display())
    });

    let out = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo must set OUT_DIR"));
    let icon = PathBuf::from(
        env::var_os("CARGO_MANIFEST_DIR").expect("Cargo must set CARGO_MANIFEST_DIR"),
    )
    .join("assets/crewdesk/crewdesk.ico");
    let source = out.join("crewdesk-icon.rc");
    let resource = out.join("crewdesk-icon.res");
    // Forward slashes avoid RC string escape sequences in the absolute path.
    fs::write(
        &source,
        format!(
            "#pragma code_page(65001)\n1 ICON \"{}\"\n",
            icon.display().to_string().replace('\\', "/")
        ),
    )
    .expect("cannot write CrewDesk icon resource script");
    let status = Command::new(rc)
        .arg("/nologo")
        .arg("/fo")
        .arg(&resource)
        .arg(&source)
        .status()
        .unwrap_or_else(|error| {
            panic!(
                "could not start Windows SDK resource compiler {}: {error}",
                rc.display()
            )
        });
    assert!(
        status.success(),
        "Windows SDK resource compiler {} failed with {status}",
        rc.display()
    );
    println!("cargo:rustc-link-arg-bin=crewdesk={}", resource.display());
}
