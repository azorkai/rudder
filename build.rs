//! Embeds the Windows executable icon and version info. It only does something when the build
//! runs on Windows for a Windows target and the resource compiler (`rc.exe`) is available; on
//! any other machine, or without the tool, the build continues with a warning and the exe simply
//! has the default icon. The release workflow builds on a Windows runner, which has `rc.exe`.

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-changed=assets/rudder.ico");
    embed_windows_icon();
}

#[cfg(windows)]
fn embed_windows_icon() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let result = std::panic::catch_unwind(|| {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/rudder.ico");
        res.set("ProductName", "rudder");
        res.set(
            "FileDescription",
            "rudder - a fast, lightweight native Kubernetes desktop GUI",
        );
        res.compile()
    });
    match result {
        Ok(Ok(())) => {}
        Ok(Err(e)) => println!(
            "cargo::warning=rudder: Windows icon not embedded ({e}); continuing without it"
        ),
        Err(_) => println!(
            "cargo::warning=rudder: Windows icon not embedded (resource tool failed); continuing without it"
        ),
    }
}

#[cfg(not(windows))]
fn embed_windows_icon() {}
