/// Trusted Ed25519 public keys embedded into every application build.
/// Private seeds are stored only in release CI secrets and never in Git.
pub const TRUSTED_RELEASE_KEYS: &[(&str, &str)] = &[(
    "release-v1",
    "59aacd15a7f8144941e0441c11035c186848186cc87415d1050507344ebf7932",
)];
