//! Signed, profile-scoped update manifests shared by the application and the
//! release signing tool.

use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::cmp::Ordering;
use std::fmt;

pub const UPDATE_SCHEMA_VERSION: u32 = 2;
pub const CONTENT_SCHEMA_VERSION: u32 = 1;
pub const UPDATER_PROTOCOL_VERSION: u32 = 2;
pub const STABLE_CHANNEL: &str = "stable";
pub const MAX_ASSET_SIZE: u64 = 256 * 1024 * 1024;

mod release_keys;
pub use release_keys::TRUSTED_RELEASE_KEYS;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateAsset {
    pub name: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdatePayload {
    pub schema_version: u32,
    pub channel: String,
    pub profile: String,
    pub version: String,
    pub tag: String,
    pub published_at: String,
    pub min_updater: u32,
    #[serde(default)]
    pub notes: String,
    pub asset: UpdateAsset,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignedUpdateManifest {
    pub key_id: String,
    pub payload: UpdatePayload,
    /// Hex-encoded Ed25519 signature over `serde_json::to_vec(&payload)`.
    pub signature: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContentFile {
    pub name: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContentPayload {
    pub schema_version: u32,
    pub channel: String,
    pub profile: String,
    pub pack_id: String,
    pub revision: u64,
    pub version: String,
    pub tag: String,
    pub published_at: String,
    pub min_app: String,
    #[serde(default)]
    pub notes: String,
    pub asset: UpdateAsset,
    pub files: Vec<ContentFile>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignedContentManifest {
    pub key_id: String,
    pub payload: ContentPayload,
    pub signature: String,
}

#[derive(Debug, thiserror::Error)]
pub enum UpdateProtocolError {
    #[error("unable to serialize update payload: {0}")]
    Serialize(#[from] serde_json::Error),
    #[error("update signing key is invalid")]
    InvalidSigningKey,
    #[error("update signature is missing or malformed")]
    InvalidSignatureEncoding,
    #[error("update manifest was signed by an unknown key")]
    UnknownKey,
    #[error("update manifest signature verification failed")]
    BadSignature,
    #[error("unsupported update manifest schema {0}")]
    Schema(u32),
    #[error("unsupported update channel")]
    Channel,
    #[error("update manifest belongs to profile {actual}, expected {expected}")]
    Profile { actual: String, expected: String },
    #[error("update version or tag is invalid")]
    Version,
    #[error("update version and tag do not match")]
    TagMismatch,
    #[error("update asset name is invalid for this profile/version")]
    AssetName,
    #[error("update asset size is invalid")]
    AssetSize,
    #[error("update asset SHA-256 is invalid")]
    AssetHash,
    #[error(
        "update manifest requires a newer updater protocol ({required}, supported {supported})"
    )]
    UpdaterTooOld { required: u32, supported: u32 },
    #[error("content manifest belongs to pack {actual}, expected {expected}")]
    Pack { actual: String, expected: String },
    #[error("content pack requires app {required}, current is {current}")]
    AppTooOld { required: String, current: String },
    #[error("content pack file list is invalid")]
    Files,
}

impl SignedUpdateManifest {
    pub fn sign(
        payload: UpdatePayload,
        key_id: impl Into<String>,
        secret_key_hex: &str,
    ) -> Result<Self, UpdateProtocolError> {
        let signing_key = parse_signing_key(secret_key_hex)?;
        let signature = signing_key.sign(&canonical_payload_bytes(&payload)?);
        Ok(Self {
            key_id: key_id.into(),
            payload,
            signature: encode_hex(&signature.to_bytes()),
        })
    }

    pub fn verify(&self, trusted_keys: &[(&str, &str)]) -> Result<(), UpdateProtocolError> {
        let public_hex = trusted_keys
            .iter()
            .find_map(|(key_id, public_key)| (*key_id == self.key_id).then_some(*public_key))
            .ok_or(UpdateProtocolError::UnknownKey)?;
        let public_bytes: [u8; 32] =
            decode_hex(public_hex).ok_or(UpdateProtocolError::UnknownKey)?;
        let verifying_key =
            VerifyingKey::from_bytes(&public_bytes).map_err(|_| UpdateProtocolError::UnknownKey)?;
        let signature_bytes: [u8; 64] =
            decode_hex(&self.signature).ok_or(UpdateProtocolError::InvalidSignatureEncoding)?;
        let signature = Signature::from_bytes(&signature_bytes);
        verifying_key
            .verify(&canonical_payload_bytes(&self.payload)?, &signature)
            .map_err(|_| UpdateProtocolError::BadSignature)
    }
}

impl UpdatePayload {
    pub fn validate_for(
        &self,
        expected_profile: &str,
        expected_asset_name: &str,
        supported_updater: u32,
    ) -> Result<(), UpdateProtocolError> {
        if self.schema_version != UPDATE_SCHEMA_VERSION {
            return Err(UpdateProtocolError::Schema(self.schema_version));
        }
        if self.channel != STABLE_CHANNEL {
            return Err(UpdateProtocolError::Channel);
        }
        if self.profile != expected_profile {
            return Err(UpdateProtocolError::Profile {
                actual: self.profile.clone(),
                expected: expected_profile.to_owned(),
            });
        }
        let _version = SemanticVersion::parse(&self.version).ok_or(UpdateProtocolError::Version)?;
        if self.tag != format!("v{}", self.version) {
            return Err(UpdateProtocolError::TagMismatch);
        }
        if self.asset.name != expected_asset_name {
            return Err(UpdateProtocolError::AssetName);
        }
        if self.asset.size == 0 || self.asset.size > MAX_ASSET_SIZE {
            return Err(UpdateProtocolError::AssetSize);
        }
        if self.asset.sha256.len() != 64
            || !self
                .asset
                .sha256
                .bytes()
                .all(|value| value.is_ascii_hexdigit())
        {
            return Err(UpdateProtocolError::AssetHash);
        }
        if self.min_updater == 0 || self.min_updater > supported_updater {
            return Err(UpdateProtocolError::UpdaterTooOld {
                required: self.min_updater,
                supported: supported_updater,
            });
        }
        Ok(())
    }

    pub fn is_newer_than(&self, current: &str) -> bool {
        match (
            SemanticVersion::parse(current),
            SemanticVersion::parse(&self.version),
        ) {
            (Some(current), Some(candidate)) => candidate > current,
            _ => false,
        }
    }
}

impl SignedContentManifest {
    pub fn sign(
        payload: ContentPayload,
        key_id: impl Into<String>,
        secret_key_hex: &str,
    ) -> Result<Self, UpdateProtocolError> {
        let signing_key = parse_signing_key(secret_key_hex)?;
        let signature = signing_key.sign(&canonical_content_bytes(&payload)?);
        Ok(Self {
            key_id: key_id.into(),
            payload,
            signature: encode_hex(&signature.to_bytes()),
        })
    }

    pub fn verify(&self, trusted_keys: &[(&str, &str)]) -> Result<(), UpdateProtocolError> {
        let public_hex = trusted_keys
            .iter()
            .find_map(|(key_id, public_key)| (*key_id == self.key_id).then_some(*public_key))
            .ok_or(UpdateProtocolError::UnknownKey)?;
        let public_bytes: [u8; 32] =
            decode_hex(public_hex).ok_or(UpdateProtocolError::UnknownKey)?;
        let verifying_key =
            VerifyingKey::from_bytes(&public_bytes).map_err(|_| UpdateProtocolError::UnknownKey)?;
        let signature_bytes: [u8; 64] =
            decode_hex(&self.signature).ok_or(UpdateProtocolError::InvalidSignatureEncoding)?;
        let signature = Signature::from_bytes(&signature_bytes);
        verifying_key
            .verify(&canonical_content_bytes(&self.payload)?, &signature)
            .map_err(|_| UpdateProtocolError::BadSignature)
    }
}

impl ContentPayload {
    pub fn validate_for(
        &self,
        expected_profile: &str,
        expected_pack: &str,
        current_app: &str,
    ) -> Result<(), UpdateProtocolError> {
        if self.schema_version != CONTENT_SCHEMA_VERSION {
            return Err(UpdateProtocolError::Schema(self.schema_version));
        }
        if self.channel != STABLE_CHANNEL {
            return Err(UpdateProtocolError::Channel);
        }
        if self.profile != expected_profile {
            return Err(UpdateProtocolError::Profile {
                actual: self.profile.clone(),
                expected: expected_profile.to_owned(),
            });
        }
        if self.pack_id != expected_pack {
            return Err(UpdateProtocolError::Pack {
                actual: self.pack_id.clone(),
                expected: expected_pack.to_owned(),
            });
        }
        if self.revision == 0
            || self.version.trim().is_empty()
            || self.tag.trim().is_empty()
            || !self
                .tag
                .chars()
                .all(|value| value.is_ascii_alphanumeric() || matches!(value, '.' | '_' | '-'))
        {
            return Err(UpdateProtocolError::Version);
        }
        let minimum = SemanticVersion::parse(&self.min_app).ok_or(UpdateProtocolError::Version)?;
        let current = SemanticVersion::parse(current_app).ok_or(UpdateProtocolError::Version)?;
        if current < minimum {
            return Err(UpdateProtocolError::AppTooOld {
                required: self.min_app.clone(),
                current: current_app.to_owned(),
            });
        }
        let expected_name =
            expected_content_asset_name(expected_profile, expected_pack, self.revision)
                .ok_or(UpdateProtocolError::AssetName)?;
        if self.asset.name != expected_name {
            return Err(UpdateProtocolError::AssetName);
        }
        if self.asset.size == 0 || self.asset.size > MAX_ASSET_SIZE {
            return Err(UpdateProtocolError::AssetSize);
        }
        if !valid_hash(&self.asset.sha256) {
            return Err(UpdateProtocolError::AssetHash);
        }
        if self.files.is_empty() || self.files.len() > 128 {
            return Err(UpdateProtocolError::Files);
        }
        for file in &self.files {
            if file.name.is_empty()
                || file.name.len() > 128
                || file.name.contains(['/', '\\', ':'])
                || file.name == "."
                || file.name == ".."
                || file.size > 64 * 1024 * 1024
                || !valid_hash(&file.sha256)
            {
                return Err(UpdateProtocolError::Files);
            }
        }
        Ok(())
    }
}

pub fn expected_asset_name(profile: &str, version: &str) -> Option<String> {
    match profile {
        "bluecg" => Some(format!("heimowan-map-{version}-win-x64.zip")),
        "mainland-classic-3000" => Some(format!(
            "heimowan-map-{version}-mainland-classic-win-x64.zip"
        )),
        _ => None,
    }
}

pub fn expected_content_asset_name(profile: &str, pack: &str, revision: u64) -> Option<String> {
    if revision == 0
        || !matches!(profile, "bluecg" | "mainland-classic-3000")
        || pack.is_empty()
        || !pack
            .bytes()
            .all(|value| value.is_ascii_alphanumeric() || value == b'-' || value == b'_')
    {
        return None;
    }
    Some(format!("heimowan-content-{profile}-{pack}-r{revision}.zip"))
}

pub fn public_key_hex(secret_key_hex: &str) -> Result<String, UpdateProtocolError> {
    let signing_key = parse_signing_key(secret_key_hex)?;
    Ok(encode_hex(signing_key.verifying_key().as_bytes()))
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    encode_hex(&Sha256::digest(bytes))
}

pub fn canonical_payload_bytes(payload: &UpdatePayload) -> Result<Vec<u8>, UpdateProtocolError> {
    Ok(serde_json::to_vec(payload)?)
}

pub fn canonical_content_bytes(payload: &ContentPayload) -> Result<Vec<u8>, UpdateProtocolError> {
    Ok(serde_json::to_vec(payload)?)
}

fn valid_hash(hash: &str) -> bool {
    hash.len() == 64 && hash.bytes().all(|value| value.is_ascii_hexdigit())
}

fn parse_signing_key(secret_key_hex: &str) -> Result<SigningKey, UpdateProtocolError> {
    let bytes: [u8; 32] =
        decode_hex(secret_key_hex.trim()).ok_or(UpdateProtocolError::InvalidSigningKey)?;
    Ok(SigningKey::from_bytes(&bytes))
}

fn encode_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        output.push(HEX[(byte >> 4) as usize] as char);
        output.push(HEX[(byte & 0x0f) as usize] as char);
    }
    output
}

fn decode_hex<const N: usize>(text: &str) -> Option<[u8; N]> {
    if text.len() != N * 2 {
        return None;
    }
    let mut output = [0_u8; N];
    let bytes = text.as_bytes();
    for index in 0..N {
        let high = decode_nibble(bytes[index * 2])?;
        let low = decode_nibble(bytes[index * 2 + 1])?;
        output[index] = (high << 4) | low;
    }
    Some(output)
}

fn decode_nibble(value: u8) -> Option<u8> {
    match value {
        b'0'..=b'9' => Some(value - b'0'),
        b'a'..=b'f' => Some(value - b'a' + 10),
        b'A'..=b'F' => Some(value - b'A' + 10),
        _ => None,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum PreReleaseIdentifier {
    Numeric(u64),
    Text(String),
}

impl Ord for PreReleaseIdentifier {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self, other) {
            (Self::Numeric(left), Self::Numeric(right)) => left.cmp(right),
            (Self::Numeric(_), Self::Text(_)) => Ordering::Less,
            (Self::Text(_), Self::Numeric(_)) => Ordering::Greater,
            (Self::Text(left), Self::Text(right)) => left.cmp(right),
        }
    }
}

impl PartialOrd for PreReleaseIdentifier {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SemanticVersion {
    major: u64,
    minor: u64,
    patch: u64,
    pre_release: Vec<PreReleaseIdentifier>,
}

impl SemanticVersion {
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim().trim_start_matches(['v', 'V']);
        let (core, build) = text
            .split_once('+')
            .map_or((text, None), |(a, b)| (a, Some(b)));
        if build.is_some_and(|value| value.is_empty() || !valid_identifiers(value, false)) {
            return None;
        }
        let (core, pre) = core
            .split_once('-')
            .map_or((core, None), |(a, b)| (a, Some(b)));
        let mut parts = core.split('.');
        let major = parse_numeric(parts.next()?)?;
        let minor = parse_numeric(parts.next()?)?;
        let patch = parse_numeric(parts.next()?)?;
        if parts.next().is_some() {
            return None;
        }
        let mut pre_release = Vec::new();
        if let Some(pre) = pre {
            if pre.is_empty() || !valid_identifiers(pre, true) {
                return None;
            }
            for identifier in pre.split('.') {
                if identifier.bytes().all(|value| value.is_ascii_digit()) {
                    if identifier.len() > 1 && identifier.starts_with('0') {
                        return None;
                    }
                    pre_release.push(PreReleaseIdentifier::Numeric(identifier.parse().ok()?));
                } else {
                    pre_release.push(PreReleaseIdentifier::Text(identifier.to_owned()));
                }
            }
        }
        Some(Self {
            major,
            minor,
            patch,
            pre_release,
        })
    }

    pub fn is_stable(&self) -> bool {
        self.pre_release.is_empty()
    }
}

fn parse_numeric(text: &str) -> Option<u64> {
    if text.is_empty()
        || !text.bytes().all(|value| value.is_ascii_digit())
        || (text.len() > 1 && text.starts_with('0'))
    {
        return None;
    }
    text.parse().ok()
}

fn valid_identifiers(text: &str, reject_numeric_leading_zero: bool) -> bool {
    text.split('.').all(|identifier| {
        !identifier.is_empty()
            && identifier
                .bytes()
                .all(|value| value.is_ascii_alphanumeric() || value == b'-')
            && !(reject_numeric_leading_zero
                && identifier.len() > 1
                && identifier.starts_with('0')
                && identifier.bytes().all(|value| value.is_ascii_digit()))
    })
}

impl Ord for SemanticVersion {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.major, self.minor, self.patch)
            .cmp(&(other.major, other.minor, other.patch))
            .then_with(
                || match (self.pre_release.is_empty(), other.pre_release.is_empty()) {
                    (true, true) => Ordering::Equal,
                    (true, false) => Ordering::Greater,
                    (false, true) => Ordering::Less,
                    (false, false) => self.pre_release.cmp(&other.pre_release),
                },
            )
    }
}

