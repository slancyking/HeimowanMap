#!/usr/bin/env node
// Build the reviewed mining/logging/textile supplement from four BlueCG Wiki pages.
// Existing reviewed ODT rows stay primary; only missing items and distinct
// coordinates are emitted.  Coordinates within two cells of an existing point
// are treated as the same reviewed spot and are not duplicated.

import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const OUTPUT = path.join(ROOT, "crates", "cg-guide", "data", "bluecg_wiki_gathering.json");
const RETRIEVED = "2026-12-22";
const WIKI = "https://wiki.biligame.com/bluecg/";

const sources = [
  ["bluecg-wiki-mining", "水藍魔力 WIKI · 採礦調查", "采矿调查"],
  ["bluecg-wiki-wood", "水藍魔力 WIKI · 伐木調查（木材）", "伐木调查-木材"],
  ["bluecg-wiki-flowers", "水藍魔力 WIKI · 伐木調查（花草）", "伐木调查-花草"],
  ["bluecg-wiki-textile", "水藍魔力 WIKI · 紡織調查", "纺织调查"],
].map(([id, title, page]) => ({
  id,
  title,
  url: WIKI + encodeURIComponent(page),
  retrieved_at: RETRIEVED,
  attribution: "作為兩大主要來源之外的增量補充，補齊 ODT 指南未收錄或另行收錄的座標；地圖綁定依 BlueCG 用戶端與 GMSV MapTransName.txt 核對。",
}));

const items = [
  {
    id: "mining:blue-dragon-scale",
    name: "藍龍之鱗",
    skill: "mining",
    level: 8,
    level_label: "8",
    order: 116,
    color: [86, 142, 196],
    source_id: "bluecg-wiki-mining",
  },
];

let locationOrder = 0;
const location = (
  source,
  itemId,
  map,
  place,
  east,
  south,
  precision = "exact",
  note = "",
) => ({
  id: east === null
    ? `${itemId}:bili-${source}:${map}:area:${++locationOrder}`
    : `${itemId}:bili-${source}:${map}:${east}:${south}:${++locationOrder}`,
  item_id: itemId,
  map_id: `bluecg:map/0/${map}.dat`,
  place,
  east,
  south,
  precision,
  note,
  source_id: `bluecg-wiki-${source}`,
});

