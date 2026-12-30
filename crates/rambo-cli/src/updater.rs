//! Automatic updater for release binaries.
//!
//! On boot: apply a previously staged update (if newer), then check GitHub
//! Releases. If a newer release exists, download its archive, verify
//! `SHA256SUMS`, and stage the new binary under `~/.rambo/updates/` so it is
//! applied on the next run.
//!
//! Environment:
//!   RAMBO_NO_UPDATE_CHECK=1          disable network update checks
//!   RAMBO_UPDATE_API=<url>           GitHub API base URL override
//!   RAMBO_UPDATE_DOWNLOAD_BASE=<url> release download base URL override
//!   GITHUB_TOKEN=<token>             optional API token (rate limits)

use rambo_host::Paths;
use reqwest::Client;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const REPO: &str = "besoeasy/rambo";
const DEFAULT_API: &str = "https://api.github.com";
const DEFAULT_DOWNLOAD: &str = "https://github.com/besoeasy/rambo/releases/download";

#[derive(Deserialize)]
struct Release {
    #[serde(default)]
    tag_name: String,
}

fn env_trim(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn truthy_env(name: &str) -> bool {
    matches!(
        env_trim(name).as_deref(),
        Some("1") | Some("true") | Some("TRUE") | Some("yes") | Some("YES")
    )
}

pub fn updates_dir() -> PathBuf {
    Paths::default().root.join("updates")
}

/// Parse an `X.YYMM.Z` version into a comparable tuple.
pub fn parse_version(value: &str) -> Option<(u64, u64, u64)> {
    let parts: Vec<&str> = value.trim().split('.').collect();
    if parts.len() != 3 {
        return None;
    }
    if parts
        .iter()
        .any(|p| p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    Some((
        parts[0].parse().ok()?,
        parts[1].parse().ok()?,
        parts[2].parse().ok()?,
    ))
}

pub fn is_newer(latest: &str, current: &str) -> bool {
    match (parse_version(latest), parse_version(current)) {
        (Some(l), Some(c)) => l > c,
        _ => false,
    }
}

fn parse_checksum(sums: &str, asset: &str) -> Option<String> {
    for line in sums.lines() {
        let mut parts = line.split_whitespace();
        let hash = parts.next()?;
        let name = parts.next()?;
        let name = name.trim_start_matches('*');
        let name = name.strip_prefix("./").unwrap_or(name);
        if name == asset {
            if hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Some(hash.to_ascii_lowercase());
            }
            return None;
        }
    }
    None
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

fn binary_version(path: &Path) -> Option<String> {
    let out = Command::new(path).arg("--version").output().ok()?;
    if !out.status.success() {
        return None;
    }
    let stdout = String::from_utf8(out.stdout).ok()?;
    stdout.lines().next().map(|line| line.trim().to_string())
}

#[cfg(unix)]
fn set_executable(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o755))
}

#[cfg(not(unix))]
fn set_executable(path: &Path) -> std::io::Result<()> {
    let _ = path;
    Ok(())
}

/// Replace `exe` with the newest staged binary newer than `current`.
/// Returns the applied version on success.
fn apply_staged(updates_dir: &Path, exe: &Path, current: &str) -> Option<String> {
    let current_ver = parse_version(current);
    let mut best: Option<((u64, u64, u64), String, PathBuf)> = None;
    let entries = fs::read_dir(updates_dir).ok()?;
    for entry in entries.flatten() {
        let file_type = match entry.file_type() {
            Ok(ft) => ft,
            Err(_) => continue,
        };
        if !file_type.is_file() {
            continue;
        }
        let name = match entry.file_name().into_string() {
            Ok(n) => n,
            Err(_) => continue,
        };
        let Some(ver_str) = name.strip_prefix("rambo-") else {
            continue;
        };
        let Some(ver) = parse_version(ver_str) else {
            continue;
        };
        if let Some(cur) = current_ver {
            if ver <= cur {
                continue;
            }
        }
        let better = best.as_ref().map(|(v, _, _)| ver > *v).unwrap_or(true);
        if better {
            best = Some((ver, ver_str.to_string(), entry.path()));
        }
    }
    let (_, ver_str, staged) = best?;
    let expected = format!("rambo {ver_str}");
    if binary_version(&staged).as_deref() != Some(expected.as_str()) {
        return None;
    }
    let parent = exe.parent()?;
    let file_name = exe.file_name()?.to_string_lossy().to_string();
    let tmp = parent.join(format!(".{file_name}.new.{}", std::process::id()));
    if fs::copy(&staged, &tmp).is_err() {
        return None;
    }
    if set_executable(&tmp).is_err() || fs::rename(&tmp, exe).is_err() {
        let _ = fs::remove_file(&tmp);
        return None;
    }
    let _ = fs::remove_file(&staged);
    Some(ver_str)
}

