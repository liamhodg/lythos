//! Package Lythos beside the bundler in Cargo's active profile directory.
//! `cargo run --release --locked -p lythos --bin lythos-bundle`

use std::path::Path;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let exe = std::env::current_exe()?;
    let out = exe.parent().ok_or("cannot locate the Cargo profile directory")?;
    #[cfg(target_os = "macos")]
    mac_bundle(out)?;
    #[cfg(not(target_os = "macos"))]
    folder(out);
    Ok(())
}

#[cfg(target_os = "macos")]
fn mac_bundle(out: &Path) -> Result<(), Box<dyn std::error::Error>> {
    use cef::build_util::{
        mac::{BundleInfo, bundle},
        metadata::get_cargo_metadata,
    };

    // CEF's build_bundle always compiles debug binaries. Build this profile once instead.
    let config = get_cargo_metadata()?.parse_bundle_metadata("lythos")?;
    let mut cargo = std::process::Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
    cargo.args(["build", "--locked", "-p", "lythos", "--bin", "lythos", "--bin", &config.helper_name]);
    if cfg!(feature = "selftest") {
        cargo.args(["--features", "selftest"]);
    }
    if out.ends_with("release") {
        cargo.arg("--release");
    }
    if !cargo.status()?.success() {
        return Err("could not build Lythos and its helper".into());
    }

    let info = BundleInfo::new("lythos", "app.lythos.Lythos", "Lythos", "English", semver::Version::parse(env!("CARGO_PKG_VERSION"))?);
    let app = bundle(out, out, "lythos", &config.helper_name, config.resources_path, info)?;
    associate_lys(&app);
    add_icon(&app);
    adhoc_sign(&app);
    println!("{}", app.display());
    if std::env::args().any(|a| a == "--dmg") {
        dmg(out, &app);
    }
    Ok(())
}

/// Linux and Windows need the Chromium libraries beside the executable in the unpacked archive.
#[cfg(not(target_os = "macos"))]
fn folder(out: &Path) {
    use std::fs;
    fn fail(m: String) -> ! {
        eprintln!("{m}");
        std::process::exit(1);
    }
    fn copy(from: &Path, to: &Path) {
        if let Err(e) = fs::copy(from, to) {
            fail(format!("cannot copy {}: {e}", from.display()));
        }
    }
    /// Chromium's libraries and data, not the other things cargo leaves in the folder.
    fn chromium(name: &str) -> bool {
        let ends = [".so", ".dll", ".pak", ".dat", ".bin", ".json"];
        ends.iter().any(|e| name.ends_with(e)) || name.contains(".so.") || matches!(name, "chrome-sandbox" | "CREDITS.html")
    }
    let platform = if cfg!(windows) { "windows" } else { "linux" };
    let program = if cfg!(windows) { "lythos.exe" } else { "lythos" };
    let library = if cfg!(windows) { "libcef.dll" } else { "libcef.so" };
    let runtime = [out.to_owned(), out.join("build")]
        .into_iter()
        .find(|dir| dir.join(library).is_file() && dir.join("locales").is_dir())
        .unwrap_or_else(|| fail(format!("no {library} and locales in {} or its build subdirectory", out.display())));
    let name = format!("lythos-{platform}");
    let dir = out.join(&name);
    let _ = fs::remove_dir_all(&dir);
    if let Err(e) = fs::create_dir_all(dir.join("locales")) {
        fail(format!("cannot create {}: {e}", dir.display()));
    }
    if !out.join(program).is_file() {
        fail(format!("build the app first: cargo build --release -p lythos (looked in {})", out.display()));
    }
    copy(&out.join(program), &dir.join(program));
    for e in fs::read_dir(&runtime).into_iter().flatten().flatten() {
        if e.path().is_file() && e.file_name().to_str().is_some_and(chromium) {
            copy(&e.path(), &dir.join(e.file_name()));
        }
    }
    for e in fs::read_dir(runtime.join("locales")).into_iter().flatten().flatten() {
        copy(&e.path(), &dir.join("locales").join(e.file_name()));
    }
    if !dir.join(library).is_file() || !dir.join("locales/en-US.pak").is_file() {
        fail(format!("incomplete Chromium runtime in {}", runtime.display()));
    }
    #[cfg(target_os = "linux")]
    linux_extras(&dir);
    // Windows' own tar writes zip files.
    let (packed, flags) = if cfg!(windows) { (out.join(format!("{name}.zip")), "-acf") } else { (out.join(format!("{name}.tar.gz")), "-czf") };
    let ok = std::process::Command::new("tar").arg(flags).arg(&packed).arg("-C").arg(out).arg(&name).status().is_ok_and(|s| s.success());
    println!("{}", if ok { packed.display().to_string() } else { format!("{} (not packed: tar failed)", dir.display()) });
}

