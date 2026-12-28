//! In-app update checker and verified macOS self-updater via GitHub Releases.
//!
//! Security model:
//! - Checks GitHub Releases over HTTPS (`api.github.com/repos/MediaPublishing/MyMediathek/releases/latest`).
//! - Downloads the DMG + `.sha256` file over HTTPS via `net::download_to_file`.
//! - Verifies SHA-256 checksum, macOS `spctl` Gatekeeper assessment, and Apple Team ID (`F7ZC4PZ39V`)
//!   before replacing the installed `.app` bundle and relaunching.

use crate::net;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};

pub const RELEASES_API: &str =
    "https://api.github.com/repos/MediaPublishing/MyMediathek/releases/latest";
pub const RELEASES_PAGE: &str = "https://github.com/MediaPublishing/MyMediathek/releases";
#[cfg(target_os = "macos")]
const EXPECTED_TEAM_ID: &str = "F7ZC4PZ39V";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleaseInfo {
    pub version: String,
    pub notes: String,
    pub html_url: String,
    pub dmg_url: Option<String>,
    pub sha256_url: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateStatus {
    Idle,
    Checking,
    UpToDate,
    Available(ReleaseInfo),
    Downloading { downloaded: u64, total: Option<u64> },
    Installing,
    Error(String),
}

pub fn parse_semver(raw: &str) -> Option<(u32, u32, u32)> {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    let core = trimmed.split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next().unwrap_or("0").parse().ok()?;
    Some((major, minor, patch))
}

pub fn is_newer(remote: &str, current: &str) -> bool {
    match (parse_semver(remote), parse_semver(current)) {
        (Some(r), Some(c)) if r == c && current.contains("-local.") => {
            let build = |s: &str| s.split_once("-local.")?.1.parse::<u32>().ok();
            !remote.contains('-') || build(remote).zip(build(current)).is_some_and(|(a, b)| a > b)
        }
        (Some(r), Some(c)) => r > c,
        _ => false,
    }
}

pub fn parse_release_json(body: &[u8]) -> Result<ReleaseInfo, String> {
    let root: Value =
        serde_json::from_slice(body).map_err(|e| format!("Ungültige Release-Antwort: {e}"))?;
    let tag = root["tag_name"]
        .as_str()
        .ok_or("Keine Versionsangabe im Release gefunden.")?;
    let version = tag.trim().trim_start_matches(['v', 'V']).to_owned();
    let notes = root["body"].as_str().unwrap_or("").trim().to_owned();
    let html_url = root["html_url"]
        .as_str()
        .filter(|u| net::is_web(u))
        .unwrap_or(RELEASES_PAGE)
        .to_owned();

    let mut dmg_url = None;
    let mut sha256_url = None;
    if let Some(assets) = root["assets"].as_array() {
        for asset in assets {
            let name = asset["name"].as_str().unwrap_or("");
            let url = asset["browser_download_url"].as_str().unwrap_or("");
            if !url.starts_with("https://") {
                continue;
            }
            if name.ends_with(".dmg") && dmg_url.is_none() {
                dmg_url = Some(url.to_owned());
            } else if name.ends_with(".dmg.sha256") && sha256_url.is_none() {
                sha256_url = Some(url.to_owned());
            }
        }
    }

    Ok(ReleaseInfo {
        version,
        notes,
        html_url,
        dmg_url,
        sha256_url,
    })
}

/// Checks GitHub Releases for a newer version than `current_version`.
pub fn check_latest(current_version: &str) -> Result<Option<ReleaseInfo>, String> {
    let bytes = net::fetch_public_bytes(
        RELEASES_API,
        256 * 1024,
        Duration::from_secs(6),
        &format!("MyMediathek/{current_version}"),
    )
    .map_err(|_| "Update-Server ist gerade nicht erreichbar.".to_owned())?;
    let info = parse_release_json(&bytes)?;
    if is_newer(&info.version, current_version) {
        Ok(Some(info))
    } else {
        Ok(None)
    }
}

/// Returns the enclosing `.app` bundle path when running from an installed macOS `.app` bundle
/// outside read-only `/Volumes/` and `AppTranslocation/`.
#[cfg(target_os = "macos")]
pub fn installed_app_bundle() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let path_str = exe.to_string_lossy();
    if path_str.starts_with("/Volumes/") || path_str.contains("/AppTranslocation/") {
        return None;
    }
    // Expect: .../MyMediathek.app/Contents/MacOS/MyMediathek
    let macos_dir = exe.parent()?;
    let contents_dir = macos_dir.parent()?;
    let app_dir = contents_dir.parent()?;
    if app_dir.extension().and_then(|e| e.to_str()) == Some("app") {
        Some(app_dir.to_path_buf())
    } else {
        None
    }
}

#[cfg(not(target_os = "macos"))]
pub fn installed_app_bundle() -> Option<PathBuf> {
    None
}

pub fn can_self_update(info: &ReleaseInfo) -> bool {
    cfg!(target_os = "macos") && installed_app_bundle().is_some() && info.dmg_url.is_some()
}

