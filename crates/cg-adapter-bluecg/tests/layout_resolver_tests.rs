use cg_adapter_bluecg::memory_layout::{resolve_layout_from_image, AddressSource};
use cg_adapter_bluecg::profile_bluecg::BLUECG;

fn place_signature(image: &mut [u8], start: usize, pattern: &str, replacements: &[(usize, usize)]) {
    for (index, token) in pattern.split_whitespace().enumerate() {
        if token != "??" {
            image[start + index] = u8::from_str_radix(token, 16).unwrap();
        }
    }
    for (offset, value) in replacements {
        image[start + offset..start + offset + 4].copy_from_slice(&(*value as u32).to_le_bytes());
    }
}

#[test]
fn resolves_all_supported_addresses_from_aob_signatures() {
    let base = BLUECG.image_base;
    let mut image = vec![0_u8; 0x4000];
    let name = base + 0x1020;
    let east = base + 0x1030;
    let south = base + 0x1034;
    let floor = base + 0x1040;
    let sub = base + 0x1044;
    let id = base + 0x1048;

    place_signature(
        &mut image,
        0x100,
        "8B 54 24 1C A3 ?? ?? ?? ?? 52 8B 54 24 24 52 51 50 89 0D ?? ?? ?? ?? E8",
        &[(5, floor), (19, id)],
    );
    place_signature(
        &mut image,
        0x200,
        "8B 44 24 08 8B 0D ?? ?? ?? ?? 8B 54 24 04 81 EC 2C 01 00 00",
        &[(6, sub)],
    );
    place_signature(
        &mut image,
        0x300,
        "8B 15 ?? ?? ?? ?? A1 ?? ?? ?? ?? 89 15 ?? ?? ?? ?? A3 ?? ?? ?? ?? 83 C4 10 C3",
        &[(2, east), (7, south)],
    );
    place_signature(
        &mut image,
        0x400,
        "83 F9 18 77 ?? 8D 7C 24 ?? 83 C9 FF F2 AE F7 D1 2B F9 8B D1 8B F7 BF ?? ?? ?? ?? C1 E9 02 F3 A5",
        &[(23, name)],
    );

    let layout = resolve_layout_from_image(&image, base, &BLUECG);

    assert_eq!(layout.map_name.address, name);
    assert_eq!(layout.player_east.address, east);
    assert_eq!(layout.player_south.address, south);
    assert_eq!(layout.map_floor.address, floor);
    assert_eq!(layout.map_sub.address, sub);
    assert_eq!(layout.map_id.address, id);
    assert_eq!(layout.map_name.source, AddressSource::Signature);
}

#[test]
fn uses_the_verified_client_profile_when_signatures_are_unavailable() {
    let layout = resolve_layout_from_image(&[], BLUECG.image_base, &BLUECG);

    assert_eq!(layout.map_name.address, BLUECG.map_name_address);
    assert_eq!(layout.player_east.address, BLUECG.player_east_address);
    assert_eq!(layout.map_id.address, BLUECG.map_id_address);
    assert_eq!(layout.map_id.source, AddressSource::FixedFallback);
}
