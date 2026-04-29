//! Parsed **git describe** version strings (e.g. from `GIT_VERSION` at build time).
//!
//! Used for display, settings migration metadata, and serialization — not for network calls.

use serde::{de::Visitor, Deserialize, Deserializer, Serialize, Serializer};

/// Invalid [`GitVersion`] string.
#[derive(Debug, thiserror::Error)]
pub enum VersionError {
    /// Invalid version format.
    #[error("invalid version format: {0}")]
    InvalidFormat(String),
}

/// A parsed `git describe` version string.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitVersion {
    major: u64,
    minor: u64,
    patch: u64,
    commits_ahead: u64,
    hash: Option<String>,
    dirty: bool,
}

impl std::fmt::Display for GitVersion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "v{}.{}.{}", self.major, self.minor, self.patch)?;

        if self.commits_ahead > 0 {
            if let Some(ref hash) = self.hash {
                write!(f, "-{}-g{}", self.commits_ahead, hash)?;
            }
        }

        if self.dirty {
            write!(f, "-dirty")?;
        }

        Ok(())
    }
}

impl std::str::FromStr for GitVersion {
    type Err = VersionError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

impl GitVersion {
    /// Parses a version string in git describe format.
    ///
    /// Supported formats:
    /// - `v0.9.46` — tagged release
    /// - `v0.9.46-5-gabc123` — development build with commits ahead
    /// - `v0.9.46-5-gabc123-dirty` — dirty working tree
    pub fn parse(version: &str) -> Result<Self, VersionError> {
        let original = version.to_string();
        let (version, dirty) = version
            .strip_suffix("-dirty")
            .map_or((version, false), |v| (v, true));

        let parts: Vec<&str> = version.split('-').collect();

        if parts.is_empty() {
            return Err(VersionError::InvalidFormat(original));
        }

        let semver = parts[0];
        let (major, minor, patch) = parse_semver(semver)?;

        let (commits_ahead, hash) = if parts.len() == 3 {
            let ahead = parts[1]
                .parse::<u64>()
                .map_err(|_| VersionError::InvalidFormat(original.clone()))?;
            let hash = parts[2]
                .strip_prefix('g')
                .ok_or_else(|| VersionError::InvalidFormat(original.clone()))?
                .to_string();
            (ahead, Some(hash))
        } else if parts.len() == 1 {
            (0, None)
        } else {
            return Err(VersionError::InvalidFormat(original));
        };

        Ok(GitVersion {
            major,
            minor,
            patch,
            commits_ahead,
            hash,
            dirty,
        })
    }

    /// Returns the major version number.
    pub fn major(&self) -> u64 {
        self.major
    }

    /// Returns the minor version number.
    pub fn minor(&self) -> u64 {
        self.minor
    }

    /// Returns the patch version number.
    pub fn patch(&self) -> u64 {
        self.patch
    }

    /// Returns the number of commits ahead of the tag.
    pub fn commits_ahead(&self) -> u64 {
        self.commits_ahead
    }

    /// Returns the git hash if present.
    pub fn hash(&self) -> Option<&str> {
        self.hash.as_deref()
    }

    /// Returns true if the working tree was dirty.
    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// Returns true if this is a tagged release (no commits ahead).
    pub fn is_tagged_release(&self) -> bool {
        self.commits_ahead == 0
    }
}

impl Serialize for GitVersion {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for GitVersion {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct GitVersionVisitor;

        impl Visitor<'_> for GitVersionVisitor {
            type Value = GitVersion;

            fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
                formatter.write_str("a git version string (e.g., 'v1.2.3' or 'v1.2.3-5-gabc123')")
            }

            fn visit_str<E>(self, value: &str) -> Result<Self::Value, E>
            where
                E: serde::de::Error,
            {
                GitVersion::parse(value).map_err(serde::de::Error::custom)
            }
        }

        deserializer.deserialize_str(GitVersionVisitor)
    }
}