fn parse_sha256_file(text: &str) -> Option<String> {
    let token = text.split_whitespace().next()?.trim().to_ascii_lowercase();
    (token.len() == 64 && token.bytes().all(|b| b.is_ascii_hexdigit())).then_some(token)
}

fn sha256_file(path: &Path) -> Result<String, String> {
    let mut file = fs::File::open(path).map_err(|e| e.to_string())?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

/// Downloads, verifies (SHA-256 + Gatekeeper + Team ID), stages the new `.app` bundle,
/// and spawns a detached swap+relaunch script on macOS.
#[cfg(target_os = "macos")]
pub fn download_and_install(
    info: &ReleaseInfo,
    storage: &Path,
    on_progress: impl FnMut(u64, Option<u64>),
) -> Result<(), String> {
    let target_app = installed_app_bundle().ok_or(
        "Automatisches Update funktioniert nur aus dem Programme-Ordner. Bitte lade das DMG über den Browser.",
    )?;
    let dmg_url = info
        .dmg_url
        .as_deref()
        .ok_or("Kein macOS-DMG in diesem Release gefunden.")?;

    let update_dir = storage.join("updates");
    fs::create_dir_all(&update_dir).map_err(|e| e.to_string())?;
    let dmg_path = update_dir.join(format!("MyMediathek-{}.dmg", info.version));
    let tmp_dmg = update_dir.join(format!("MyMediathek-{}.dmg.part", info.version));

    net::download_to_file(
        dmg_url,
        &tmp_dmg,
        true,
        Duration::from_secs(300),
        None,
        None,
        on_progress,
    )?;
    net::finalize_file(&tmp_dmg, &dmg_path).map_err(|e| e.to_string())?;

    // 1. Verify SHA-256 against published `.sha256` checksum asset when present.
    if let Some(sha_url) = info.sha256_url.as_deref() {
        let sha_bytes = net::fetch_public_bytes(
            sha_url,
            4096,
            Duration::from_secs(15),
            "MyMediathek-Updater",
        )?;
        let expected = parse_sha256_file(&String::from_utf8_lossy(&sha_bytes))
            .ok_or("Die SHA-256-Prüfsumme des Releases konnte nicht gelesen werden.")?;
        let actual = sha256_file(&dmg_path)?;
        if actual != expected {
            let _ = fs::remove_file(&dmg_path);
            return Err(
                "Prüfsumme stimmt nicht überein — Update aus Sicherheitsgründen abgebrochen."
                    .into(),
            );
        }
    }

    // 2. Verify Gatekeeper / Apple Notarization of the DMG.
    let spctl_dmg = Command::new("spctl")
        .args(["-a", "-t", "open", "--context", "context:primary-signature"])
        .arg(&dmg_path)
        .status()
        .map_err(|e| format!("Gatekeeper-Prüfung fehlgeschlagen: {e}"))?;
    if !spctl_dmg.success() {
        let _ = fs::remove_file(&dmg_path);
        return Err(
            "Das heruntergeladene DMG ist nicht von Apple notarisiert — Update abgebrochen.".into(),
        );
    }

    // 3. Mount DMG read-only, verify MyMediathek.app signature & Team ID, and copy staged bundle.
    let mount_dir = update_dir.join(format!("mount-{}", std::process::id()));
    let _ = fs::remove_dir_all(&mount_dir);
    fs::create_dir_all(&mount_dir).map_err(|e| e.to_string())?;

    let attached = Command::new("hdiutil")
        .args(["attach", "-nobrowse", "-readonly", "-quiet", "-mountpoint"])
        .arg(&mount_dir)
        .arg(&dmg_path)
        .status()
        .map_err(|e| format!("DMG konnte nicht geöffnet werden: {e}"))?;
    if !attached.success() {
        let _ = fs::remove_dir_all(&mount_dir);
        return Err("DMG konnte nicht eingehängt werden.".into());
    }

    let stage_result = (|| -> Result<PathBuf, String> {
        let mounted_app = mount_dir.join("MyMediathek.app");
        if !mounted_app.is_dir() {
            return Err("MyMediathek.app wurde im DMG nicht gefunden.".into());
        }
        let verify = Command::new("codesign")
            .args(["--verify", "--deep", "--strict"])
            .arg(&mounted_app)
            .status()
            .map_err(|e| e.to_string())?;
        if !verify.success() {
            return Err("Signaturprüfung der neuen App fehlgeschlagen.".into());
        }
        let info_out = Command::new("codesign")
            .args(["-dv", "--verbose=2"])
            .arg(&mounted_app)
            .output()
            .map_err(|e| e.to_string())?;
        let stderr = String::from_utf8_lossy(&info_out.stderr);
        if !stderr.contains(&format!("TeamIdentifier={EXPECTED_TEAM_ID}")) {
            return Err("Die neue App stammt nicht vom erwarteten Entwickler-Team.".into());
        }
        let spctl_app = Command::new("spctl")
            .args(["-a", "-t", "exec"])
            .arg(&mounted_app)
            .status()
            .map_err(|e| e.to_string())?;
        if !spctl_app.success() {
            return Err("Gatekeeper-Prüfung der neuen App fehlgeschlagen.".into());
        }

        // Copy staged bundle next to the installed app (same volume for atomic mv).
        let parent = target_app
            .parent()
            .ok_or("Installationsordner nicht gefunden.")?;
        let staged_app = parent.join(format!(".MyMediathek-update-{}.app", std::process::id()));
        let _ = fs::remove_dir_all(&staged_app);
        let copy = Command::new("ditto")
            .arg(&mounted_app)
            .arg(&staged_app)
            .status()
            .map_err(|e| format!("Kopieren fehlgeschlagen: {e}"))?;
        if !copy.success() {
            let _ = fs::remove_dir_all(&staged_app);
            return Err(
                "Keine Schreibrechte im Programme-Ordner. Bitte lade das DMG über den Browser und zieh es in Programme."
                    .into(),
            );
        }
        Ok(staged_app)
    })();

    // Always detach the DMG before returning or relaunching.
    let _ = Command::new("hdiutil")
        .args(["detach", "-quiet"])
        .arg(&mount_dir)
        .status();
    let _ = fs::remove_dir_all(&mount_dir);
    let _ = fs::remove_file(&dmg_path);

    let staged_app = stage_result?;

    // 4. Spawn detached helper to swap bundles once our PID exits, then relaunch.
    let pid = std::process::id().to_string();
    let backup_app = target_app
        .parent()
        .unwrap_or_else(|| Path::new("/Applications"))
        .join(format!(".MyMediathek-old-{pid}.app"));
    let script = r#"
pid="$1"
target="$2"
staged="$3"
backup="$4"
while kill -0 "$pid" 2>/dev/null; do sleep 0.2; done
rm -rf "$backup"
if mv "$target" "$backup" && mv "$staged" "$target"; then
  rm -rf "$backup"
  open -n "$target"
else
  [ -d "$backup" ] && [ ! -d "$target" ] && mv "$backup" "$target"
  rm -rf "$staged"
fi
"#;
    Command::new("/bin/sh")
        .arg("-c")
        .arg(script)
        .arg("mymediathek-updater")
        .arg(&pid)
        .arg(&target_app)
        .arg(&staged_app)
        .arg(&backup_app)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Update-Starter konnte nicht gestartet werden: {e}"))?;

    Ok(())
}

#[cfg(not(target_os = "macos"))]
pub fn download_and_install(
    _info: &ReleaseInfo,
    _storage: &Path,
    _on_progress: impl FnMut(u64, Option<u64>),
) -> Result<(), String> {
    Err("Automatische Installation wird aktuell nur unter macOS unterstützt.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_semver_versions_correctly() {
        assert!(is_newer("v0.2.0", "0.1.0"));
        assert!(is_newer("v0.4.0", "0.4.0-local.1"));
        assert!(is_newer("0.4.0-local.2", "0.4.0-local.1"));
        assert!(!is_newer("0.4.0-local.1", "0.4.0-local.2"));
        assert!(!is_newer("v0.3.0", "0.4.0-local.1"));
        assert!(is_newer("0.10.0", "0.2.0"));
        assert!(is_newer("1.0.0", "0.9.9"));
        assert!(!is_newer("v0.2.0", "0.2.0"));
        assert!(!is_newer("v0.1.0", "0.2.0"));
        assert!(!is_newer("invalid", "0.2.0"));
    }

    #[test]
    fn parses_github_release_and_sha256() {
        let json = br#"{
            "tag_name": "v0.2.0",
            "html_url": "https://github.com/MediaPublishing/MyMediathek/releases/tag/v0.2.0",
            "body": "Neu: Auto-Update und E-Mail-Feedback",
            "assets": [
                {"name": "MyMediathek-0.2.0.dmg", "browser_download_url": "https://github.com/MediaPublishing/MyMediathek/releases/download/v0.2.0/MyMediathek-0.2.0.dmg"},
                {"name": "MyMediathek-0.2.0.dmg.sha256", "browser_download_url": "https://github.com/MediaPublishing/MyMediathek/releases/download/v0.2.0/MyMediathek-0.2.0.dmg.sha256"}
            ]
        }"#;
        let info = parse_release_json(json).unwrap();
        assert_eq!(info.version, "0.2.0");
        assert!(info.dmg_url.unwrap().ends_with("MyMediathek-0.2.0.dmg"));
        assert!(info.sha256_url.unwrap().ends_with(".dmg.sha256"));

        let sha = "fb50c25f9193b216698ca5ccd3f5fcf1e8edaadf22e0f7bb7eb1f4e5f552e868  MyMediathek-0.1.0.dmg\n";
        assert_eq!(
            parse_sha256_file(sha).as_deref(),
            Some("fb50c25f9193b216698ca5ccd3f5fcf1e8edaadf22e0f7bb7eb1f4e5f552e868")
        );
        assert_eq!(parse_sha256_file("not-a-hash"), None);
    }
}
