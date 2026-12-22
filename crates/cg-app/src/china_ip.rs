use std::net::{IpAddr, Ipv6Addr};
use std::sync::OnceLock;

const CHINA_IP_RANGES: &str = include_str!("china_ip_ranges.txt");

#[derive(Debug)]
struct MainlandRanges {
    ipv4: Vec<(u32, u32)>,
    ipv6: Vec<(u128, u128)>,
}

pub fn is_mainland_china_ip(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(ipv4) => ranges().contains_v4(u32::from(ipv4)),
        IpAddr::V6(ipv6) => {
            if let Some(mapped) = ipv6.to_ipv4_mapped() {
                ranges().contains_v4(u32::from(mapped))
            } else {
                ranges().contains_v6(u128::from(ipv6))
            }
        }
    }
}

impl MainlandRanges {
    fn contains_v4(&self, address: u32) -> bool {
        contains(&self.ipv4, address)
    }

    fn contains_v6(&self, address: u128) -> bool {
        contains(&self.ipv6, address)
    }
}

fn ranges() -> &'static MainlandRanges {
    static CACHE: OnceLock<MainlandRanges> = OnceLock::new();
    CACHE.get_or_init(|| parse_ranges(CHINA_IP_RANGES))
}

fn contains<T: Ord + Copy>(ranges: &[(T, T)], address: T) -> bool {
    let index = ranges.partition_point(|(start, _)| *start <= address);
    index > 0 && address <= ranges[index - 1].1
}

fn merge_overlaps<T: Ord + Copy>(ranges: &mut Vec<(T, T)>) {
    ranges.sort_unstable_by(|left, right| left.0.cmp(&right.0).then(left.1.cmp(&right.1)));
    let mut merged: Vec<(T, T)> = Vec::with_capacity(ranges.len());
    for &(start, end) in ranges.iter() {
        if let Some(last) = merged.last_mut() {
            if start <= last.1 {
                if end > last.1 {
                    last.1 = end;
                }
                continue;
            }
        }
        merged.push((start, end));
    }
    *ranges = merged;
}

fn parse_ranges(text: &str) -> MainlandRanges {
    let mut ipv4 = Vec::new();
    let mut ipv6 = Vec::new();
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut fields = line.split_whitespace();
        match fields.next() {
            Some("v4") => {
                let start = fields.next().and_then(|value| value.parse::<u32>().ok());
                let end = fields.next().and_then(|value| value.parse::<u32>().ok());
                if let (Some(start), Some(end)) = (start, end) {
                    if start <= end {
                        ipv4.push((start, end));
                    }
                }
            }
            Some("v6") => {
                let Some((address, prefix)) = fields.next().and_then(|value| value.split_once('/'))
                else {
                    continue;
                };
                let (Ok(address), Ok(prefix)) =
                    (address.parse::<Ipv6Addr>(), prefix.parse::<u32>())
                else {
                    continue;
                };
                if prefix > 128 {
                    continue;
                }
                let mask = if prefix == 0 {
                    0
                } else {
                    u128::MAX << (128 - prefix)
                };
                let start = u128::from(address) & mask;
                let end = start | !mask;
                ipv6.push((start, end));
            }
            _ => {}
        }
    }
    merge_overlaps(&mut ipv4);
    merge_overlaps(&mut ipv6);
    MainlandRanges { ipv4, ipv6 }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn china(value: &str) -> bool {
        is_mainland_china_ip(value.parse().unwrap())
    }

    #[test]
    fn built_in_ranges_recognize_mainland_ipv4_and_ipv6() {
        assert!(china("1.0.1.1"));
        assert!(china("114.114.114.114"));
        assert!(china("223.5.5.5"));
        assert!(china("2400:3200::1"));
        assert!(china("240e::1"));
        assert!(china("::ffff:223.5.5.5"));
    }

    #[test]
    fn built_in_ranges_exclude_private_and_overseas_addresses() {
        assert!(!china("8.8.8.8"));
        assert!(!china("1.1.1.1"));
        assert!(!china("64.176.45.23"));
        assert!(!china("192.168.1.1"));
        assert!(!china("127.0.0.1"));
        assert!(!china("2001:4860:4860::8888"));
        assert!(!china("2606:4700:4700::1111"));
        assert!(!china("::1"));
    }

    #[test]
    fn range_parser_handles_boundaries_and_overlapping_entries() {
        let parsed =
            parse_ranges("# comment\nv4 10 20\nv4 15 30\nv4 40 40\nv6 2400:3200::/32\nv6 broken\n");
        assert_eq!(parsed.ipv4, vec![(10, 30), (40, 40)]);
        let ranges = MainlandRanges {
            ipv4: parsed.ipv4,
            ipv6: parsed.ipv6,
        };
        assert!(ranges.contains_v4(10));
        assert!(ranges.contains_v4(30));
        assert!(!ranges.contains_v4(31));
        assert!(ranges.contains_v4(40));
        assert!(!ranges.contains_v4(41));
        assert!(ranges.contains_v6(u128::from(
            "2400:3200:ffff:ffff:ffff:ffff:ffff:ffff"
                .parse::<Ipv6Addr>()
                .unwrap()
        )));
        assert!(!ranges.contains_v6(u128::from("2400:3201::".parse::<Ipv6Addr>().unwrap())));
    }
}