/// Apply a staged update and re-exec the current process with the new binary.
/// On success this never returns; otherwise returns after a best-effort swap.
pub fn apply_pending_and_reexec(current: &str) {
    let updates = updates_dir();
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let Some(_ver) = apply_staged(&updates, &exe, current) else {
        return;
    };
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let mut cmd = Command::new(&exe);
        cmd.args(std::env::args_os().skip(1));
        cmd.env("RAMBO_JUST_UPDATED", "1");
        let _ = cmd.exec();
    }
}

fn arch_name() -> Option<&'static str> {
    match std::env::consts::ARCH {
        "x86_64" => Some("x86_64"),
        "aarch64" => Some("aarch64"),
        _ => None,
    }
}

fn unique_suffix() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{}-{nanos}", std::process::id())
}

async fn check_and_stage_inner(current: &str) -> Result<Option<String>, String> {
    if !cfg!(target_os = "linux") {
        return Ok(None);
    }
    let Some(arch) = arch_name() else {
        return Ok(None);
    };
    let api = env_trim("RAMBO_UPDATE_API")
        .unwrap_or_else(|| DEFAULT_API.to_string())
        .trim_end_matches('/')
        .to_string();
    let download = env_trim("RAMBO_UPDATE_DOWNLOAD_BASE")
        .unwrap_or_else(|| DEFAULT_DOWNLOAD.to_string())
        .trim_end_matches('/')
        .to_string();

    let check_client = Client::builder()
        .connect_timeout(Duration::from_millis(1500))
        .timeout(Duration::from_millis(2500))
        .user_agent(format!("rambo/{current}"))
        .build()
        .map_err(|e| e.to_string())?;
    let url = format!("{api}/repos/{REPO}/releases/latest");
    let mut req = check_client
        .get(url)
        .header("Accept", "application/vnd.github+json");
    if let Some(token) = env_trim("GITHUB_TOKEN") {
        req = req.header("Authorization", format!("Bearer {token}"));
    }
    let resp = req.send().await.map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("GitHub API returned {}", resp.status()));
    }
    let release: Release = resp.json().await.map_err(|e| e.to_string())?;
    let latest = release.tag_name.trim().to_string();
    if !is_newer(&latest, current) {
        return Ok(None);
    }

    let updates = updates_dir();
    fs::create_dir_all(&updates).map_err(|e| e.to_string())?;
    let staged_path = updates.join(format!("rambo-{latest}"));
    if staged_path.is_file() {
        return Ok(Some(latest));
    }

    let asset = format!("rambo-{latest}-linux-{arch}.tar.gz");
    let asset_url = format!("{download}/{latest}/{asset}");
    let sums_url = format!("{download}/{latest}/SHA256SUMS");
    let dl_client = Client::builder()
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(60))
        .user_agent(format!("rambo/{current}"))
        .build()
        .map_err(|e| e.to_string())?;
    let asset_bytes = dl_client
        .get(&asset_url)
        .send()
        .await
        .map_err(|e| e.to_string())?
        .error_for_status()
        .map_err(|e| e.to_string())?
        .bytes()
        .await
        .map_err(|e| e.to_string())?;
    let sums = dl_client
        .get(&sums_url)
        .send()
        .await
        .map_err(|e| e.to_string())?
        .error_for_status()
        .map_err(|e| e.to_string())?
        .text()
        .await
        .map_err(|e| e.to_string())?;
    let expected = parse_checksum(&sums, &asset)
        .ok_or_else(|| format!("missing checksum for {asset}"))?;
    let actual = sha256_hex(&asset_bytes);
    if actual != expected {
        return Err(format!("checksum mismatch for {asset}: expected {expected}, got {actual}"));
    }

    let tmp_dir = updates.join(format!(".tmp-{}", unique_suffix()));
    fs::create_dir_all(&tmp_dir).map_err(|e| e.to_string())?;
    let archive = tmp_dir.join(&asset);
    fs::write(&archive, &asset_bytes).map_err(|e| e.to_string())?;
    let status = Command::new("tar")
        .arg("-xzf")
        .arg(&archive)
        .arg("-C")
        .arg(&tmp_dir)
        .status()
        .map_err(|e| e.to_string())?;
    if !status.success() {
        let _ = fs::remove_dir_all(&tmp_dir);
        return Err("tar extraction failed".into());
    }
    let src = tmp_dir
        .join(format!("rambo-{latest}-linux-{arch}"))
        .join("rambo");
    if !src.is_file() {
        let _ = fs::remove_dir_all(&tmp_dir);
        return Err(format!("archive did not contain {}", src.display()));
    }
    let tmp_bin = updates.join(format!(".stage-{latest}-{}.tmp", std::process::id()));
    fs::copy(&src, &tmp_bin).map_err(|e| e.to_string())?;
    set_executable(&tmp_bin).map_err(|e| e.to_string())?;
    let expected_version = format!("rambo {latest}");
    if binary_version(&tmp_bin).as_deref() != Some(expected_version.as_str()) {
        let _ = fs::remove_file(&tmp_bin);
        let _ = fs::remove_dir_all(&tmp_dir);
        return Err(format!("staged binary version mismatch (expected {expected_version})"));
    }
    fs::rename(&tmp_bin, &staged_path).map_err(|e| {
        let _ = fs::remove_file(&tmp_bin);
        e.to_string()
    })?;
    let _ = fs::remove_dir_all(&tmp_dir);
    Ok(Some(latest))
}

