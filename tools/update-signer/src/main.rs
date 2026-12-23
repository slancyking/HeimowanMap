use cg_update_protocol::{
    expected_content_asset_name, public_key_hex, sha256_hex, ContentFile, ContentPayload,
    SignedContentManifest, SignedUpdateManifest, UpdateAsset, UpdatePayload,
    CONTENT_SCHEMA_VERSION, STABLE_CHANNEL, UPDATER_PROTOCOL_VERSION, UPDATE_SCHEMA_VERSION,
};
use std::env;
use std::fs;
use std::io::Read;
use std::path::PathBuf;

fn main() {
    if let Err(error) = run() {
        eprintln!("update-signer: {error}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let args: Vec<String> = env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("public-key") => {
            let secret = signing_key()?;
            println!("{}", public_key_hex(&secret).map_err(|error| error.to_string())?);
            Ok(())
        }
        Some("verify") => {
            let path = args.get(1).ok_or("usage: update-signer verify MANIFEST")?;
            let manifest: SignedUpdateManifest =
                serde_json::from_slice(&fs::read(path).map_err(|error| error.to_string())?)
                    .map_err(|error| error.to_string())?;
            manifest
                .verify(cg_update_protocol::TRUSTED_RELEASE_KEYS)
                .map_err(|error| error.to_string())?;
            println!("signature ok: {} {} {}", manifest.payload.profile, manifest.payload.version, manifest.key_id);
            Ok(())
        }
        Some("verify-content") => {
            let path = args
                .get(1)
                .ok_or("usage: update-signer verify-content MANIFEST")?;
            let manifest: SignedContentManifest =
                serde_json::from_slice(&fs::read(path).map_err(|error| error.to_string())?)
                    .map_err(|error| error.to_string())?;
            manifest
                .verify(cg_update_protocol::TRUSTED_RELEASE_KEYS)
                .map_err(|error| error.to_string())?;
            manifest
                .payload
                .validate_for(
                    &manifest.payload.profile,
                    &manifest.payload.pack_id,
                    &manifest.payload.min_app,
                )
                .map_err(|error| error.to_string())?;
            println!(
                "signature ok: {} {} r{}",
                manifest.payload.profile, manifest.payload.pack_id, manifest.payload.revision
            );
            Ok(())
        }
        Some("sign") => sign(&args[1..]),
        Some("sign-content") => sign_content(&args[1..]),
        _ => Err("usage: update-signer public-key | verify MANIFEST | sign --profile PROFILE --version VERSION --asset FILE --out MANIFEST [--notes TEXT] [--published-at TIME] [--key-id release-v1]".to_owned()),
    }
}

fn sign(args: &[String]) -> Result<(), String> {
    let mut profile = None;
    let mut version = None;
    let mut asset_file = None;
    let mut output = None;
    let mut notes = String::new();
    let mut published_at = None;
    let mut key_id = "release-v1".to_owned();
    let mut index = 0;
    while index < args.len() {
        let option = args[index].as_str();
        let value = args
            .get(index + 1)
            .ok_or_else(|| format!("missing value for {option}"))?;
        match option {
            "--profile" => profile = Some(value.clone()),
            "--version" => version = Some(value.clone()),
            "--asset" => asset_file = Some(PathBuf::from(value)),
            "--out" => output = Some(PathBuf::from(value)),
            "--notes" => notes = value.clone(),
            "--published-at" => published_at = Some(value.clone()),
            "--key-id" => key_id = value.clone(),
            _ => return Err(format!("unknown option {option}")),
        }
        index += 2;
    }
    let profile = profile.ok_or("--profile is required")?;
    let version = version.ok_or("--version is required")?;
    let asset_path = asset_file.ok_or("--asset is required")?;
    let output = output.ok_or("--out is required")?;
    let expected_name = cg_update_protocol::expected_asset_name(&profile, &version)
        .ok_or_else(|| format!("unknown profile {profile}"))?;
    if asset_path.file_name().and_then(|name| name.to_str()) != Some(expected_name.as_str()) {
        return Err(format!("asset must be named {expected_name}"));
    }
    let asset_bytes = fs::read(&asset_path).map_err(|error| error.to_string())?;
    let published_at = published_at.unwrap_or_else(|| {
        format!(
            "{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|value| value.as_secs())
                .unwrap_or(0)
        )
    });
    let payload = UpdatePayload {
        schema_version: UPDATE_SCHEMA_VERSION,
        channel: STABLE_CHANNEL.to_owned(),
        profile,
        tag: format!("v{version}"),
        version: version.clone(),
        published_at,
        min_updater: UPDATER_PROTOCOL_VERSION,
        notes,
        asset: UpdateAsset {
            name: expected_name,
            size: asset_bytes.len() as u64,
            sha256: sha256_hex(&asset_bytes),
        },
    };
    payload
        .validate_for(
            &payload.profile,
            &payload.asset.name,
            UPDATER_PROTOCOL_VERSION,
        )
        .map_err(|error| error.to_string())?;
    let manifest = SignedUpdateManifest::sign(payload, key_id, &signing_key()?)
        .map_err(|error| error.to_string())?;
    let json = serde_json::to_string_pretty(&manifest).map_err(|error| error.to_string())?;
    if let Some(parent) = output.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    fs::write(&output, format!("{json}\n")).map_err(|error| error.to_string())?;
    Ok(())
}

