//! Installed, signed data packs. Pack code stays compiled into the executable;
//! declarative data such as gathering coordinates can be replaced independently.

use cg_core::ClientKind;
use cg_guide::GatheringPack;
use cg_update_protocol::{sha256_hex, SignedContentManifest, TRUSTED_RELEASE_KEYS};
use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

pub const GATHERING_PACK_ID: &str = "gathering";
const MANIFEST_NAME: &str = "manifest.json";
const MAX_CONTENT_FILE_SIZE: u64 = 64 * 1024 * 1024;
const MAX_CONTENT_TOTAL_SIZE: u64 = 128 * 1024 * 1024;

pub fn profile_content_root(data_dir: &Path, profile: ClientKind, pack: &str) -> PathBuf {
    data_dir.join("content").join(profile.id()).join(pack)
}

pub fn installed_content_revision(
    data_dir: &Path,
    profile: ClientKind,
    pack: &str,
    current_app: &str,
) -> Option<u64> {
    read_installed_manifest(
        &profile_content_root(data_dir, profile, pack),
        profile,
        pack,
        current_app,
    )
    .ok()
    .map(|manifest| manifest.payload.revision)
}

pub fn load_gathering_pack_or(
    data_dir: &Path,
    profile: ClientKind,
    bundled: GatheringPack,
) -> GatheringPack {
    match read_installed_gathering_pack(data_dir, profile) {
        Ok(pack) => {
            log::info!(
                target: "heimowan_map::content",
                "[资料包] 已加载签名采集资料包：档案={}，物品={}，位置={}",
                profile.id(),
                pack.items().len(),
                pack.locations().len()
            );
            pack
        }
        Err(error) => {
            if profile_content_root(data_dir, profile, GATHERING_PACK_ID).exists() {
                log::warn!(
                    target: "heimowan_map::content",
                    "[资料包] 已安装采集资料包无效，回退到程序内置资料：{error}"
                );
            }
            bundled
        }
    }
}

pub fn read_installed_gathering_pack(
    data_dir: &Path,
    profile: ClientKind,
) -> Result<GatheringPack, String> {
    let text = read_verified_content_file(
        data_dir,
        profile,
        GATHERING_PACK_ID,
        "gathering.json",
        env!("CARGO_PKG_VERSION"),
    )?;
    let pack = GatheringPack::from_json(&text).map_err(|error| error.to_string())?;
    if pack.items().is_empty() || pack.locations().is_empty() {
        return Err("采集资料包为空".to_owned());
    }
    Ok(pack)
}

fn read_installed_manifest(
    directory: &Path,
    profile: ClientKind,
    pack: &str,
    current_app: &str,
) -> Result<SignedContentManifest, String> {
    read_installed_manifest_with_keys(directory, profile, pack, current_app, TRUSTED_RELEASE_KEYS)
}

fn read_installed_manifest_with_keys(
    directory: &Path,
    profile: ClientKind,
    pack: &str,
    current_app: &str,
    trusted_keys: &[(&str, &str)],
) -> Result<SignedContentManifest, String> {
    let bytes = fs::read(directory.join(MANIFEST_NAME))
        .map_err(|error| format!("无法读取资料包清单：{error}"))?;
    let manifest: SignedContentManifest =
        serde_json::from_slice(&bytes).map_err(|error| format!("资料包清单格式无效：{error}"))?;
    verify_manifest_with_keys(&manifest, profile, pack, current_app, trusted_keys)?;
    Ok(manifest)
}

fn read_verified_content_file(
    data_dir: &Path,
    profile: ClientKind,
    pack: &str,
    file_name: &str,
    current_app: &str,
) -> Result<String, String> {
    read_verified_content_file_with_keys(
        data_dir,
        profile,
        pack,
        file_name,
        current_app,
        TRUSTED_RELEASE_KEYS,
    )
}

fn read_verified_content_file_with_keys(
    data_dir: &Path,
    profile: ClientKind,
    pack: &str,
    file_name: &str,
    current_app: &str,
    trusted_keys: &[(&str, &str)],
) -> Result<String, String> {
    let directory = profile_content_root(data_dir, profile, pack);
    let manifest =
        read_installed_manifest_with_keys(&directory, profile, pack, current_app, trusted_keys)?;
    let file = manifest
        .payload
        .files
        .iter()
        .find(|file| file.name == file_name)
        .ok_or_else(|| format!("资料包缺少 {file_name}"))?;
    let bytes = fs::read(directory.join(file_name))
        .map_err(|error| format!("无法读取资料文件 {file_name}：{error}"))?;
    if bytes.len() as u64 != file.size || sha256_hex(&bytes) != file.sha256 {
        return Err(format!("资料文件 {file_name} 校验失败"));
    }
    String::from_utf8(bytes).map_err(|error| format!("资料文件 {file_name} 不是 UTF-8：{error}"))
}