const locations = [
  // 採礦調查：以明確的新座標、全域與技術上可定位的礦點為準。
  location("mining", "mining:copper", 11014, "國營第24坑道 地下1～2樓", null, null, "area"),
  location("mining", "mining:copper", 11023, "謝歐爾洞窟", null, null, "area"),
  location("mining", "mining:copper", 15103, "海賊的礦山", null, null, "area"),

  location("mining", "mining:iron", 11000, "維諾亞洞窟（法蘭城側）樓梯(20,14)附近", 20, 14, "nearby"),
  location("mining", "mining:iron", 11004, "哈巴魯東邊洞窟 地下2樓(48,10)", 48, 10),
  location("mining", "mining:iron", 59503, "布拉基姆高地(72,183)", 72, 183),
  location("mining", "mining:iron", 59504, "布拉基姆高地(72,183)", 72, 183),
  location("mining", "mining:iron", 11014, "國營第24坑道 地下2樓全域", null, null, "area", "混合銅"),
  location("mining", "mining:iron", 46014, "伊利斯礦山（米諾基亞村側）入口附近", null, null, "area"),

  location("mining", "mining:silver", 11004, "哈巴魯東邊洞窟 地下2樓(47,10)", 47, 10),

  location("mining", "mining:pure-silver", 11022, "維諾亞洞窟的小路(50,53)", 50, 53),
  location("mining", "mining:pure-silver", 11003, "哈巴魯東邊洞窟 地下1樓(17,6)（亞留特村側）", 17, 6),
  location("mining", "mining:pure-silver", 59698, "崩壞的入口地下2樓全域", null, null, "area"),

  location("mining", "mining:gold", 11022, "維諾亞洞窟的小路(20,37)", 20, 37),
  location("mining", "mining:gold", 11003, "哈巴魯東邊洞窟 地下1樓(42,10)（亞留特村側）", 42, 10),
  location("mining", "mining:gold", 46014, "伊利斯礦山(28,72)（米諾基亞村側）", 28, 72),
  location("mining", "mining:gold", 15002, "莎蓮娜海底洞窟 進去樓梯附近（聖村側）", null, null, "area"),

  location("mining", "mining:platinum", 11000, "維諾亞洞窟 地下1樓（法蘭城側）(8,69)", 8, 69, "exact", "任意鑰匙傳送點"),
  location("mining", "mining:platinum", 59503, "布拉基姆高地右側(265,274)", 265, 274),
  location("mining", "mining:platinum", 59504, "布拉基姆高地右側(265,274)", 265, 274),
  location("mining", "mining:platinum", 46014, "伊利斯礦山 入口 大坑道", null, null, "area", "座標未知"),

  location("mining", "mining:mythril", 15003, "索奇亞海底洞窟 地下2樓(22,16)", 22, 16),
  location("mining", "mining:mythril", 15003, "索奇亞海底洞窟 地下2樓(21,16)", 21, 16, "exact", "混合白金與幻之鋼，比例約4：3"),
  location("mining", "mining:mythril", 4404, "青龍的洞窟 地下1～2樓", null, null, "area"),
  location("mining", "mining:mythril", 4405, "青龍的洞窟 地下1～2樓", null, null, "area"),
  location("mining", "mining:mythril", 59503, "布拉基姆高地 橋前(189,130)", 189, 130, "exact", "混合幻之銀"),
  location("mining", "mining:mythril", 59504, "布拉基姆高地 橋前(189,130)", 189, 130, "exact", "混合幻之銀"),

  location("mining", "mining:mithril", 14000, "莎蓮娜西邊洞窟 地下1樓(28,14)", 28, 14),
  location("mining", "mining:mithril", 4404, "青龍的洞窟 地下1樓(60,47)", 60, 47),
  location("mining", "mining:mithril", 59503, "布拉基姆高地 橋前(189,130)", 189, 130, "exact", "混合幻之鋼"),
  location("mining", "mining:mithril", 59504, "布拉基姆高地 橋前(189,130)", 189, 130, "exact", "混合幻之鋼"),

  location("mining", "mining:damascus-ore", 46015, "伊利斯礦山 地下1樓(78,35)（米諾基亞村側）", 78, 35),
  location("mining", "mining:damascus-ore", 46014, "伊利斯礦山 入口 大坑道(145,135)", 145, 135, "exact", "混合克林姆礦"),

  location("mining", "mining:leconium", 14000, "莎蓮娜西邊洞窟 地下1樓(21,27)（阿巴尼斯村側）", 21, 27),

  location("mining", "mining:serhatium", 46014, "伊利斯礦山 入口 大坑道(136,78)", 136, 78),
  location("mining", "mining:serhatium", 46014, "伊利斯礦山 入口 大坑道(80,138)", 80, 138),

  location("mining", "mining:crimson-ore", 34002, "南恰拉山第二通道(17,4)（路霸側）", 17, 4),

  location(
    "mining",
    "mining:blue-dragon-scale",
    4409,
    "青龍之巢(63,36)",
    63,
    36,
    "exact",
    "用途：生產晉升任務III：魔法大學的測驗\n用途：彩葉原之戀",
  ),

  // 伐木調查（木材）
  location("wood", "logging:yellow-moon", 100, "芙蕾雅島亞留特村東門外(625,133)", 625, 133),
  location("wood", "logging:yellow-moon", 33000, "米內葛爾島坎那貝拉村域(604,423)", 604, 423),
  location("wood", "logging:hemlock", 33000, "米內葛爾島坎那貝拉村域(478,244)", 478, 244),
  location("wood", "logging:pipa", 100, "芙蕾雅島維諾亞村外(356,417)", 356, 417),
  location("wood", "logging:red-pine", 100, "芙蕾雅島維諾亞村外(400,550)", 400, 550),
  location("wood", "logging:cedar", 400, "莎蓮娜島貝茲雷姆神殿(133,334)", 133, 334, "exact", "混合幻想花"),
  location("wood", "logging:cedar", 43000, "庫魯克斯島哥拉爾鎮域(433,698)", 433, 698),
  location("wood", "logging:single-wood", 43000, "庫魯克斯島哥拉爾鎮域(501,443)", 501, 443),
  location("wood", "logging:ash", 400, "莎蓮娜島阿巴尼斯村域(128,159)", 128, 159),
  location("wood", "logging:ash", 402, "莎蓮娜島阿巴尼斯村域(128,159)", 128, 159),

  // 伐木調查（花草）
  location("flowers", "logging:lemongrass", 100, "芙蕾雅島亞留特村域(632,169)", 632, 169),
  location("flowers", "logging:lemongrass", 59503, "布拉基姆高地(226,326)", 226, 326),
  location("flowers", "logging:lemongrass", 59504, "布拉基姆高地(226,326)", 226, 326),
  location("flowers", "logging:butterfly-flower", 59503, "布拉基姆高地(185,294)", 185, 294),
  location("flowers", "logging:butterfly-flower", 59504, "布拉基姆高地(185,294)", 185, 294),
  location("flowers", "logging:anchor-pear", 100, "芙蕾雅島北方花園(510,130)", 510, 130),
  location("flowers", "logging:anchor-pear", 43000, "庫魯克斯島米諾基亞村域(601,705)", 601, 705),
  location("flowers", "logging:peachwood", 100, "芙蕾雅島北方花園(522,126)", 522, 126),
  location("flowers", "logging:peachwood", 100, "芙蕾雅島亞留特村域(629,173)", 629, 173),
  location("flowers", "logging:saffron", 100, "芙蕾雅島北方花園(503,132)", 503, 132),
  location("flowers", "logging:saffron", 43000, "庫魯克斯島哥拉爾鎮域(378,385)", 378, 385),
  location("flowers", "logging:saffron", 59505, "光之路(240,90)", 240, 90),
  location("flowers", "logging:thyme", 400, "莎蓮娜島傑諾瓦村域南方花園(173,505)", 173, 505),
  location("flowers", "logging:thyme", 59503, "布拉基姆高地(150,268)", 150, 268),
  location("flowers", "logging:thyme", 59504, "布拉基姆高地(150,268)", 150, 268),
  location("flowers", "logging:thyme", 43000, "庫魯克斯島哥拉爾鎮域(474,409)", 474, 409),
  location("flowers", "logging:dianthus", 43000, "庫魯克斯島哥拉爾鎮域(445,569)", 445, 569),
  location("flowers", "logging:vanilla", 33000, "米內葛爾島坎那貝拉村域(476,241)", 476, 241),
  location("flowers", "logging:fennel", 400, "莎蓮娜島傑諾瓦村域東門外過橋(283,371)", 283, 371),
  location("flowers", "logging:horse-chestnut", 400, "莎蓮娜島蒂娜村南門外(576,328)", 576, 328),
  location("flowers", "logging:horse-chestnut", 59505, "光之路(125,189)", 125, 189),
  location("flowers", "logging:fantasy-flower", 400, "莎蓮娜島蒂娜村域(667,320)", 667, 320),
  location("flowers", "logging:fantasy-flower", 400, "莎蓮娜島貝茲雷姆神殿(133,334)", 133, 334, "exact", "混合杉"),
  location("flowers", "logging:fantasy-flower", 33000, "米內葛爾島坎那貝拉村域(623,408)", 623, 408),
  location("flowers", "logging:mandrake", 33000, "米內葛爾島中部過路霸(382,330)", 382, 330),
  location("flowers", "logging:mandrake", 43000, "庫魯克斯島米諾基亞村域(607,764)", 607, 764),

  // 紡織調查
  location("textile", "cutting:wool", 30001, "德威特島(147,348)", 147, 348),
  location("textile", "cutting:yarn", 30001, "德威特島(292,574)摩頓村門口", 292, 574),
];

const output = {
  schema_version: 1,
  sources,
  items,
  locations,
};

fs.writeFileSync(OUTPUT, `${JSON.stringify(output, null, 2)}\n`, "utf8");
console.log(JSON.stringify({ output: path.relative(ROOT, OUTPUT), items: items.length, locations: locations.length }, null, 2));