/// Check GitHub on boot and stage a newer verified release for the next run.
/// Errors are intentionally non-fatal and quiet.
pub async fn check_and_stage(current: &str) -> Option<String> {
    if truthy_env("RAMBO_NO_UPDATE_CHECK") || truthy_env("RAMBO_JUST_UPDATED") {
        return None;
    }
    match check_and_stage_inner(current).await {
        Ok(v) => {
            if let Some(ref ver) = v {
                if truthy_env("RAMBO_UPDATE_VERBOSE") {
                    eprintln!("rambo: staged update {ver}; it will apply on the next run");
                }
            }
            v
        }
        Err(e) => {
            if truthy_env("RAMBO_UPDATE_VERBOSE") {
                eprintln!("rambo: update check failed: {e}");
            }
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_base(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "rambo-updater-{name}-{}-{}",
            std::process::id(),
            unique_suffix()
        ))
    }

    #[test]
    fn parses_and_compares_versions() {
        assert_eq!(parse_version("0.2612.42518"), Some((0, 2612, 42518)));
        assert_eq!(parse_version("1.2"), None);
        assert_eq!(parse_version("0.2612.x"), None);
        assert!(is_newer("0.2612.42519", "0.2612.42518"));
        assert!(is_newer("0.2613.0", "0.2612.50000"));
        assert!(!is_newer("0.2612.42518", "0.2612.42518"));
        assert!(!is_newer("0.2612.42517", "0.2612.42518"));
    }

    #[test]
    fn parses_checksum_manifest() {
        let asset = "rambo-0.2612.42518-linux-x86_64.tar.gz";
        let hash = "a".repeat(64);
        let sums = format!("{hash}  init.sh\n{}  ./{asset}\n", "b".repeat(64));
        assert_eq!(parse_checksum(&sums, asset), Some("b".repeat(64)));
        assert_eq!(parse_checksum(&sums, "missing.tar.gz"), None);
    }

    #[cfg(unix)]
    #[test]
    fn apply_staged_replaces_binary_and_consumes_stage() {
        let base = tmp_base("apply");
        let bin_dir = base.join("bin");
        let updates = base.join("updates");
        fs::create_dir_all(&bin_dir).unwrap();
        fs::create_dir_all(&updates).unwrap();
        let exe = bin_dir.join("rambo");
        fs::write(&exe, "#!/bin/sh\necho 'rambo 0.1.0'\n").unwrap();
        set_executable(&exe).unwrap();
        let staged = updates.join("rambo-0.2.0");
        fs::write(&staged, "#!/bin/sh\necho 'rambo 0.2.0'\n").unwrap();
        set_executable(&staged).unwrap();

        let got = apply_staged(&updates, &exe, "0.1.0");
        assert_eq!(got.as_deref(), Some("0.2.0"));
        assert!(!staged.exists());
        let out = Command::new(&exe).arg("--version").output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "rambo 0.2.0");

        // Same or older staged versions are left alone.
        let old = updates.join("rambo-0.2.0");
        fs::write(&old, "#!/bin/sh\necho 'rambo 0.2.0'\n").unwrap();
        set_executable(&old).unwrap();
        assert_eq!(apply_staged(&updates, &exe, "0.2.0"), None);
        assert!(old.exists());
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn sha256_matches_known_vector() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