fn verify_manifest_with_keys(
    manifest: &SignedContentManifest,
    profile: ClientKind,
    pack: &str,
    current_app: &str,
    trusted_keys: &[(&str, &str)],
) -> Result<(), String> {
    manifest
        .verify(trusted_keys)
        .map_err(|error| format!("资料包签名验证失败：{error}"))?;
    manifest
        .payload
        .validate_for(profile.id(), pack, current_app)
        .map_err(|error| error.to_string())
}

pub fn install_content_pack(
    signed_manifest: &SignedContentManifest,
    zip_path: &Path,
    update_root: &Path,
    data_dir: &Path,
    profile: ClientKind,
    current_app: &str,
) -> Result<u64, String> {
    install_content_pack_with_keys(
        signed_manifest,
        zip_path,
        update_root,
        data_dir,
        profile,
        current_app,
        TRUSTED_RELEASE_KEYS,
    )
}

fn install_content_pack_with_keys(
    signed_manifest: &SignedContentManifest,
    zip_path: &Path,
    update_root: &Path,
    data_dir: &Path,
    profile: ClientKind,
    current_app: &str,
    trusted_keys: &[(&str, &str)],
) -> Result<u64, String> {
    let payload = &signed_manifest.payload;
    verify_manifest_with_keys(
        signed_manifest,
        profile,
        &payload.pack_id,
        current_app,
        trusted_keys,
    )?;
    if sha256_hex(&fs::read(zip_path).map_err(|error| error.to_string())?) != payload.asset.sha256 {
        return Err("资料包 SHA-256 校验失败".to_owned());
    }
    let staging = update_root.join(format!(
        "content-staging-{}-{}",
        payload.profile, payload.revision
    ));
    let _ = fs::remove_dir_all(&staging);
    fs::create_dir_all(&staging).map_err(|error| format!("无法创建资料暂存目录：{error}"))?;
    extract_content_zip(zip_path, &staging, payload)?;
    fs::write(
        staging.join(MANIFEST_NAME),
        serde_json::to_vec_pretty(signed_manifest)
            .map_err(|error| format!("无法编码资料包清单：{error}"))?,
    )
    .map_err(|error| format!("无法写入资料包清单：{error}"))?;
    read_installed_manifest_with_keys(
        &staging,
        profile,
        &payload.pack_id,
        current_app,
        trusted_keys,
    )?;

    let target = profile_content_root(data_dir, profile, &payload.pack_id);
    let parent = target
        .parent()
        .ok_or_else(|| "资料包目标目录无效".to_owned())?;
    fs::create_dir_all(parent).map_err(|error| format!("无法创建资料目录：{error}"))?;
    let backup = update_root.join(format!(
        "content-backup-{}-{}",
        payload.profile, payload.revision
    ));
    let _ = fs::remove_dir_all(&backup);
    if target.exists() {
        fs::rename(&target, &backup).map_err(|error| format!("无法备份旧资料包：{error}"))?;
    }
    if let Err(error) = fs::rename(&staging, &target) {
        if backup.exists() {
            let _ = fs::rename(&backup, &target);
        }
        return Err(format!("无法启用新资料包：{error}"));
    }
    let _ = fs::remove_dir_all(&backup);
    Ok(payload.revision)
}

