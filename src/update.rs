//! On-demand portable Windows updates. Only GitHub release assets from this project
//! are eligible. Never run commands, paths or scripts supplied in release notes.
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{Read, Seek, Write},
    os::windows::{ffi::OsStrExt, fs::OpenOptionsExt},
    path::Path,
    process::Command,
    time::Duration,
};
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_READ, MoveFileW};

pub const CURRENT: &str = env!("CARGO_PKG_VERSION");
const REPO: &str = "FahadArfin/Better-Search-2.0";
const ASSET: &str = "better-search.exe";
const LIMIT: u64 = 64 * 1024 * 1024;
type Version = [u32; 3];

fn version(s: &str) -> Option<Version> {
    let mut parts = s.split('.');
    let mut v = [0; 3];
    for n in &mut v {
        let raw = parts.next()?;
        *n = raw.parse().ok()?;
        if raw != n.to_string() {
            return None;
        }
    }
    parts.next().is_none().then_some(v)
}
struct Release {
    tag: String,
    bytes: u64,
    digest: String,
}
fn candidate(data: &Value, current: Version) -> Result<Option<Release>> {
    let releases = data.as_array().context("Invalid GitHub response")?;
    let (v, tag, release) = releases
        .iter()
        .filter_map(|r| {
            if r["draft"].as_bool() != Some(false) {
                return None;
            }
            let tag = r["tag_name"].as_str()?;
            Some((version(tag.strip_prefix('v')?)?, tag, r))
        })
        .max_by_key(|item| item.0)
        .context("No numbered releases found")?;
    if v <= current {
        return Ok(None);
    }
    let asset = release["assets"]
        .as_array()
        .and_then(|a| {
            a.iter()
                .find(|v| v["name"] == ASSET && v["state"] == "uploaded")
        })
        .context("The release is still being published. Try again later.")?;
    let bytes = asset["size"].as_u64().context("Missing download size")?;
    ensure!((1..=LIMIT).contains(&bytes), "Unexpected download size");
    let digest = asset["digest"]
        .as_str()
        .and_then(|d| d.strip_prefix("sha256:"))
        .context("Missing GitHub SHA-256 digest")?;
    ensure!(
        digest.len() == 64 && digest.bytes().all(|c| c.is_ascii_hexdigit()),
        "Invalid GitHub SHA-256 digest"
    );
    Ok(Some(Release {
        tag: tag.to_owned(),
        bytes,
        digest: digest.to_ascii_lowercase(),
    }))
}

fn client(redirects: u32) -> ureq::Agent {
    ureq::config::Config::builder()
        .tls_config(
            TlsConfig::builder()
                .provider(TlsProvider::NativeTls)
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        )
        .user_agent(concat!("Better-Search/", env!("CARGO_PKG_VERSION")))
        .timeout_global(Some(Duration::from_secs(60)))
        .https_only(true)
        .max_redirects(redirects)
        .build()
        .new_agent()
}

pub struct Package {
    file: File,
    release: Release,
}

fn verify(mut input: impl Read, mut output: impl Write, release: &Release) -> Result<()> {
    let mut hash = Sha256::new();
    let mut total = 0;
    let mut buf = [0u8; 32768];
    loop {
        let n = input.read(&mut buf)?;
        if n == 0 {
            break;
        }
        total += n as u64;
        ensure!(total <= release.bytes, "Oversized download");
        hash.update(&buf[..n]);
        output.write_all(&buf[..n])?;
    }
    ensure!(total == release.bytes, "Incomplete download");
    ensure!(
        format!("{:x}", hash.finalize()) == release.digest,
        "Update checksum mismatch"
    );
    Ok(())
}

pub fn fetch(current: &str, on_download: impl FnOnce()) -> Result<Option<Package>> {
    let url = format!("https://api.github.com/repos/{REPO}/releases?per_page=20");
    let mut response = client(0)
        .get(url)
        .call()
        .context("Cannot check GitHub releases")?;
    ensure!(response.status() == 200, "Unexpected release response");
    let json = response
        .body_mut()
        .with_config()
        .limit(2 * 1024 * 1024)
        .read_to_vec()?;
    let release = candidate(
        &serde_json::from_slice(&json)?,
        version(current).context("Invalid installed version")?,
    )?;
    let Some(release) = release else {
        return Ok(None);
    };
    on_download();
    let url = format!(
        "https://github.com/{REPO}/releases/download/{}/{ASSET}",
        release.tag
    );
    let mut response = client(5)
        .get(url)
        .call()
        .context("Could not download update")?;
    ensure!(response.status() == 200, "Unexpected download response");
    // Anonymous file is removed even when the user closes during download.
    let mut file = tempfile::tempfile()?;
    verify(response.body_mut().as_reader(), &mut file, &release)?;
    Ok(Some(Package { file, release }))
}

