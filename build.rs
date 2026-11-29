use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

fn main() {
    for file in [
        "tools/windows.rc",
        "tools/windows.manifest",
        "assets/icon/DeskCritter.ico",
    ] {
        println!("cargo:rerun-if-changed={file}");
    }
    println!("cargo:rerun-if-env-changed=WINDRES");
    println!("cargo:rerun-if-env-changed=RC");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo OUT_DIR"));
    let target = env::var("TARGET").expect("Cargo TARGET");
    let resource = out.join("desk-critter.res");
    let mut compiler = if target.ends_with("-gnu") {
        println!("cargo:rustc-link-arg-bin=desk-critter=-Wl,--subsystem,windows");
        let machine = target.split('-').next().expect("target architecture");
        let windres = env::var_os("WINDRES")
            .unwrap_or_else(|| format!("{machine}-w64-mingw32-windres").into());
        let mut compiler = Command::new(windres);
        compiler
            .args(["-O", "coff", "-i", "windows.rc", "-o"])
            .arg(&resource);
        compiler
    } else {
        let mut compiler = Command::new(msvc_resource_compiler());
        // The manifest resource type is the one constant windows.rc takes from
        // winuser.h. Defining it here spares rc.exe the SDK and MSVC headers.
        compiler
            .args(["/nologo", "/d", "RT_MANIFEST=24", "/fo"])
            .arg(&resource)
            .arg("windows.rc");
        println!("cargo:rustc-link-arg-bin=desk-critter=/MANIFEST:NO");
        compiler
    };
    let status = compiler
        .current_dir("tools")
        .status()
        .expect("could not start the Windows resource compiler");
    assert!(
        status.success(),
        "could not compile the Windows icon and manifest"
    );
    println!(
        "cargo:rustc-link-arg-bin=desk-critter={}",
        resource.display()
    );
}

// rc.exe is on PATH only inside a Visual Studio developer prompt. Elsewhere,
// take the newest one for this host from the installed Windows SDK.
fn msvc_resource_compiler() -> PathBuf {
    if let Some(compiler) = env::var_os("RC") {
        return compiler.into();
    }
    let on_path = env::var_os("PATH")
        .is_some_and(|path| env::split_paths(&path).any(|folder| folder.join("rc.exe").is_file()));
    if on_path {
        return "rc.exe".into();
    }
    ["/reg:64", "/reg:32"]
        .into_iter()
        .find_map(|view| sdk_compiler(&sdk_root(view)?))
        .unwrap_or_else(|| "rc.exe".into())
}

fn sdk_compiler(root: &Path) -> Option<PathBuf> {
    let host = env::var("HOST").ok()?;
    let tools = match host.split('-').next()? {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        _ => "x86",
    };
    fs::read_dir(root.join("bin"))
        .ok()?
        .filter_map(|entry| Some(entry.ok()?.path().join(tools).join("rc.exe")))
        .filter(|compiler| compiler.is_file())
        .max_by_key(|compiler| sdk_version(compiler))
}

// `<root>/bin/10.0.18362.0/x64/rc.exe` sorts by its numeric version folder.
fn sdk_version(compiler: &Path) -> Vec<u32> {
    compiler
        .ancestors()
        .nth(2)
        .and_then(Path::file_name)
        .and_then(|name| name.to_str())
        .unwrap_or_default()
        .split('.')
        .map(|part| part.parse().unwrap_or(0))
        .collect()
}

fn sdk_root(view: &str) -> Option<PathBuf> {
    let output = Command::new("reg")
        .args([
            "query",
            r"HKLM\SOFTWARE\Microsoft\Windows Kits\Installed Roots",
            "/v",
            "KitsRoot10",
            view,
        ])
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&output.stdout);
    let (_, value) = text.lines().find_map(|line| line.split_once("REG_SZ"))?;
    let root = Path::new(value.trim());
    root.is_dir().then(|| root.to_path_buf())
}
