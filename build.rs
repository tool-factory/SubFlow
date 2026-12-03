use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=assets/app.rc");
    println!("cargo:rerun-if-changed=assets/icon.ico");

    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os != "windows" {
        return;
    }

    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    let target_arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR not set"));
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let assets_dir = manifest_dir.join("assets");

    if target_env == "msvc" {
        let res_path = out_dir.join("subflow_icon.res");
        if compile_with_msvc_rc(&assets_dir, &res_path, &target_arch) {
            println!("cargo:rustc-link-arg-bin=subflow={}", res_path.display());
            return;
        }
        println!(
            "cargo:warning=Could not compile Windows icon resource (rc.exe not found for {target_arch}-msvc); building without embedded exe icon."
        );
        return;
    }

    // GNU / LLVM-MinGW (`gnullvm`, `gnu`)
    let obj_path = out_dir.join("subflow_icon.o");
    let mut windres_candidates: Vec<&str> = Vec::new();
    match target_arch.as_str() {
        "x86_64" => windres_candidates.push("x86_64-w64-mingw32-windres"),
        "aarch64" => windres_candidates.push("aarch64-w64-mingw32-windres"),
        "x86" => windres_candidates.push("i686-w64-mingw32-windres"),
        _ => {}
    }
    windres_candidates.push("llvm-windres");
    windres_candidates.push("windres");

    for tool in windres_candidates {
        let status = Command::new(tool)
            .current_dir(&assets_dir)
            .arg("app.rc")
            .args(["-O", "coff", "-o"])
            .arg(&obj_path)
            .status();
        if let Ok(st) = status
            && st.success()
        {
            println!("cargo:rustc-link-arg-bin=subflow={}", obj_path.display());
            return;
        }
    }

    println!(
        "cargo:warning=Could not compile Windows icon resource (no windres tool succeeded for {target_arch}-{target_env}); building without embedded exe icon."
    );
}

fn compile_with_msvc_rc(assets_dir: &Path, res_path: &Path, target_arch: &str) -> bool {
    let mut candidates = vec![PathBuf::from("rc.exe")];
    let sdk_arch = match target_arch {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        "x86" => "x86",
        _ => "x64",
    };

    let kits_bin = Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
    if let Ok(entries) = std::fs::read_dir(kits_bin) {
        let mut versions: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        versions.sort();
        versions.reverse();
        for ver in versions {
            let rc = ver.join(sdk_arch).join("rc.exe");
            if rc.is_file() {
                candidates.push(rc);
            }
        }
    }

    for rc in candidates {
        let status = Command::new(&rc)
            .current_dir(assets_dir)
            .arg("/nologo")
            .arg("/fo")
            .arg(res_path)
            .arg("app.rc")
            .status();
        if let Ok(st) = status
            && st.success()
        {
            return true;
        }
    }
    false
}