fn signing_key() -> Result<String, String> {
    env::var("HEIMOWAN_UPDATE_SIGNING_KEY")
        .map(|value| value.trim().to_owned())
        .map_err(|_| "HEIMOWAN_UPDATE_SIGNING_KEY is not set".to_owned())
}

fn sign_content(args: &[String]) -> Result<(), String> {
    let mut profile = None;
    let mut pack = None;
    let mut version = None;
    let mut tag = None;
    let mut revision = None;
    let mut min_app = None;
    let mut asset_file = None;
    let mut output = None;
    let mut notes = String::new();
    let mut published_at = None;
    let mut key_id = "release-v1".to_owned();
    let mut index = 0;
    while index < args.len() {
        let option = args[index].as_str();
        let value = args
            .get(index + 1)
            .ok_or_else(|| format!("missing value for {option}"))?;
        match option {
            "--profile" => profile = Some(value.clone()),
            "--pack" => pack = Some(value.clone()),
            "--version" => version = Some(value.clone()),
            "--tag" => tag = Some(value.clone()),
            "--revision" => revision = Some(value.parse::<u64>().map_err(|_| "invalid revision")?),
            "--min-app" => min_app = Some(value.clone()),
            "--asset" => asset_file = Some(PathBuf::from(value)),
            "--out" => output = Some(PathBuf::from(value)),
            "--notes" => notes = value.clone(),
            "--published-at" => published_at = Some(value.clone()),
            "--key-id" => key_id = value.clone(),
            _ => return Err(format!("unknown option {option}")),
        }
        index += 2;
    }
    let profile = profile.ok_or("--profile is required")?;
    let pack = pack.ok_or("--pack is required")?;
    let version = version.ok_or("--version is required")?;
    let revision = revision.ok_or("--revision is required")?;
    let min_app = min_app.unwrap_or_else(|| version.clone());
    let tag = tag.unwrap_or_else(|| format!("v{version}"));
    let asset_path = asset_file.ok_or("--asset is required")?;
    let output = output.ok_or("--out is required")?;
    let expected_name = expected_content_asset_name(&profile, &pack, revision)
        .ok_or_else(|| "invalid content asset name inputs".to_owned())?;
    if asset_path.file_name().and_then(|name| name.to_str()) != Some(expected_name.as_str()) {
        return Err(format!("asset must be named {expected_name}"));
    }
    let asset_bytes = fs::read(&asset_path).map_err(|error| error.to_string())?;
    let mut archive =
        zip::ZipArchive::new(fs::File::open(&asset_path).map_err(|error| error.to_string())?)
            .map_err(|error| error.to_string())?;
    let mut files = Vec::new();
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).map_err(|error| error.to_string())?;
        if entry.is_dir() {
            continue;
        }
        let name = entry
            .name()
            .map_err(|error| error.to_string())?
            .into_owned();
        let mut bytes = Vec::new();
        entry
            .read_to_end(&mut bytes)
            .map_err(|error| error.to_string())?;
        files.push(ContentFile {
            name,
            size: bytes.len() as u64,
            sha256: sha256_hex(&bytes),
        });
    }
    files.sort_by(|left, right| left.name.cmp(&right.name));
    let published_at = published_at.unwrap_or_else(|| {
        format!(
            "{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|value| value.as_secs())
                .unwrap_or(0)
        )
    });
    let payload = ContentPayload {
        schema_version: CONTENT_SCHEMA_VERSION,
        channel: STABLE_CHANNEL.to_owned(),
        profile: profile.clone(),
        pack_id: pack.clone(),
        revision,
        version,
        tag,
        published_at,
        min_app,
        notes,
        asset: UpdateAsset {
            name: expected_name,
            size: asset_bytes.len() as u64,
            sha256: sha256_hex(&asset_bytes),
        },
        files,
    };
    payload
        .validate_for(&profile, &pack, &payload.min_app)
        .map_err(|error| error.to_string())?;
    let manifest = SignedContentManifest::sign(payload, key_id, &signing_key()?)
        .map_err(|error| error.to_string())?;
    let json = serde_json::to_string_pretty(&manifest).map_err(|error| error.to_string())?;
    if let Some(parent) = output.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    fs::write(&output, format!("{json}\n")).map_err(|error| error.to_string())?;
    Ok(())
}
