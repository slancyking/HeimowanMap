//! Release proof for the BlueCG maze socket. No update signing keys or user IDs.
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn certificate(public_key: &str) -> String {
    format!("heimowan-maze/release/v1\nbluecg\n{VERSION}\n{public_key}")
}

/// Called by the release signer only. Only the disposable build seed is bundled.
pub fn issue(root: &SigningKey, build: &SigningKey) -> String {
    let key = hex::encode(build.verifying_key().as_bytes());
    let signature = root.sign(certificate(&key).as_bytes());
    format!(
        "{}:{}:{}",
        hex::encode(build.as_bytes()),
        hex::encode(root.verifying_key().as_bytes()),
        hex::encode(signature.to_bytes())
    )
}

// Do not implement Debug or Serialize: neither logs nor wire data may include the seed.
pub struct Credential {
    build: SigningKey,
    certificate: String,
}

impl Credential {
    pub fn public_key(&self) -> String {
        hex::encode(self.build.verifying_key().as_bytes())
    }

    /// Check the build seed, version and certificate agree. Only the server
    /// decides which issuer to trust, using its independently configured key.
    pub fn parse(value: &str) -> Option<Self> {
        let (seed, rest) = value.split_once(':')?;
        let (issuer, signature) = rest.split_once(':')?;
        let build = SigningKey::from_bytes(&decode(seed)?);
        let root = VerifyingKey::from_bytes(&decode(issuer)?).ok()?;
        let key = hex::encode(build.verifying_key().as_bytes());
        root.verify_strict(
            certificate(&key).as_bytes(),
            &Signature::from_bytes(&decode(signature)?),
        )
        .ok()?;
        Some(Self {
            build,
            certificate: signature.into(),
        })
    }

    pub fn response(&self, challenge: &str) -> Option<String> {
        // Sign only a fixed-domain proof for a canonical, 32-byte challenge.
        if hex::encode(decode::<32>(challenge)?) != challenge {
            return None;
        }
        let public_key = self.public_key();
        let body = certificate(&public_key);
        let message = format!("heimowan-maze/connect/v1\n{challenge}\n{body}");
        let proof = self.build.sign(message.as_bytes());
        Some(
            serde_json::json!({
                "type": "auth", "profile": "bluecg", "version": VERSION,
                "public_key": public_key, "certificate": self.certificate,
                "proof": hex::encode(proof.to_bytes())
            })
            .to_string(),
        )
    }
}

fn decode<const N: usize>(value: &str) -> Option<[u8; N]> {
    let mut bytes = [0; N];
    hex::decode_to_slice(value, &mut bytes).ok()?;
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_build_key_signs_challenges_and_no_seed_is_sent() {
        let root = SigningKey::from_bytes(&[1; 32]);
        let build = SigningKey::from_bytes(&[2; 32]);
        let data = issue(&root, &build);
        assert!(!data.contains(&hex::encode(root.as_bytes())));
        let credential = Credential::parse(&data).unwrap();
        assert!(Credential::parse(&data.replacen("02", "03", 1)).is_none());
        assert!(Credential::parse(&data[1..]).is_none());
        let proof = credential.response(&"ab".repeat(32)).unwrap();
        assert!(!proof.contains(&hex::encode(build.as_bytes())));
        assert!(!proof.contains(&hex::encode(root.as_bytes())));
        assert_ne!(proof, credential.response(&"cd".repeat(32)).unwrap());
        for invalid in [
            "",
            "xyz",
            &"ab".repeat(31),
            &"AB".repeat(32),
            &"zz".repeat(32),
        ] {
            assert!(credential.response(invalid).is_none());
        }
    }
}