impl PartialOrd for SemanticVersion {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Display for SemanticVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_payload(version: &str, profile: &str) -> UpdatePayload {
        UpdatePayload {
            schema_version: UPDATE_SCHEMA_VERSION,
            channel: STABLE_CHANNEL.to_owned(),
            profile: profile.to_owned(),
            version: version.to_owned(),
            tag: format!("v{version}"),
            published_at: "2026-12-23T00:00:00Z".to_owned(),
            min_updater: UPDATER_PROTOCOL_VERSION,
            notes: "test".to_owned(),
            asset: UpdateAsset {
                name: expected_asset_name(profile, version).unwrap(),
                size: 123,
                sha256: "a".repeat(64),
            },
        }
    }

    #[test]
    fn signatures_bind_profile_version_asset_and_notes() {
        let secret = "11".repeat(32);
        let public = public_key_hex(&secret).unwrap();
        let payload = sample_payload("0.2.24", "bluecg");
        let mut signed = SignedUpdateManifest::sign(payload, "test", &secret).unwrap();
        signed.verify(&[("test", &public)]).unwrap();
        signed.payload.profile = "mainland-classic-3000".to_owned();
        assert!(matches!(
            signed.verify(&[("test", &public)]),
            Err(UpdateProtocolError::BadSignature)
        ));
    }