fn extract_content_zip(
    zip_path: &Path,
    staging: &Path,
    payload: &cg_update_protocol::ContentPayload,
) -> Result<(), String> {
    let expected: BTreeMap<_, _> = payload
        .files
        .iter()
        .map(|file| (file.name.as_str(), file))
        .collect();
    let mut archive = zip::ZipArchive::new(
        fs::File::open(zip_path).map_err(|error| format!("无法打开资料包：{error}"))?,
    )
    .map_err(|error| format!("资料包 ZIP 无效：{error}"))?;
    let mut seen = BTreeMap::new();
    let mut total = 0_u64;
    for index in 0..archive.len() {
        let mut entry = archive
            .by_index(index)
            .map_err(|error| format!("无法读取资料包条目：{error}"))?;
        if entry.is_dir() {
            continue;
        }
        let name = entry
            .name()
            .map_err(|error| format!("资料条目名称无效：{error}"))?
            .into_owned();
        let declared = expected
            .get(name.as_str())
            .ok_or_else(|| format!("资料包包含清单外文件：{name}"))?;
        if entry.size() > MAX_CONTENT_FILE_SIZE {
            return Err(format!("资料文件过大：{name}"));
        }
        let mut bytes = Vec::with_capacity(entry.size() as usize);
        entry
            .by_ref()
            .take(MAX_CONTENT_FILE_SIZE + 1)
            .read_to_end(&mut bytes)
            .map_err(|error| format!("无法解压资料文件 {name}：{error}"))?;
        total = total
            .checked_add(bytes.len() as u64)
            .ok_or_else(|| "资料包解压大小溢出".to_owned())?;
        if total > MAX_CONTENT_TOTAL_SIZE {
            return Err("资料包解压后总大小超过限制".to_owned());
        }
        if bytes.len() as u64 != declared.size || sha256_hex(&bytes) != declared.sha256 {
            return Err(format!("资料文件 {name} 与签名清单不一致"));
        }
        if seen.insert(name.clone(), ()).is_some() {
            return Err(format!("资料包包含重复文件：{name}"));
        }
        fs::write(staging.join(&name), bytes)
            .map_err(|error| format!("无法写入资料文件 {name}：{error}"))?;
    }
    if seen.len() != expected.len() {
        return Err("资料包缺少签名清单中的文件".to_owned());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use cg_update_protocol::{
        expected_content_asset_name, public_key_hex, ContentFile, ContentPayload, UpdateAsset,
        CONTENT_SCHEMA_VERSION, STABLE_CHANNEL,
    };
    use std::io::{Cursor, Write};
    use zip::write::SimpleFileOptions;

    const MINIMAL_PACK: &str = r#"{"schema_version":1,"sources":[],"items":[{"id":"logging:test","name":"测试","skill":"logging","level":1,"source_id":"test"}],"locations":[{"id":"logging:test:1","item_id":"logging:test","map_id":"bluecg:map/0/100.dat","precision":"area","source_id":"test"}]}"#;

    fn signed_fixture(
        profile: ClientKind,
    ) -> (
        SignedContentManifest,
        Vec<u8>,
        Vec<(&'static str, &'static str)>,
    ) {
        let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
        archive
            .start_file("gathering.json", SimpleFileOptions::default())
            .unwrap();
        archive.write_all(MINIMAL_PACK.as_bytes()).unwrap();
        let zip = archive.finish().unwrap().into_inner();
        let asset_name = expected_content_asset_name(profile.id(), GATHERING_PACK_ID, 7).unwrap();
        let payload = ContentPayload {
            schema_version: CONTENT_SCHEMA_VERSION,
            channel: STABLE_CHANNEL.to_owned(),
            profile: profile.id().to_owned(),
            pack_id: GATHERING_PACK_ID.to_owned(),
            revision: 7,
            version: "0.2.24".to_owned(),
            tag: "v0.2.24".to_owned(),
            published_at: "2026-12-23T00:00:00Z".to_owned(),
            min_app: "0.2.23".to_owned(),
            notes: String::new(),
            asset: UpdateAsset {
                name: asset_name,
                size: zip.len() as u64,
                sha256: sha256_hex(&zip),
            },
            files: vec![ContentFile {
                name: "gathering.json".to_owned(),
                size: MINIMAL_PACK.len() as u64,
                sha256: sha256_hex(MINIMAL_PACK.as_bytes()),
            }],
        };
        let secret = "33".repeat(32);
        let public = public_key_hex(&secret).unwrap();
        let trusted: Vec<(&'static str, &'static str)> =
            vec![("test-v1", Box::leak(public.into_boxed_str()))];
        (
            SignedContentManifest::sign(payload, "test-v1", &secret).unwrap(),
            zip,
            trusted,
        )
    }

    #[test]
    fn signed_content_pack_installs_atomically_and_detects_tampering() {
        let temp = tempfile::tempdir().unwrap();
        let update_root = temp.path().join("update");
        fs::create_dir_all(&update_root).unwrap();
        let (manifest, zip, trusted) = signed_fixture(ClientKind::BlueCg);
        let zip_path = update_root.join(&manifest.payload.asset.name);
        fs::write(&zip_path, zip).unwrap();

        assert_eq!(
            install_content_pack_with_keys(
                &manifest,
                &zip_path,
                &update_root,
                temp.path(),
                ClientKind::BlueCg,
                "0.2.23",
                &trusted,
            )
            .unwrap(),
            7
        );
        assert_eq!(
            read_verified_content_file_with_keys(
                temp.path(),
                ClientKind::BlueCg,
                GATHERING_PACK_ID,
                "gathering.json",
                "0.2.23",
                &trusted,
            )
            .unwrap(),
            MINIMAL_PACK
        );

        let installed = profile_content_root(temp.path(), ClientKind::BlueCg, GATHERING_PACK_ID)
            .join("gathering.json");
        fs::write(installed, "tampered").unwrap();
        assert!(read_verified_content_file_with_keys(
            temp.path(),
            ClientKind::BlueCg,
            GATHERING_PACK_ID,
            "gathering.json",
            "0.2.23",
            &trusted,
        )
        .is_err());
    }

    #[test]
    fn signed_content_pack_cannot_cross_client_profiles() {
        let temp = tempfile::tempdir().unwrap();
        let update_root = temp.path().join("update");
        fs::create_dir_all(&update_root).unwrap();
        let (manifest, zip, trusted) = signed_fixture(ClientKind::BlueCg);
        let zip_path = update_root.join(&manifest.payload.asset.name);
        fs::write(&zip_path, zip).unwrap();
        assert!(install_content_pack_with_keys(
            &manifest,
            &zip_path,
            &update_root,
            temp.path(),
            ClientKind::MainlandClassic3000,
            "0.2.23",
            &trusted,
        )
        .is_err());
    }
}
