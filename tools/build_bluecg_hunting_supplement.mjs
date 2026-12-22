#!/usr/bin/env node
// Build the checked-in supplement reviewed from BlueCG Wiki's hunting survey:
// https://wiki.biligame.com/bluecg/狩猎调查
//
// The reviewed ODT guides remain the primary source.  This supplement adds
// task items and coordinates present on the Wiki but missing from those guides.

import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const OUTPUT = path.join(ROOT, "crates", "cg-guide", "data", "bluecg_hunting.json");
const SOURCE_ID = "bluecg-wiki-hunting";
const SOURCE_URL = "https://wiki.biligame.com/bluecg/%E7%8B%A9%E7%8C%8E%E8%B0%83%E6%9F%A5";

const item = (id, name, level, color, order) => ({
  id: `hunting:${id}`,
  name,
  skill: "hunting",
  level,
  level_label: String(level),
  order,
  color,
  source_id: SOURCE_ID,
});

let locationOrder = 0;
const location = (
  itemId,
  map,
  place,
  east,
  south,
  precision = "exact",
  note = "",
) => ({
  id: east === null
    ? `hunting:${itemId}:bili:${map}:area:${++locationOrder}`
    : `hunting:${itemId}:bili:${map}:${east}:${south}:${++locationOrder}`,
  item_id: `hunting:${itemId}`,
  map_id: `bluecg:map/0/${map}.dat`,
  place,
  east,
  south,
  precision,
  note,
  source_id: SOURCE_ID,
});

const items = [
  item("soybean", "大豆", 1, [186, 168, 92], 101),

  // Other hunting supplies / task items from the Wiki's second table.
  item("bat", "蝙蝠", 1, [126, 104, 162], 102),
  item("peach-striped-snake", "桃連蛇", 2, [214, 112, 142], 103),
  item("peach-mite", "桃茂", 2, [226, 136, 154], 104),
  item("peach-crest", "桃冠", 2, [236, 162, 174], 105),
  item("black-bream", "石鯛魚", 2, [104, 144, 164], 106),
  item("horse-mackerel", "竹筴魚", 4, [74, 148, 148], 107),
  item("moss-lizard", "摩斯蜥蜴", 4, [112, 150, 96], 108),
  item("devil-fish", "惡魔魚", 4, [109, 112, 158], 109),
  item("well-frog", "井底蛙", 4, [72, 146, 126], 110),
  item("sesame-doll", "芝麻娃娃", 5, [192, 158, 108], 111),
  item("love-apple", "戀愛蘋果", 5, [216, 88, 94], 112),
  item("giant-black-shrimp", "大黑蝦", 5, [96, 100, 112], 113),
  item("salmon", "鮭魚", 5, [230, 126, 94], 114),
  item("wyrm", "土龍", 10, [168, 126, 74], 115),
];