/// A launcher, a desktop entry that claims `.lys`, and the icon.
#[cfg(target_os = "linux")]
fn linux_extras(dir: &Path) {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    // The Linux CEF build ships over a gigabyte of symbols. Strip only the packaged copy.
    if !std::process::Command::new("strip").arg("--strip-unneeded").arg(dir.join("libcef.so")).status().is_ok_and(|s| s.success()) {
        eprintln!("could not strip libcef.so, the bundle may be larger than necessary");
    }
    let _ = fs::write(dir.join("lythos.png"), include_bytes!("../../../../assets/icon/lythos-512.png"));
    let launcher = "#!/bin/sh\nd=\"$(dirname \"$(readlink -f \"$0\")\")\"\nexport LD_LIBRARY_PATH=\"$d${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}\"\nexec \"$d/lythos\" \"$@\"\n";
    let _ = fs::write(dir.join("lythos.sh"), launcher);
    // Pass the desktop file and deck paths as positional arguments, including paths with spaces.
    let desktop = r#"[Desktop Entry]
Type=Application
Name=Lythos
Comment=Editor for 3D camera decks
Exec=sh -c "exec \\"\\$(dirname \\"\\$(readlink -f \\"\\$0\\")\\")/lythos.sh\\" \\"\\$@\\"" %k %F
Icon=lythos
MimeType=application/x-lythos-deck;
Categories=Office;Presentation;
Terminal=false
"#;
    let _ = fs::write(dir.join("lythos.desktop"), desktop);
    for program in ["lythos", "lythos.sh"] {
        let _ = fs::set_permissions(dir.join(program), fs::Permissions::from_mode(0o755));
    }
}

/// Declare `.lys` as the app's document type, so Finder offers Lythos for it.
#[cfg(target_os = "macos")]
fn associate_lys(app: &Path) {
    let plist = app.join("Contents/Info.plist");
    let edit = |cmd: &str| {
        let _ = std::process::Command::new("/usr/libexec/PlistBuddy").arg("-c").arg(cmd).arg(&plist).status();
    };
    // The name at the top of the screen.
    edit("Set :CFBundleName Lythos");
    edit("Delete :CFBundleDocumentTypes");
    edit("Add :CFBundleDocumentTypes array");
    edit("Add :CFBundleDocumentTypes:0 dict");
    edit("Add :CFBundleDocumentTypes:0:CFBundleTypeName string Lythos deck");
    edit("Add :CFBundleDocumentTypes:0:CFBundleTypeRole string Editor");
    edit("Add :CFBundleDocumentTypes:0:LSHandlerRank string Owner");
    edit("Add :CFBundleDocumentTypes:0:CFBundleTypeIconFile string lythos-doc");
    edit("Add :CFBundleDocumentTypes:0:CFBundleTypeExtensions array");
    edit("Add :CFBundleDocumentTypes:0:CFBundleTypeExtensions:0 string lys");
    edit("Add :CFBundleDocumentTypes:0:LSItemContentTypes array");
    edit("Add :CFBundleDocumentTypes:0:LSItemContentTypes:0 string app.lythos.deck");
    edit("Delete :UTExportedTypeDeclarations");
    edit("Add :UTExportedTypeDeclarations array");
    edit("Add :UTExportedTypeDeclarations:0 dict");
    edit("Add :UTExportedTypeDeclarations:0:UTTypeIdentifier string app.lythos.deck");
    edit("Add :UTExportedTypeDeclarations:0:UTTypeDescription string Lythos deck");
    edit("Add :UTExportedTypeDeclarations:0:UTTypeIconFile string lythos-doc");
    edit("Add :UTExportedTypeDeclarations:0:UTTypeConformsTo array");
    edit("Add :UTExportedTypeDeclarations:0:UTTypeConformsTo:0 string public.data");
    edit("Add :UTExportedTypeDeclarations:0:UTTypeTagSpecification dict");
    edit("Add :UTExportedTypeDeclarations:0:UTTypeTagSpecification:public.filename-extension array");
    edit("Add :UTExportedTypeDeclarations:0:UTTypeTagSpecification:public.filename-extension:0 string lys");
}

/// The app's icon and the one `.lys` files show, from `assets/icon/` (made by
/// `tools/make_icon.py`).
#[cfg(target_os = "macos")]
fn add_icon(app: &Path) {
    let icns = std::path::Path::new("assets/icon/lythos.icns");
    let res = app.join("Contents/Resources");
    if !icns.exists()
        || std::fs::create_dir_all(&res).is_err()
        || std::fs::copy(icns, res.join("lythos.icns")).is_err()
        || std::fs::copy("assets/icon/lythos-doc.icns", res.join("lythos-doc.icns")).is_err()
    {
        eprintln!("no icon: run python3 tools/make_icon.py first");
        return;
    }
    let plist = app.join("Contents/Info.plist");
    for cmd in ["Delete :CFBundleIconFile", "Add :CFBundleIconFile string lythos"] {
        let _ = std::process::Command::new("/usr/libexec/PlistBuddy").arg("-c").arg(cmd).arg(&plist).status();
    }
}

/// The disk image, laid out by `tools/make_dmg.py`; a plain one if that cannot run.
#[cfg(target_os = "macos")]
fn dmg(out: &Path, app: &Path) {
    let target = out.join("Lythos.dmg");
    let styled = std::process::Command::new("python3").arg("tools/make_dmg.py").arg(app).arg(&target).status().is_ok_and(|s| s.success());
    if styled {
        return;
    }
    let _ = std::fs::remove_file(&target);
    let ok = std::process::Command::new("hdiutil")
        .args(["create", "-volname", "Lythos", "-srcfolder"])
        .arg(app)
        .args(["-ov", "-format", "UDZO"])
        .arg(&target)
        .status()
        .is_ok_and(|s| s.success());
    println!("{}", if ok { format!("{}", target.display()) } else { "hdiutil failed".to_owned() });
}

/// Sign the whole bundle ad hoc, so the seal matches the files in it and the app starts from
/// Finder on this Mac. A release adds a Developer ID signature and notarisation on top.
#[cfg(target_os = "macos")]
fn adhoc_sign(app: &Path) {
    let ok = std::process::Command::new("codesign").args(["--force", "--deep", "--sign", "-"]).arg(app).status().is_ok_and(|s| s.success());
    println!("{}", if ok { "signed ad hoc" } else { "codesign failed" });
}
