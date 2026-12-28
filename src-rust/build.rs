fn stamp_git_sha() {
    let git_dir = std::path::Path::new("..").join(".git");
    if git_dir.exists() {
        let head = git_dir.join("HEAD");
        println!("cargo:rerun-if-changed={}", head.display());
        if let Ok(contents) = std::fs::read_to_string(&head) {
            if let Some(rel_ref) = contents.trim().strip_prefix("ref: ") {
                println!("cargo:rerun-if-changed={}", git_dir.join(rel_ref).display());
            }
        }
    }
    let sha = std::process::Command::new("git")
        .args(["rev-parse", "--short=7", "HEAD"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().to_owned())
        .unwrap_or_default();
    println!("cargo:rustc-env=HOVER_GIT_SHA={sha}");
}

fn main() {
    stamp_git_sha();
    #[cfg(feature = "desktop")]
    tauri_build::build();
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rerun-if-changed=native/desktop.m");
        println!("cargo:rerun-if-changed=native/studio-input.m");
        println!("cargo:rerun-if-changed=native/system-plane.h");
        cc::Build::new()
            .file("native/desktop.m")
            .file("native/studio-input.m")
            .flag("-fobjc-arc")
            .flag("-fblocks")
            .flag("-mmacosx-version-min=14.0")
            .compile("desktop");
        // Objective-C availability checks use the Apple compiler runtime on older deployment targets.
        let clang = std::process::Command::new("xcrun")
            .args(["clang", "-print-resource-dir"])
            .output()
            .expect("Apple command line tools required");
        assert!(
            clang.status.success(),
            "xcrun clang -print-resource-dir failed: {}",
            String::from_utf8_lossy(&clang.stderr)
        );
        let root = String::from_utf8(clang.stdout).expect("Toolchain location");
        let root = root.trim();
        assert!(!root.is_empty(), "Empty clang resource directory");
        println!("cargo:rustc-link-search=native={root}/lib/darwin");
        println!("cargo:rustc-link-lib=static=clang_rt.osx");
        for library in [
            "AppKit",
            "CoreGraphics",
            "QuartzCore",
            "Foundation",
            "ApplicationServices",
            "Vision",
            "ImageIO",
            "ScreenCaptureKit",
            "CoreMedia",
            "CoreVideo",
            "VideoToolbox",
            "AVFoundation",
            "CoreAudio",
            "AudioToolbox",
        ] {
            println!("cargo:rustc-link-lib=framework={library}");
        }
    }
}