const locations = [
  // Cooking ingredients whose additional Wiki coordinates were absent from ODT.
  location("egg", 15203, "海賊之島(80,38)", 80, 38),
  location("egg", 33000, "坎那貝拉村外西北角落(621,270)", 621, 270),
  location("flour", 15203, "海賊之島(36,53)", 36, 53),
  location(
    "deer-hide",
    100,
    "芙蕾雅伊爾村域(616,236)",
    616,
    236,
    "exact",
    "需使用狩獵體驗，否則會獵到雞蛋，並混有傳說的鹿皮",
  ),
  location("green-onion", 59503, "布拉基姆高地(56,189)", 56, 189),
  location("green-onion", 59504, "布拉基姆高地(56,189)", 56, 189),
  location("milk", 43000, "庫魯克斯島魯米那斯村域(275,882)", 275, 882),
  location("soybean", 59510, "法蘭城遺跡(111,54)", 111, 54),
  location("salt", 15203, "海賊之島(36,20)", 36, 20),
  location("pepper-spice", 59503, "布拉基姆高地(151,264)", 151, 264),
  location("pepper-spice", 59504, "布拉基姆高地(151,264)", 151, 264),
  location("pepper-spice", 43000, "庫魯克斯島米諾基亞村東門外(546,857)", 546, 857),
  location("rice-grain", 400, "傑諾瓦村東門出去不過橋(286,512)", 286, 512),
  location("premium-butter", 43000, "庫魯克斯島過橋往魯米村路上(467,669)", 467, 669),
  location("chili", 400, "莎蓮娜島傑諾瓦域東邊(309,446)", 309, 446),
  location("crab", 400, "莎蓮娜島傑諾瓦域東邊過橋(361,481)", 361, 481),
  location("marble-beef", 43000, "庫魯克斯島米諾基亞村東門外(491,873)", 491, 873),
  location("marble-beef", 400, "蒂娜村北門出去(554,271)", 554, 271),
  location(
    "onion-special",
    43000,
    "庫魯克斯島 米諾基亞鎮南方 (479,862 ~ 484,868)",
    null,
    null,
    "area",
  ),

  // Wiki table "其他狩猎道具" (task items).  Fox is already curated as exact
  // (65,21) on map 15568 from the player's in-game verification.
  location(
    "bat",
    1152,
    "法蘭城畢夫魯家(206,37)的廚房",
    null,
    null,
    "area",
    "用途：變身卡製作配方",
  ),
  location("peach-striped-snake", 45001, "世外桃源2(27,30)", 27, 30, "exact", "用途：做壞事的仙人"),
  location("peach-mite", 45002, "世外桃源3(27,30)", 27, 30, "exact", "用途：做壞事的仙人"),
  location("peach-crest", 45003, "世外桃源4(27,30)", 27, 30, "exact", "用途：做壞事的仙人"),
  location("black-bream", 33000, "坎那貝拉村域(674,387)", 674, 387, "exact", "用途：航班開通、火鍋"),
  location(
    "horse-mackerel",
    100,
    "伊爾村西邊的兩個海灘之間(608,308)",
    608,
    308,
    "exact",
    "混合蕃茄\n用途：航班開通、火鍋",
  ),
  location(
    "horse-mackerel",
    100,
    "芙蕾雅(514,196)",
    514,
    196,
    "exact",
    "混合蕃茄、鹿皮\n用途：航班開通、火鍋",
  ),
  location(
    "horse-mackerel",
    100,
    "亞留特村北西海岸(547,14)",
    547,
    14,
    "exact",
    "用途：航班開通、火鍋",
  ),
  location(
    "horse-mackerel",
    100,
    "亞留特村東邊海岸(683,76)",
    683,
    76,
    "exact",
    "用途：航班開通、火鍋",
  ),
  location(
    "horse-mackerel",
    100,
    "芙蕾雅亞留特域(644,61)",
    644,
    61,
    "exact",
    "用途：航班開通、火鍋",
  ),
  location(
    "moss-lizard",
    300,
    "索奇亞(528,326)",
    528,
    326,
    "exact",
    "需鑑定，混合腐爛的樹枝\n用途：魔族改造計畫",
  ),
  location(
    "devil-fish",
    300,
    "索奇亞島(282,404)",
    282,
    404,
    "exact",
    "需鑑定，混合腐爛的樹枝\n用途：日常任務、魔族改造計畫",
  ),
  location(
    "well-frog",
    13001,
    "洪恩大風穴(135,5)",
    135,
    5,
    "exact",
    "需鑑定，混合腐爛的樹枝\n用途：魔族改造計畫",
  ),
  location(
    "sesame-doll",
    59502,
    "梅布爾隘地(198,128)",
    198,
    128,
    "exact",
    "芝麻娃娃：白菜＝4：1600\n用途：愛慕的巧克力、家族設立",
  ),
  location(
    "love-apple",
    400,
    "莎蓮娜島傑諾瓦(267,558)附近",
    267,
    558,
    "nearby",
    "用途：愛慕的巧克力、月亮俱樂部飾品製作配方、藥劑配方",
  ),
  location(
    "giant-black-shrimp",
    59500,
    "蓋雷布倫森林(170,150)",
    170,
    150,
    "exact",
    "混合神聖米\n用途：控窯樂",
  ),
  location(
    "salmon",
    59502,
    "梅布爾隘地(173,134)",
    173,
    134,
    "exact",
    "混合雞蛋、雞肉\n用途：飄風之蘭、古代冰室",
  ),
  location("wyrm", 100, "芙蕾雅島全域", null, null, "area", "用途：寶石精煉"),
];

const output = {
  schema_version: 1,
  sources: [
    {
      id: SOURCE_ID,
      title: "水藍魔力 WIKI · 狩獵調查",
      url: SOURCE_URL,
      retrieved_at: "2026-12-22",
      attribution: "採集資料主要來源之一：狩獵材料、任務道具與座標；補齊 ODT 底包未收錄的內容，地圖綁定依 BlueCG 用戶端與 GMSV MapTransName.txt 核對。",
    },
  ],
  items,
  locations,
};

fs.writeFileSync(OUTPUT, `${JSON.stringify(output, null, 2)}\n`, "utf8");
console.log(JSON.stringify({ output: path.relative(ROOT, OUTPUT), items: items.length, locations: locations.length }, null, 2));
