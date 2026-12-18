#!/usr/bin/env python3
"""Build reviewed gathering data from the four BlueCG Wiki tables.

The output is a compiled data pack input.  It deliberately keeps unresolved
Wiki rows as reference text: a missing map binding must not hide a gathering
location from the user or turn an approximate coordinate into a navigation
target.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import struct
import urllib.request
from dataclasses import dataclass, field
from html.parser import HTMLParser
from pathlib import Path
from typing import Any


PAGES = {
    "mining": "https://gamerch.com/blue-cg/452884",
    "hunting": "https://gamerch.com/blue-cg/452901",
    "logging": "https://gamerch.com/blue-cg/452900",
    "cutting": "https://gamerch.com/blue-cg/452906",
}

PROFILE = "bluecg"
MAP_PREFIX = "bluecg:map/0/"
REFERENCE_MAP = "reference:wiki"


@dataclass
class Segment:
    text: str = ""
    links: list[tuple[str, str]] = field(default_factory=list)


@dataclass
class Cell:
    segments: list[Segment] = field(default_factory=lambda: [Segment()])


class WikiTableParser(HTMLParser):
    def __init__(self) -> None:
        super().__init__(convert_charrefs=True)
        self.tables: list[list[list[Cell]]] = []
        self.table: list[list[Cell]] | None = None
        self.row: list[Cell] | None = None
        self.cell: Cell | None = None
        self.link: tuple[str, str] | None = None

    def handle_starttag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        if tag == "table":
            self.table = []
        elif tag == "tr" and self.table is not None:
            self.row = []
        elif tag in ("td", "th") and self.row is not None:
            self.cell = Cell()
        elif tag == "br" and self.cell is not None:
            self.cell.segments.append(Segment())
        elif tag == "a" and self.cell is not None:
            href = dict(attrs).get("href") or ""
            self.link = (href, "")
            self.cell.segments[-1].links.append(self.link)

    def handle_endtag(self, tag: str) -> None:
        if tag == "a":
            self.link = None
        elif tag in ("td", "th") and self.cell is not None and self.row is not None:
            for segment in self.cell.segments:
                segment.text = re.sub(r"\s+", " ", segment.text).strip()
                segment.links = [
                    (href, re.sub(r"\s+", " ", text).strip())
                    for href, text in segment.links
                ]
            self.row.append(self.cell)
            self.cell = None
        elif tag == "tr" and self.row is not None and self.table is not None:
            self.table.append(self.row)
            self.row = None
        elif tag == "table" and self.table is not None:
            self.tables.append(self.table)
            self.table = None

    def handle_data(self, data: str) -> None:
        if self.cell is None:
            return
        self.cell.segments[-1].text += data
        if self.link is not None:
            href, text = self.link
            self.link = (href, text + data)
            self.cell.segments[-1].links[-1] = self.link


def map_id(numeric_id: int) -> str:
    return f"{MAP_PREFIX}{numeric_id}.dat"


# IDs and names come from the classic BlueCG map-name table.  Only IDs whose
# fixed files actually exist in BlueCG's map/0 directory are emitted.
EXTRA_MAPS: dict[int, tuple[str, list[str], str, str]] = {
    402: ("莎莲娜", ["莎蓮娜島"], "野外", "莎莲娜岛"),
    2000: ("伊尔村", ["伊爾村"], "城镇", "芙蕾雅岛"),
    2400: ("亚留特村", ["亞留特村"], "城镇", "芙蕾雅岛"),
    3000: ("加纳村", ["加納村"], "城镇", "索奇亚岛"),
    3200: ("奇利村", ["奇利村"], "城镇", "索奇亚岛"),
    4000: ("杰诺瓦镇", ["傑諾瓦鎮"], "城镇", "莎莲娜岛"),
    4200: ("蒂娜村", ["蒂娜村"], "城镇", "莎莲娜岛"),
    4300: ("阿巴尼斯村", ["阿巴尼斯村"], "城镇", "莎莲娜岛"),
    4400: ("魔法大学", ["魔法大學"], "建筑", "莎莲娜岛"),
    4410: ("魔法大学内部", ["魔法大學內部"], "建筑", "莎莲娜岛"),
    4404: ("青龙的洞窟 地下1楼", ["青龍的洞窟 地下1樓"], "洞窟", "莎莲娜岛"),
    4405: ("青龙的洞窟 地下2楼", ["青龍的洞窟 地下2樓"], "洞窟", "莎莲娜岛"),
    4409: ("青龙之巢", ["青龍之巢"], "洞窟", "莎莲娜岛"),
    14000: (
        "莎莲娜西方洞窟 地下1楼",
        ["莎蓮娜西方洞窟 地下1樓", "莎蓮娜西邊洞窟 地下1樓"],
        "洞窟",
        "莎莲娜岛",
    ),
    14001: (
        "莎莲娜西方洞窟 地下2楼",
        ["莎蓮娜西方洞窟 地下2樓", "莎蓮娜西邊洞窟 地下2樓"],
        "洞窟",
        "莎莲娜岛",
    ),
    14002: (
        "莎莲娜西方洞窟 地下3楼",
        ["莎蓮娜西方洞窟 地下3樓", "莎蓮娜西邊洞窟 地下3樓"],
        "洞窟",
        "莎莲娜岛",
    ),
    15003: ("索奇亚海底洞窟 地下2楼", ["索奇亞海底洞窟 地下2樓"], "洞窟", "索奇亚岛"),
    15004: ("索奇亚海底洞窟 地下1楼", ["索奇亞海底洞窟 地下1樓"], "洞窟", "索奇亚岛"),
    15005: ("索奇亚海底洞窟 地下1楼", ["索奇亞海底洞窟 地下1樓", "另一地形"], "洞窟", "索奇亚岛"),
    15006: ("莎莲娜海底洞窟 地下2楼", ["莎蓮娜海底洞窟 地下2樓", "另一地形"], "洞窟", "莎莲娜岛"),
    13001: ("洪恩大风穴", ["角笛大風穴", "洪恩大風穴"], "洞窟", "索奇亚岛"),
    15203: ("海贼之岛", ["海賊之島", "海賊的島嶼"], "野外", "莎莲娜岛"),
    15303: ("海贼之森", ["海賊之森", "海賊的森林"], "野外", "莎莲娜岛"),
    15593: ("维诺亚海底洞窟 地下2楼", ["維諾亞海底洞窟 地下2樓"], "洞窟", "芙蕾雅岛"),
    15594: ("维诺亚海底洞窟 地下3楼", ["維諾亞海底洞窟 地下3樓"], "洞窟", "芙蕾雅岛"),
    33000: ("米内葛尔岛", ["米內葛爾島"], "野外", "米内葛尔岛"),
    33500: ("坎那贝拉村", ["坎那貝拉村"], "城镇", "米内葛尔岛"),
    34000: ("南恰拉山 第1通路", ["南恰拉山 第1通路"], "洞窟", "米内葛尔岛"),
    34002: ("南恰拉山 第2通路", ["南恰拉山 第2通路"], "洞窟", "米内葛尔岛"),
    34013: ("海峡通道 地下1楼", ["海峽通道 地下1樓"], "洞窟", "米内葛尔岛"),
    34014: ("海峡通道 地下2楼", ["海峽通道 地下2樓"], "洞窟", "米内葛尔岛"),
    34015: ("海峡通道 地下3楼", ["海峽通道 地下3樓"], "洞窟", "米内葛尔岛"),
    46013: ("伊利斯矿山 地下1楼", ["伊利斯礦山 地下1樓"], "洞窟", "库鲁克斯岛"),
    59501: ("温迪尔平原", ["溫迪爾平原"], "野外", "艾夏岛"),
    59502: ("梅布尔隘地", ["梅布爾隘地"], "野外", "艾夏岛"),
    59505: ("光之路", ["辛梅爾光之路"], "野外", "辛梅尔"),
    59520: ("艾尔莎岛", ["艾爾莎島"], "野外", "艾夏岛"),
    59679: ("黑历史之石洞 第1层", ["黑歷史之石洞 第1層"], "洞窟", "艾夏岛"),
    59680: ("黑历史之石洞 第2层", ["黑歷史之石洞 第2層"], "洞窟", "艾夏岛"),
    59697: ("崩塌的入口 地下1楼", ["崩壞的入口 地下1樓"], "洞窟", "艾夏岛"),
    59698: ("崩塌的入口 地下2楼", ["崩壞的入口 地下2樓"], "洞窟", "艾夏岛"),
    65448: ("织之岛", ["織之島"], "野外", "辛梅尔"),
}


def original_anchor(text: str) -> str:
    return text


def resolve_maps(text: str, anchors: list[str]) -> list[int]:
    """Resolve a Wiki location phrase only when its floor/location is clear."""

    def has(*words: str) -> bool:
        return any(word in text for word in words)

    # This coordinate identifies a house on the outdoor city map.  The bat is
    # acquired in a separate kitchen interior whose cell is not given by Wiki.
    if text.startswith("法蘭城畢夫魯家"):
        return []

    # Specific named places must be checked before their parent region.
    if "國營第24坑道" in text:
        if has("地下4樓", "地下四樓", "4樓"):
            return [11501]
        if has("地下3樓", "地下三樓", "3樓"):
            return [11500]
        if has("地下2樓", "地下二樓", "2樓", "B2"):
            return [11014]
        if has("地下1樓", "地下一樓", "1樓", "B1"):
            return [11013]
        return []
    if "莎蓮娜西邊洞窟" in text or "莎蓮娜西方洞窟" in text:
        if has("地下3樓", "地下三樓", "3樓"):
            return [14002]
        if has("地下2樓", "地下二樓", "2樓"):
            return [14001]
        if has("地下1樓", "地下一樓", "1樓"):
            return [14000]
        return []
    if "海峽通道" in text:
        if has("地下3樓", "地下三樓", "3樓"):
            return [34015]
        if has("地下2樓", "地下二樓", "2樓"):
            return [34014]
        if has("地下1樓", "地下一樓", "1樓"):
            return [34013]
        return []
    if "洪恩大風穴出口" in text:
        return [300]
    if "洪恩大風穴" in text:
        return [13001]
    if "崩壞的入口" in text or "崩塌的入口" in text:
        if has("地下2樓", "地下二樓", "2樓"):
            return [59698]
        if has("地下1樓", "地下一樓", "1樓"):
            return [59697]
        return []
    if "哈巴魯東邊洞穴" in text:
        if has("地下2樓", "地下二樓", "2樓"):
            return [11004]
        if has("地下1樓", "地下一樓", "1樓"):
            return [11003]
        return []
    if "維諾亞洞窟" in text:
        if has("小路"):
            return []
        if has("地下2樓", "地下二樓", "2樓"):
            return [11001]
        if has("地下1樓", "地下一樓", "1樓"):
            return [11000]
        return []
    if "莎蓮娜海底洞窟" in text:
        if has("地下2樓", "地下二樓", "2樓"):
            return [15001, 15006]
        if has("地下1樓", "地下一樓", "1樓"):
            return [15000]
        return []
    if "索奇亞海底洞窟" in text:
        if has("地下2樓", "地下二樓", "2樓"):
            return [15003]
        if has("地下1樓", "地下一樓", "1樓"):
            return [15004, 15005]
        return []
    if "青龍的洞窟" in text:
        if has("地下2樓", "地下二樓", "B2"):
            return [4405]
        if has("地下1樓", "地下一樓", "B1"):
            return [4404]
        return []
    if "青龍之巢" in text:
        return [4409]
    if "伊利斯礦山" in text:
        if has("地下1樓", "地下一樓"):
            return [46013]
        if has("大坑道", "入口"):
            return [46014]
        return [46014]
    if "黑歷史之石洞" in text:
        floor = re.search(r"([1-7])樓|第([1-7])層", text)
        if floor:
            level = int(floor.group(1) or floor.group(2))
            return [59678 + level] if level <= 2 else []
        return []
    if "南恰拉山" in text:
        if has("第2", "第二"):
            return [34002]
        if has("第1", "第一"):
            return [34000]
        return []

    if "蓋雷布倫森林" in text:
        return [59500]
    if "法蘭城遺跡" in text:
        return [59510]
    if "布拉基姆高地" in text:
        return [59503, 59504]
    if "溫迪爾平原" in text:
        return [59501]
    if "梅布爾隘地" in text:
        return [59502]

    if "魔法大學" in text:
        beyond_interior = any(
            int(east) > 79 or int(south) > 79
            for east, south in re.findall(r"\(\s*(\d+)\s*[,.]\s*(\d+)\s*\)", text)
        )
        if beyond_interior:
            return [4400]
        if has("出去", "外出", "西北樹林", "附近的海", "附近海", "往西的海", "海邊", "海岸"):
            return [4400]
        if has("內", "裡面", "地底湖", "豬窩", "稻田"):
            return [4410]
        return [4400]

    if "庫魯克斯島" in text:
        if has("哥拉爾城", "哥拉爾鎮"):
            return [43100] if not has("域", "過橋", "東方", "北城門") else [43000]
        if has("米諾基亞", "貝尼恰斯"):
            return [43000]
        return [43000]
    if "庫魯克斯" in text:
        return [43000]
    if "米內葛爾" in text:
        return [33000]
    if "米內葛爾島" in text:
        return [33000]
    if "坎那貝拉村" in text:
        if has("域", "外", "西方"):
            return [33000]
        return [33500]
    if "阿凱魯法村" in text:
        if has("域", "外") or re.search(r"\((?:2\d\d|3\d\d|4\d\d|\d{3})", text):
            return [33000]
        return [33200]

    if "光之路" in text:
        return [59505]
    if "織之島" in text or "织之岛" in text:
        return [65448]
    if "德威特島" in text:
        return []
    if "魯多特盆地" in text or "克瑞村" in text or "摩頓村" in text:
        return []
    if "哈那可半島" in text or "普雷德島" in text:
        return []
    if "貝尼恰斯火山" in text or "雷姆" in text or "海峽通道" in text:
        return []
    if "尼維爾海村" in text:
        return []

    if "維諾亞海底洞窟" in text:
        if has("地下3", "3F", "3樓"):
            return [15594]
        if has("地下2", "2F", "2樓"):
            return [15593]
        return [15592]
    if "海賊的礦山" in text:
        return [15103]
    if "海賊的島" in text:
        return [15203]
    if "海賊的森林" in text or "海賊之森" in text:
        return [15303]

    # Cities have separate small town maps; coordinates beyond their roughly
    # 150-cell bounds refer to the surrounding field even if "域" was omitted.
    far_from_town = any(
        int(east) > 149 or int(south) > 149
        for east, south in re.findall(r"\(\s*(\d+)\s*[,.]\s*(\d+)\s*\)", text)
    )
    if "亞留特村" in text:
        return [100] if far_from_town or has("域", "門", "外", "海岸", "山麓", "邊") else [2400]
    if "伊爾村" in text:
        return [100] if far_from_town or has("域", "門", "出去", "海岸", "街道", "山麓", "邊") else [2000]
    if "維諾亞村" in text:
        return [100] if far_from_town or has("外", "東南方", "門", "域") else [2100]
    if "奇利村" in text:
        return [300] if far_from_town or has("域", "門", "出去", "海岸", "山", "森林", "周邊") else [3200]
    if "加納村" in text:
        return [300] if far_from_town or has("域", "門", "外", "附近") else [3000]
    if "傑諾瓦" in text:
        return [400, 402] if far_from_town or has("域", "出去", "花園", "路", "橋", "村西", "村東") else [4000]
    if "蒂娜村" in text:
        return [400, 402] if far_from_town or has("域", "門", "外") else [4200]
    if "阿巴尼斯村" in text:
        return [400, 402] if far_from_town or has("域", "外", "海", "附近") else [4300]

    if "芙蕾雅" in text or "芙蕾亞" in text:
        return [100]
    if "法蘭城" in text:
        return [100] if has(
            "門外",
            "門出去",
            "東門外",
            "西門外",
            "南門外",
            "域",
            "山",
            "山谷",
            "海岸",
            "海邊",
            "森林",
            "花園",
            "橋",
            "附近",
        ) else [1000]
    if "索奇亞" in text:
        return [300]
    if "莎蓮娜" in text:
        return [400, 402]
    if "米諾基亞" in text:
        return [43000]
    if "哥拉爾" in text:
        return [43000] if has("域", "城", "過橋", "東方") else [43100]
    return []


def parse_coordinate_points(text: str) -> tuple[list[tuple[int, int]], bool]:
    ranges = re.findall(r"\(\s*[^()]*[~～-][^()]*\)", text)
    # A hyphen in a negative number is not a map range; gathering coordinates
    # are non-negative, so this simple check is sufficient.
    has_range = any(re.search(r"\d\s*[~～-]\s*\d", value) for value in ranges)
    matches = list(re.finditer(r"\(\s*(\d+)\s*[,.]\s*(\d+)\s*\)", text))
    if has_range:
        return [], True
    if not matches:
        return [], False

    # Several pairs separated only by punctuation are alternative cells for
    # the same named place: (11.7)、(5.30)、(33.6).  Explanatory text between
    # pairs (for example a second building or floor) makes the pin ambiguous.
    if len(matches) > 1:
        for left, right in zip(matches, matches[1:]):
            connector = text[left.end() : right.start()]
            if connector.strip(" 、,，;；"):
                return [], False
    return [(int(match.group(1)), int(match.group(2))) for match in matches], False


def slug(text: str, prefix: str, used: set[str]) -> str:
    digest = hashlib.sha1(text.encode("utf-8")).hexdigest()[:10]
    base = f"{prefix}:{digest}"
    if base not in used:
        used.add(base)
        return base
    index = 2
    while f"{base}:{index}" in used:
        index += 1
    result = f"{base}:{index}"
    used.add(result)
    return result


def load_items(data_dir: Path) -> dict[tuple[str, str], str]:
    main = json.loads((data_dir / "gathering.json").read_text(encoding="utf-8"))
    extra = json.loads((data_dir / "gathering_items.json").read_text(encoding="utf-8"))
    result: dict[tuple[str, str], str] = {}
    for item in main["items"] + extra["items"]:
        key = (item["skill"], item["name"])
        if key in result:
            raise RuntimeError(f"duplicate gathering item definition: {key}")
        result[key] = item["id"]
    return result


def download(url: str) -> bytes:
    request = urllib.request.Request(url, headers={"User-Agent": "Mozilla/5.0"})
    with urllib.request.urlopen(request, timeout=30) as response:
        return response.read()


def load_dimensions(game_dir: Path | None, numeric_ids: set[int]) -> dict[int, tuple[int, int] | None]:
    result: dict[int, tuple[int, int] | None] = {}
    for numeric_id in numeric_ids:
        if game_dir is None:
            result[numeric_id] = None
            continue
        path = game_dir / "map" / "0" / f"{numeric_id}.dat"
        try:
            header = path.read_bytes()[:20]
            result[numeric_id] = struct.unpack_from("<ii", header, 12)
        except (OSError, struct.error):
            result[numeric_id] = None
    return result


def build(
    html_dir: Path | None, data_dir: Path, game_dir: Path | None
) -> tuple[list[dict[str, Any]], list[dict[str, Any]], dict[str, Any]]:
    item_ids = load_items(data_dir)
    existing = json.loads((data_dir / "gathering.json").read_text(encoding="utf-8"))
    existing_keys = {
        (
            location["item_id"],
            location["map_id"],
            location.get("east"),
            location.get("south"),
            location["precision"],
        )
        for location in existing["locations"]
    }
    used_ids = {location["id"] for location in existing["locations"]}
    generated: list[dict[str, Any]] = []
    stats: dict[str, Any] = {
        "item_rows": 0,
        "segments": 0,
        "resolved_pins": 0,
        "resolved_areas": 0,
        "reference_only": 0,
        "items_with_locations": set(),
        "items_with_pins": set(),
        "unresolved_examples": [],
        "out_of_bounds_downgraded": 0,
    }
    dimensions: dict[int, tuple[int, int] | None] = {}

    for skill, url in PAGES.items():
        if html_dir is not None:
            raw = (html_dir / f"{skill}.html").read_bytes()
        else:
            raw = download(url)
        parser = WikiTableParser()
        parser.feed(raw.decode("utf-8"))
        for table in parser.tables:
            for row in table:
                if len(row) < 3:
                    continue
                level_text = row[0].segments[0].text.strip()
                if not re.fullmatch(r"[0-9０-９]+", level_text):
                    continue
                stats["item_rows"] += 1
                item_name = " ".join(
                    segment.text.strip()
                    for segment in row[1].segments
                    if segment.text.strip()
                )
                item_name = re.sub(r"\s*\*1$", "", item_name)
                item_id = item_ids.get((skill, item_name))
                if item_id is None:
                    raise RuntimeError(f"unknown item row: {skill} {level_text} {item_name!r}")
                for segment_index, segment in enumerate(row[2].segments):
                    text = segment.text.strip()
                    if not text:
                        continue
                    if text.startswith(("※", "任務")) or (
                        text.startswith("(")
                        and not re.search(r"\d", text)
                    ):
                        if generated and generated[-1]["item_id"] == item_id:
                            generated[-1]["note"] = (
                                generated[-1]["note"] + "；" + text
                            ).strip("；")
                        continue
                    stats["segments"] += 1
                    stats["items_with_locations"].add(item_id)
                    anchors = [label for href, label in segment.links if "/blue-cg/" in href]
                    maps = resolve_maps(text, anchors)
                    points, is_range = parse_coordinate_points(text)
                    for numeric_id in maps:
                        if numeric_id not in dimensions:
                            dimensions.update(load_dimensions(game_dir, {numeric_id}))
                    if points and maps and game_dir is not None:
                        maps = [
                            numeric_id
                            for numeric_id in maps
                            if dimensions.get(numeric_id) is not None
                            and all(
                                east < dimensions[numeric_id][0]
                                and south < dimensions[numeric_id][1]
                                for east, south in points
                            )
                        ]
                        if not maps:
                            stats["out_of_bounds_downgraded"] += 1
                    nearby = "附近" in text
                    source_id = existing["items"][0]["source_id"]
                    for item in existing["items"]:
                        if item["id"] == item_id:
                            source_id = item["source_id"]
                            break
                    else:
                        # Extra items repeat the source id by skill.
                        source_id = item_ids_source(skill)

                    if points and maps:
                        precision = "nearby" if nearby else "exact"
                        for numeric_map in maps:
                            for east, south in points:
                                key = (item_id, map_id(numeric_map), east, south, precision)
                                if key in existing_keys:
                                    continue
                                location_id = slug(
                                    f"{item_id}|{numeric_map}|{east}|{south}|{text}",
                                    "wiki",
                                    used_ids,
                                )
                                generated.append(
                                    {
                                        "id": location_id,
                                        "item_id": item_id,
                                        "map_id": map_id(numeric_map),
                                        "place": text,
                                        "east": east,
                                        "south": south,
                                        "precision": precision,
                                        "note": "",
                                        "source_id": source_id,
                                    }
                                )
                                stats["resolved_pins"] += 1
                                stats["items_with_pins"].add(item_id)
                    elif maps:
                        numeric_map = maps[0]
                        location_id = slug(
                            f"{item_id}|{numeric_map}|{text}",
                            "wiki-area",
                            used_ids,
                        )
                        generated.append(
                            {
                                "id": location_id,
                                "item_id": item_id,
                                "map_id": map_id(numeric_map),
                                "place": text,
                                "east": None,
                                "south": None,
                                "precision": "area",
                                "note": "",
                                "source_id": source_id,
                            }
                        )
                        stats["resolved_areas"] += 1
                    else:
                        location_id = slug(
                            f"{item_id}|reference|{text}",
                            "wiki-reference",
                            used_ids,
                        )
                        generated.append(
                            {
                                "id": location_id,
                                "item_id": item_id,
                                "map_id": REFERENCE_MAP,
                                "place": text,
                                "east": None,
                                "south": None,
                                "precision": "area",
                                "note": "地图目录尚未绑定此地点，保留 Wiki 原文供查阅。",
                                "source_id": source_id,
                            }
                        )
                        stats["reference_only"] += 1
                        if len(stats["unresolved_examples"]) < 40:
                            stats["unresolved_examples"].append((skill, item_name, text))

    maps = [
        {
            "id": map_id(numeric_id),
            "name": name,
            "aliases": aliases,
            "category": category,
            "region": region,
            "bindings": [
                {
                    "profile": PROFILE,
                    "relative_path": f"map\\0\\{numeric_id}.dat",
                }
            ],
        }
        for numeric_id, (name, aliases, category, region) in sorted(EXTRA_MAPS.items())
    ]
    for value in ("items_with_locations", "items_with_pins"):
        stats[value] = len(stats[value])
    return generated, maps, stats


def item_ids_source(skill: str) -> str:
    return {
        "mining": "bluecg-wiki-mining",
        "hunting": "bluecg-wiki-hunting",
        "logging": "bluecg-wiki-logging",
        "cutting": "bluecg-wiki-cutting",
    }[skill]


def main() -> None:
    root = Path(__file__).resolve().parents[1]
    parser = argparse.ArgumentParser()
    parser.add_argument("--html-dir", type=Path)
    parser.add_argument("--data-dir", type=Path, default=root / "crates/cg-guide/data")
    parser.add_argument("--game-dir", type=Path, default=os.environ.get("CGSTAIRFINDER_CGDIR"))
    parser.add_argument("--stats", action="store_true")
    args = parser.parse_args()

    locations, maps, stats = build(args.html_dir, args.data_dir, args.game_dir)
    (args.data_dir / "gathering_locations_wiki.json").write_text(
        json.dumps({"locations": locations}, ensure_ascii=False, indent=2) + "\n",
        encoding="utf-8",
    )
    (args.data_dir / "bluecg_wiki_maps.json").write_text(
        json.dumps({"maps": maps}, ensure_ascii=False, indent=2) + "\n",
        encoding="utf-8",
    )
    if args.stats:
        print(json.dumps(stats, ensure_ascii=False, indent=2))


if __name__ == "__main__":
    main()
