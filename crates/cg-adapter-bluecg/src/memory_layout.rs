//! Resolves verified global addresses by matching unmodified client instructions.

use crate::profile_bluecg::BlueCgProfile;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AddressSource {
    Signature,
    FixedFallback,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LocatedAddress {
    pub address: usize,
    pub source: AddressSource,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResolvedLayout {
    pub map_name: LocatedAddress,
    pub player_east: LocatedAddress,
    pub player_south: LocatedAddress,
    pub map_floor: LocatedAddress,
    pub map_sub: LocatedAddress,
    pub map_id: LocatedAddress,
}

pub fn fallback_layout(profile: &BlueCgProfile) -> ResolvedLayout {
    ResolvedLayout {
        map_name: LocatedAddress {
            address: profile.map_name_address,
            source: AddressSource::FixedFallback,
        },
        player_east: LocatedAddress {
            address: profile.player_east_address,
            source: AddressSource::FixedFallback,
        },
        player_south: LocatedAddress {
            address: profile.player_south_address,
            source: AddressSource::FixedFallback,
        },
        map_floor: LocatedAddress {
            address: profile.map_floor_address,
            source: AddressSource::FixedFallback,
        },
        map_sub: LocatedAddress {
            address: profile.map_sub_address,
            source: AddressSource::FixedFallback,
        },
        map_id: LocatedAddress {
            address: profile.map_id_address,
            source: AddressSource::FixedFallback,
        },
    }
}

pub fn resolve_layout_from_image(
    image: &[u8],
    image_base: usize,
    profile: &BlueCgProfile,
) -> ResolvedLayout {
    let in_image = |address: usize| {
        address >= image_base && address.saturating_sub(image_base) < image.len().max(1)
    };
    let signature = |pattern: &str, offsets: &[usize]| {
        find_signature(image, pattern, offsets)
            .filter(|values| values.iter().all(|value| in_image(*value)))
    };

    let floor_and_id = signature(
        "8B 54 24 1C A3 ?? ?? ?? ?? 52 8B 54 24 24 52 51 50 89 0D ?? ?? ?? ?? E8",
        &[5, 19],
    );
    let sub = signature(
        "8B 44 24 08 8B 0D ?? ?? ?? ?? 8B 54 24 04 81 EC 2C 01 00 00",
        &[6],
    );
    let position = signature(
        "8B 15 ?? ?? ?? ?? A1 ?? ?? ?? ?? 89 15 ?? ?? ?? ?? A3 ?? ?? ?? ?? 83 C4 10 C3",
        &[2, 7],
    );
    let name = signature(
        "83 F9 18 77 ?? 8D 7C 24 ?? 83 C9 FF F2 AE F7 D1 2B F9 8B D1 8B F7 BF ?? ?? ?? ?? C1 E9 02 F3 A5",
        &[23],
    );
    let floor_address = floor_and_id
        .as_ref()
        .and_then(|values| values.first().copied());
    let id_address = floor_and_id
        .as_ref()
        .and_then(|values| values.get(1).copied());
    let east_address = position.as_ref().and_then(|values| values.first().copied());
    let south_address = position.as_ref().and_then(|values| values.get(1).copied());

    ResolvedLayout {
        map_name: locate(
            name.and_then(|values| values.first().copied()),
            profile.map_name_address,
        ),
        player_east: locate(east_address, profile.player_east_address),
        player_south: locate(south_address, profile.player_south_address),
        map_floor: locate(floor_address, profile.map_floor_address),
        map_sub: locate(
            sub.and_then(|values| values.first().copied()),
            profile.map_sub_address,
        ),
        map_id: locate(id_address, profile.map_id_address),
    }
}

fn locate(found: Option<usize>, fallback: usize) -> LocatedAddress {
    match found {
        Some(address) => LocatedAddress {
            address,
            source: AddressSource::Signature,
        },
        None => LocatedAddress {
            address: fallback,
            source: AddressSource::FixedFallback,
        },
    }
}

fn find_signature(image: &[u8], pattern: &str, offsets: &[usize]) -> Option<Vec<usize>> {
    let tokens: Vec<_> = pattern.split_whitespace().collect();
    let mut masked = Vec::with_capacity(tokens.len());
    for token in &tokens {
        masked.push(if *token == "??" {
            None
        } else {
            Some(u8::from_str_radix(token, 16).ok()?)
        });
    }
    let first = masked.first().copied().flatten()?;
    let mut cursor = 0;
    while cursor + masked.len() <= image.len() {
        let relative = image[cursor..image.len() - masked.len() + 1]
            .iter()
            .position(|value| *value == first)?;
        let start = cursor + relative;
        if masked
            .iter()
            .enumerate()
            .all(|(index, expected)| expected.is_none_or(|value| image[start + index] == value))
        {
            let mut addresses = Vec::with_capacity(offsets.len());
            for offset in offsets {
                let bytes = image.get(start + offset..start + offset + 4)?;
                addresses.push(u32::from_le_bytes(bytes.try_into().ok()?) as usize);
            }
            return Some(addresses);
        }
        cursor = start + 1;
    }
    None
}
