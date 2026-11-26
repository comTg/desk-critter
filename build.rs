use std::{env, path::PathBuf, process::Command};

fn main() {
    for file in [
        "tools/windows.rc",
        "tools/windows.manifest",
        "assets/icon/DeskCritter.ico",
    ] {
        println!("cargo:rerun-if-changed={file}");
    }
    println!("cargo:rerun-if-env-changed=WINDRES");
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
        let mut compiler = Command::new("rc.exe");
        compiler
            .args(["/nologo", "/fo"])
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