/// Returns the current application version from compile-time environment.
///
/// On the emulator path this function panics if the version string cannot be parsed,
/// catching build issues early during development. On the app path it logs a warning
/// and falls back to `v0.0.0` so a bad build descriptor does not crash the device.
pub fn get_current_version() -> GitVersion {
    let version_str = env!("GIT_VERSION");

    match version_str.parse() {
        Ok(version) => version,
        Err(e) => {
            #[cfg(feature = "emulator")]
            panic!("compile-time GIT_VERSION is not a valid git-describe string: {e}");

            #[cfg(not(feature = "emulator"))]
            {
                tracing::warn!(
                    error = %e,
                    version = version_str,
                    "Failed to parse compile-time GIT_VERSION; falling back to v0.0.0"
                );
                "v0.0.0"
                    .parse()
                    .expect("v0.0.0 is always a valid version string")
            }
        }
    }
}

fn parse_semver(semver: &str) -> Result<(u64, u64, u64), VersionError> {
    let without_v = semver.strip_prefix('v').unwrap_or(semver);
    let nums: Vec<&str> = without_v.split('.').collect();

    if nums.len() != 3 {
        return Err(VersionError::InvalidFormat(semver.to_string()));
    }

    let major = nums[0]
        .parse::<u64>()
        .map_err(|_| VersionError::InvalidFormat(semver.to_string()))?;
    let minor = nums[1]
        .parse::<u64>()
        .map_err(|_| VersionError::InvalidFormat(semver.to_string()))?;
    let patch = nums[2]
        .parse::<u64>()
        .map_err(|_| VersionError::InvalidFormat(semver.to_string()))?;

    Ok((major, minor, patch))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_release_version() {
        let v = GitVersion::parse("v0.9.46").unwrap();
        assert_eq!(v.major(), 0);
        assert_eq!(v.minor(), 9);
        assert_eq!(v.patch(), 46);
        assert_eq!(v.commits_ahead(), 0);
        assert!(v.hash().is_none());
        assert!(!v.is_dirty());
        assert!(v.is_tagged_release());
    }

    #[test]
    fn test_parse_development_version() {
        let v = GitVersion::parse("v0.9.46-5-gabc123").unwrap();
        assert_eq!(v.major(), 0);
        assert_eq!(v.minor(), 9);
        assert_eq!(v.patch(), 46);
        assert_eq!(v.commits_ahead(), 5);
        assert_eq!(v.hash(), Some("abc123"));
        assert!(!v.is_dirty());
        assert!(!v.is_tagged_release());
    }

    #[test]
    fn test_parse_dirty_version() {
        let v = GitVersion::parse("v0.9.46-5-gabc123-dirty").unwrap();
        assert_eq!(v.major(), 0);
        assert_eq!(v.minor(), 9);
        assert_eq!(v.patch(), 46);
        assert_eq!(v.commits_ahead(), 5);
        assert_eq!(v.hash(), Some("abc123"));
        assert!(v.is_dirty());
    }

    #[test]
    fn test_parse_without_v_prefix() {
        let v = GitVersion::parse("0.9.46").unwrap();
        assert_eq!(v.major(), 0);
        assert_eq!(v.minor(), 9);
        assert_eq!(v.patch(), 46);
    }

    #[test]
    fn test_parse_invalid_version() {
        assert!(GitVersion::parse("invalid").is_err());
        assert!(GitVersion::parse("v1.2").is_err());
        assert!(GitVersion::parse("v1.2.3.4").is_err());
        assert!(GitVersion::parse("v1.2.3-abc").is_err());
    }

    #[test]
    fn test_git_version_serde_roundtrip() {
        let versions = vec!["v0.9.46", "v0.9.46-5-gabc123", "v0.9.46-5-gabc123-dirty"];

        for version_str in versions {
            let version: GitVersion = version_str.parse().unwrap();
            let serialized = serde_json::to_string(&version).unwrap();
            let deserialized: GitVersion = serde_json::from_str(&serialized).unwrap();
            assert_eq!(version, deserialized);
            assert_eq!(serialized, format!("\"{}\"", version_str));
        }
    }

    #[test]
    fn test_git_version_deserialize_from_string() {
        let json = "\"v0.9.46-5-gabc123\"";
        let version: GitVersion = serde_json::from_str(json).unwrap();
        assert_eq!(version.major(), 0);
        assert_eq!(version.minor(), 9);
        assert_eq!(version.patch(), 46);
        assert_eq!(version.commits_ahead(), 5);
        assert_eq!(version.hash(), Some("abc123"));
    }
}
