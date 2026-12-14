use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    // GPUI 深度组件树在 Windows Debug/Release 下需要更大的主线程栈空间（默认 1MB 会触发 0xc000041d 栈溢出）。
    // 必须在任何图标资源提前返回之前无条件声明，且不与后续 .res 链接参数互相覆盖。
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg=/STACK:16777216");
    }

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap_or_default());
    let ico_path = manifest_dir
        .join("..")
        .join("..")
        .join("resources")
        .join("icons")
        .join("icon.ico");
    println!("cargo:rerun-if-changed={}", ico_path.display());

    if !ico_path.is_file() {
        println!(
            "cargo:warning=未找到应用图标 {}，跳过 Windows EXE 图标资源嵌入",
            ico_path.display()
        );
        return;
    }

    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap_or_default());
    let rc_path = out_dir.join("dock_mapper_icon.rc");
    let res_path = out_dir.join("dock_mapper_icon.res");

    let canonical_ico = fs::canonicalize(&ico_path).unwrap_or(ico_path);
    let ico_str = canonical_ico
        .to_string_lossy()
        .trim_start_matches(r"\\?\")
        .replace('\\', "/");
    let rc_content = format!("1 ICON \"{ico_str}\"\n");
    if let Err(err) = fs::write(&rc_path, rc_content) {
        println!("cargo:warning=写入资源脚本失败：{err}");
        return;
    }

    let Some(rc_tool) = find_rc_tool() else {
        println!("cargo:warning=未检测到 rc.exe 或 llvm-rc.exe，EXE 图标将回退到运行时 WM_SETICON");
        return;
    };

    let status = if rc_tool
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case("llvm-rc.exe"))
    {
        Command::new(&rc_tool)
            .arg("/FO")
            .arg(&res_path)
            .arg(&rc_path)
            .status()
    } else {
        Command::new(&rc_tool)
            .arg("/nologo")
            .arg("/fo")
            .arg(&res_path)
            .arg(&rc_path)
            .status()
    };

    match status {
        Ok(s) if s.success() && res_path.is_file() => {
            println!(
                "cargo:rustc-link-arg-bin=dock-mapper={}",
                res_path.display()
            );
        }
        Ok(s) => {
            println!(
                "cargo:warning=编译 Windows 图标资源失败（exit={s}），将回退运行时 WM_SETICON"
            );
        }
        Err(err) => {
            println!("cargo:warning=执行 {} 失败：{err}", rc_tool.display());
        }
    }
}

fn find_rc_tool() -> Option<PathBuf> {
    // 1. Prefer WindowsSdkDir if present in environment
    if let Ok(sdk_dir) = env::var("WindowsSdkDir") {
        let kits_bin = PathBuf::from(sdk_dir).join("bin");
        if let Some(found) = find_rc_in_kits_bin(&kits_bin) {
            return Some(found);
        }
    }

    // 2. Probe standard Windows 10/11 SDK x64 rc.exe
    let standard_kits = Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
    if let Some(found) = find_rc_in_kits_bin(standard_kits) {
        return Some(found);
    }

    // 3. Fall back to PATH rc.exe or llvm-rc.exe
    for tool in ["rc.exe", "llvm-rc.exe"] {
        if Command::new(tool).arg("/?").output().is_ok() {
            return Some(PathBuf::from(tool));
        }
    }
    None
}

fn find_rc_in_kits_bin(kits_bin: &Path) -> Option<PathBuf> {
    let entries = fs::read_dir(kits_bin).ok()?;
    let mut versions: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_dir())
        .collect();
    versions.sort();
    for dir in versions.into_iter().rev() {
        for arch in ["x64", "arm64", "x86"] {
            let candidate = dir.join(arch).join("rc.exe");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}
