//! OTA: download an update from a plain HTTPS URL and deploy `KoboRoot.tgz` to the device.
//!
//! Supports a bare `KoboRoot.tgz` or a `.zip` containing it (same layout as CI artifacts).

use crate::http::{ChunkedDownloadError, Client as HttpClient, HttpError};
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use zip::ZipArchive;

/// Progress states during an OTA download operation.
#[derive(Debug, Clone)]
pub enum OtaProgress {
    /// Resolving download size (HEAD / probing).
    Connecting,
    /// Chunked download with progress.
    Downloading { downloaded: u64, total: u64 },
    /// Download completed; file at `path` (before deploy).
    Complete { path: PathBuf },
}

/// Error types that can occur during OTA operations.
#[derive(thiserror::Error, Debug)]
pub enum OtaError {
    /// HTTP response did not include `Content-Length` or `Content-Range` (cannot size the download).
    #[error("HTTP response missing download size (Content-Length or Content-Range)")]
    MissingDownloadSize,

    /// HTTP request or client build failed.
    #[error("HTTP request error: {0}")]
    Request(#[from] reqwest::Error),

    /// Insufficient disk space available for download (requires 100MB minimum).
    #[error("Insufficient disk space: need 100MB, have {0}MB")]
    InsufficientSpace(u64),

    /// File system I/O operation failed.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    /// System-level error from nix library.
    #[error("System error: {0}")]
    Nix(#[from] nix::errno::Errno),

    /// Failed to extract files from ZIP archive.
    #[error("ZIP extraction error: {0}")]
    ZipError(#[from] zip::result::ZipError),

    /// Deployment failed after download.
    #[error("Deployment error: {0}")]
    DeploymentError(String),

    /// Artifact is neither a gzip tarball nor a zip containing `KoboRoot.tgz`.
    #[error("Unrecognized update file format")]
    UnsupportedArtifact,
}

impl From<HttpError> for OtaError {
    fn from(e: HttpError) -> Self {
        match e {
            HttpError::Build(r) => OtaError::Request(r),
        }
    }
}

impl From<ChunkedDownloadError> for OtaError {
    fn from(e: ChunkedDownloadError) -> Self {
        match e {
            ChunkedDownloadError::Request(r) => OtaError::Request(r),
            ChunkedDownloadError::Io(e) => OtaError::Io(e),
        }
    }
}

/// Downloads updates over HTTPS and deploys `KoboRoot.tgz` to the Kobo internal SD path.
pub struct OtaClient {
    http: HttpClient,
}

impl OtaClient {
    /// Creates a client using the shared TLS / timeout configuration from [`HttpClient`].
    pub fn new() -> Result<Self, OtaError> {
        Ok(Self {
            http: HttpClient::new()?,
        })
    }

    /// Downloads the URL to a temp file and reports progress.
    ///
    /// Requires the server to advertise size via `HEAD` or `GET` (`Content-Length`).
    pub fn download_update<F>(&self, url: &str, mut progress_callback: F) -> Result<PathBuf, OtaError>
    where
        F: FnMut(OtaProgress),
    {
        check_disk_space("/tmp")?;
        progress_callback(OtaProgress::Connecting);

        let total_size = probe_content_length(&self.http, url)?;
        let download_path = PathBuf::from("/tmp/cadmus-ota-download.bin");

        let _ = std::fs::remove_file(&download_path);

        self.http.download(
            url,
            total_size,
            &download_path,
            |u| self.http.get(u),
            &mut |downloaded, total| {
                progress_callback(OtaProgress::Downloading { downloaded, total });
            },
        )?;

        progress_callback(OtaProgress::Complete {
            path: download_path.clone(),
        });

        Ok(download_path)
    }

    /// Deploys a downloaded file: bare `KoboRoot.tgz` or `.zip` containing it.
    pub fn deploy_downloaded_artifact(&self, path: PathBuf, source_url: &str) -> Result<PathBuf, OtaError> {
        match detect_artifact_kind(source_url, &path)? {
            ArtifactKind::Zip => self.extract_and_deploy(path),
            ArtifactKind::Tgz => self.deploy(path),
        }
    }

    /// Deploys `KoboRoot.tgz` from disk without extraction (already a tarball).
    pub fn deploy(&self, kobo_root_path: PathBuf) -> Result<PathBuf, OtaError> {
        tracing::info!(path = ?kobo_root_path, "Deploying KoboRoot.tgz");

        let mut kobo_root_data = Vec::new();
        {
            let mut file = File::open(&kobo_root_path)?;
            file.read_to_end(&mut kobo_root_data)?;
        }

        tracing::debug!(
            bytes = kobo_root_data.len(),
            path = ?kobo_root_path,
            "Read KoboRoot.tgz"
        );

        self.deploy_bytes(&kobo_root_data)
    }

    /// Writes `KoboRoot.tgz` bytes to the onboard `.kobo` install location.
    fn deploy_bytes(&self, data: &[u8]) -> Result<PathBuf, OtaError> {
        #[cfg(test)]
        let deploy_path = std::env::temp_dir()
            .join("test-kobo-deployment")
            .join("KoboRoot.tgz");

        #[cfg(all(feature = "emulator", not(test)))]
        let deploy_path = PathBuf::from("/tmp/.kobo/KoboRoot.tgz");

        #[cfg(all(not(feature = "emulator"), not(test)))]
        let deploy_path = PathBuf::from(format!(
            "{}/.kobo/KoboRoot.tgz",
            crate::settings::INTERNAL_CARD_ROOT
        ));

        tracing::debug!(path = ?deploy_path, "Deploy destination");

        #[cfg(any(test, feature = "emulator"))]
        {
            if let Some(parent) = deploy_path.parent() {
                tracing::debug!(directory = ?parent, "Creating parent directory");
                std::fs::create_dir_all(parent)?;
            }
        }

        tracing::debug!(bytes = data.len(), path = ?deploy_path, "Writing file");
        let mut file = File::create(&deploy_path)?;
        file.write_all(data)?;

        tracing::debug!(path = ?deploy_path, "Deployment complete");
        tracing::info!(path = ?deploy_path, "Update deployed successfully");

        Ok(deploy_path)
    }

    /// Opens a CI-style ZIP, reads `KoboRoot.tgz` from it, and deploys.
    pub fn extract_and_deploy(&self, zip_path: PathBuf) -> Result<PathBuf, OtaError> {
        tracing::info!(path = ?zip_path, "Extracting and deploying update");
        tracing::debug!(path = ?zip_path, "Starting extraction");

        let file = File::open(&zip_path)?;
        let mut archive = ZipArchive::new(file)?;

        tracing::debug!(file_count = archive.len(), "Opened ZIP archive");

        let mut kobo_root_data = Vec::new();
        let mut found = false;

        #[cfg(not(feature = "test"))]
        let kobo_root_name = "KoboRoot.tgz";
        #[cfg(feature = "test")]
        let kobo_root_name = "KoboRoot-test.tgz";

        tracing::debug!(target_file = kobo_root_name, "Looking for file");

        for i in 0..archive.len() {
            let mut entry = archive.by_index(i)?;
            let entry_name = entry.name().to_string();

            tracing::debug!(index = i, name = %entry_name, "Checking entry");

            if entry_name.eq(kobo_root_name) {
                tracing::debug!(name = %entry_name, "Found target file");
                entry.read_to_end(&mut kobo_root_data)?;
                found = true;
                break;
            }
        }

        if !found {
            tracing::error!(
                target_file = kobo_root_name,
                "Target file not found in artifact"
            );
            return Err(OtaError::DeploymentError(format!(
                "{} not found in artifact",
                kobo_root_name
            )));
        }

        tracing::debug!(
            bytes = kobo_root_data.len(),
            file = kobo_root_name,
            "Extracted file"
        );

        self.deploy_bytes(&kobo_root_data)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ArtifactKind {
    Zip,
    Tgz,
}

fn detect_artifact_kind(url: &str, path: &Path) -> Result<ArtifactKind, OtaError> {
    let lower = url.to_lowercase();
    if lower.ends_with(".zip") {
        return Ok(ArtifactKind::Zip);
    }
    if lower.ends_with(".tgz") || lower.ends_with(".tar.gz") {
        return Ok(ArtifactKind::Tgz);
    }

    let mut f = File::open(path)?;
    let mut magic = [0u8; 4];
    let n = f.read(&mut magic)?;
    if n >= 4 && magic[0] == 0x50 && magic[1] == 0x4b && magic[2] == 3 && magic[3] == 4 {
        return Ok(ArtifactKind::Zip);
    }
    if n >= 2 && magic[0] == 0x1f && magic[1] == 0x8b {
        return Ok(ArtifactKind::Tgz);
    }

    Err(OtaError::UnsupportedArtifact)
}

/// Prefer `HEAD` for length; fall back to `GET` with `Range: bytes=0-0` and `Content-Range`.
fn probe_content_length(http: &HttpClient, url: &str) -> Result<u64, OtaError> {
    if let Ok(resp) = http.head(url).send() {
        if resp.status().is_success() {
            if let Some(len) = resp.content_length() {
                tracing::debug!(len, "Content-Length from HEAD");
                return Ok(len);
            }
        }
    }

    let resp = http
        .get(url)
        .header("Range", "bytes=0-0")
        .send()?
        .error_for_status()?;

    if let Some(len) = resp.content_length() {
        if len > 0 {
            tracing::debug!(len, "Content-Length from ranged GET");
            return Ok(len);
        }
    }

    if let Some(cr) = resp.headers().get(reqwest::header::CONTENT_RANGE) {
        if let Ok(s) = cr.to_str() {
            if let Some(total) = s.split('/').nth(1).and_then(|p| p.parse::<u64>().ok()) {
                tracing::debug!(total, "Total size from Content-Range");
                return Ok(total);
            }
        }
    }

    Err(OtaError::MissingDownloadSize)
}

fn check_disk_space(path: &str) -> Result<(), OtaError> {
    use nix::sys::statvfs::statvfs;

    let stat = statvfs(path)?;
    let available_mb = (stat.blocks_available() as u64 * stat.block_size() as u64) / (1024 * 1024);
    tracing::debug!(path, available_mb, "Checking disk space");

    if available_mb < 100 {
        tracing::error!(
            path,
            available_mb,
            required_mb = 100,
            "Insufficient disk space"
        );
        return Err(OtaError::InsufficientSpace(available_mb));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_client() -> OtaClient {
        crate::crypto::init_crypto_provider();
        OtaClient::new().expect("client build")
    }

    #[test]
    fn test_extract_and_deploy_success() {
        let client = make_client();
        let fixture_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("src/ota/tests/fixtures/test_artifact.zip");

        let result = client.extract_and_deploy(fixture_path);

        assert!(
            result.is_ok(),
            "Deployment should succeed: {:?}",
            result.err()
        );

        let deploy_path = result.unwrap();
        assert!(
            deploy_path.exists(),
            "Deployed file should exist at {:?}",
            deploy_path
        );

        let content = std::fs::read_to_string(&deploy_path).unwrap();
        assert!(
            content.contains("Mock KoboRoot.tgz"),
            "Deployed file should contain mock content"
        );

        std::fs::remove_file(&deploy_path).ok();
    }

    #[test]
    fn test_extract_and_deploy_missing_koboroot() {
        let client = make_client();
        let fixture_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("src/ota/tests/fixtures/empty_artifact.zip");

        let result = client.extract_and_deploy(fixture_path);
        assert!(result.is_err(), "Should fail when KoboRoot.tgz is missing");

        if let Err(OtaError::DeploymentError(msg)) = result {
            assert!(
                msg.contains("not found in artifact"),
                "Error should mention missing file"
            );
        } else {
            panic!("Expected DeploymentError");
        }
    }

    #[test]
    fn test_check_disk_space_sufficient() {
        use tempfile::TempDir;
        let temp_dir = TempDir::new().unwrap();
        let result = check_disk_space(temp_dir.path().to_str().unwrap());
        assert!(
            result.is_ok(),
            "Should have sufficient disk space in temp directory"
        );
    }
}