// MoveFileW fails rather than replacing an existing backup or another instance's file.
fn move_new(from: &Path, to: &Path) -> std::io::Result<()> {
    let path = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
    if unsafe { MoveFileW(path(from).as_ptr(), path(to).as_ptr()) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

impl Package {
    pub fn restart(self) -> Result<()> {
        self.install(&std::env::current_exe()?, |exe| {
            Command::new(exe)
                .arg("--after-update")
                .spawn()
                .context("Unable to launch update")?;
            Ok(())
        })
    }

    fn install(mut self, exe: &Path, launch: impl FnOnce(&Path) -> Result<()>) -> Result<()> {
        let dir = exe.parent().context("Missing application folder")?;
        let mut staged = tempfile::Builder::new()
            .prefix(".better-search-")
            .suffix(".tmp")
            .tempfile_in(dir)
            .context("Move Better Search to a writable folder before updating")?;
        self.file.rewind()?;
        verify(&mut self.file, &mut staged, &self.release)?;
        staged.as_file().sync_all()?;
        let stage = staged.into_temp_path();
        let backup = exe.with_added_extension(format!("{CURRENT}.bak"));
        move_new(exe, &backup)
            .with_context(|| format!("Cannot back up the running app to {}", backup.display()))?;
        if let Err(error) = move_new(&stage, exe) {
            move_new(&backup, exe)
                .with_context(|| format!("Restore the original app from {}", backup.display()))?;
            return Err(error.into());
        }
        let result = (|| {
            // Deny writes and replacement from the final integrity check through launch.
            let file = File::options()
                .read(true)
                .share_mode(FILE_SHARE_READ)
                .open(exe)?;
            verify(&file, std::io::sink(), &self.release)?;
            launch(exe)
        })();
        if result.is_err() {
            fs::rename(&backup, exe)
                .with_context(|| format!("Restore the original app from {}", backup.display()))?;
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn release() -> Release {
        Release {
            tag: "v1.2.3".into(),
            bytes: 3,
            digest: format!("{:x}", Sha256::digest(b"new")),
        }
    }
    #[test]
    fn selects_only_newer_published_numbered_versions() -> Result<()> {
        let data = json!([
            {"draft":true,"tag_name":"v2.0.0"},
            {"draft":false,"tag_name":"v2.0.0/path"},
            {"draft":false,"tag_name":"v0.4.9"},
            {"draft":false,"prerelease":true,"tag_name":"v0.4.10","assets":[{"state":"uploaded","name":ASSET,"size":3,"digest":format!("sha256:{}",release().digest)}]}
        ]);
        assert_eq!(candidate(&data, [0, 4, 9])?.unwrap().tag, "v0.4.10");
        assert!(candidate(&data, [0, 4, 10])?.is_none());
        assert!(candidate(&data, [1, 0, 0])?.is_none());
        assert!(
            candidate(
                &json!([{"draft":false,"tag_name":"v9.0.0","assets":[]}]),
                [1, 0, 0]
            )
            .is_err()
        );
        Ok(())
    }
    #[test]
    fn rejects_modified_truncated_or_oversize_payload() {
        for data in ["bad", "ne", "new!"] {
            assert!(verify(data.as_bytes(), std::io::sink(), &release()).is_err())
        }
    }
    #[test]
    fn rollback_and_backup() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let exe = dir.path().join("my app.exe");
        fs::write(&exe, b"old")?;
        let package = || -> Result<Package> {
            let mut file = tempfile::tempfile()?;
            file.write_all(b"new")?;
            Ok(Package {
                file,
                release: release(),
            })
        };
        assert!(
            package()?
                .install(&exe, |_| anyhow::bail!("launch failure"))
                .is_err()
        );
        assert_eq!(fs::read(&exe)?, b"old");
        package()?.install(&exe, |_| Ok(()))?;
        assert_eq!(fs::read(&exe)?, b"new");
        assert_eq!(
            fs::read(exe.with_added_extension(format!("{CURRENT}.bak")))?,
            b"old"
        );
        assert!(package()?.install(&exe, |_| Ok(())).is_err());
        Ok(())
    }
    #[test]
    #[ignore = "requires public GitHub access"]
    fn github_download() -> Result<()> {
        let p = fetch("0.0.0", || {})?.unwrap();
        println!("Verified {} ({} bytes)", p.release.tag, p.release.bytes);
        Ok(())
    }
}