    #[test]
    fn manifest_validation_enforces_profile_asset_and_protocol() {
        let payload = sample_payload("0.2.24", "mainland-classic-3000");
        payload
            .validate_for(
                "mainland-classic-3000",
                "heimowan-map-0.2.24-mainland-classic-win-x64.zip",
                UPDATER_PROTOCOL_VERSION,
            )
            .unwrap();
        assert!(matches!(
            payload.validate_for(
                "bluecg",
                "heimowan-map-0.2.24-win-x64.zip",
                UPDATER_PROTOCOL_VERSION,
            ),
            Err(UpdateProtocolError::Profile { .. })
        ));
        assert!(payload
            .validate_for(
                "mainland-classic-3000",
                "heimowan-map-0.2.24-mainland-classic-win-x64.zip",
                1,
            )
            .is_err());
    }

    #[test]
    fn semantic_versions_order_prereleases_and_build_metadata() {
        let order = [
            "0.2.23",
            "0.2.24-alpha",
            "0.2.24-alpha.1",
            "0.2.24-beta",
            "0.2.24",
            "0.10.0",
        ];
        for pair in order.windows(2) {
            let left = SemanticVersion::parse(pair[0]).unwrap();
            let right = SemanticVersion::parse(pair[1]).unwrap();
            assert!(left < right, "{} should sort before {}", pair[0], pair[1]);
        }
        assert_eq!(
            SemanticVersion::parse("1.2.3+linux"),
            SemanticVersion::parse("1.2.3+windows")
        );
    }
}
