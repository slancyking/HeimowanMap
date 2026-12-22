#!/usr/bin/env node
// Build crates/cg-guide/data/gathering.json from the reviewed ODT gathering guides.
//
// The guides are ZIP containers holding an ODF XML document.  Keeping this small
// reader in-tree makes the import reproducible without a Python/OpenDocument
// installation.  Only table text is used; presentation is intentionally ignored.

import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import zlib from "node:zlib";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const DEFAULT_SOURCE = "D:\\blueCG\\牛逼地图\\采集资料";
const OUTPUT = path.join(ROOT, "crates", "cg-guide", "data", "gathering.json");
const IMPORTED_AT = "2026-12-22";
const MAP_PREFIX = "bluecg:map/0/";
const REFERENCE_MAP = "reference:gathering-guide";
const PRIMARY_SOURCE_URL =
  "https://www.bluecg.net/forum.php?mod=viewthread&tid=238653&extra=page%3D2";

const DOCUMENTS = [
  { file: "挖矿.odt", source: "guide-mining", skill: "mining", title: "採集指南 · 挖礦" },
  { file: "花草.odt", source: "guide-flowers", skill: "logging", title: "採集指南 · 花草" },
  { file: "木头.odt", source: "guide-wood", skill: "logging", title: "採集指南 · 木頭" },
  { file: "狩猎.odt", source: "guide-hunting", skill: "hunting", title: "採集指南 · 狩獵" },
  { file: "剪取.odt", source: "guide-cutting", skill: "cutting", title: "採集指南 · 剪取" },
];

// Corrections verified in game after the first import.  Keys are the source
// document id plus the ODT table row number so corrections stay attached to
// the reviewed row if neighboring data is edited.
const REVIEWED_ROW_CORRECTIONS = {
  // The original row attached the volcano/coast description to this range,
  // but the character is on Kulus Island itself.
  "guide-hunting:r091": { place: "庫魯克斯島 (740,555 ~ 750,565)" },
  // The first coordinate in the original route sentence was a starting point;
  // the actual Magic University gathering cell was verified as (88, 76).
  "guide-hunting:r076": { place: "魔法大學(88,76)" },
  // The detailed guides name local districts/landmarks.  In the map view the
  // continent/island is the location, while the original advice stays in note.
  "guide-flowers:r034": { place: "庫魯克斯島 (307,875 ~ 310,880)" },
  "guide-flowers:r036": { place: "庫魯克斯島 (582,498 ~ 588,503)" },
  "guide-flowers:r037": { place: "庫魯克斯島 (660,571 ~ 670,576)" },
  "guide-hunting:r035": { place: "德威特島(414-428.88~94)" },
  "guide-hunting:r088": { place: "索奇亞 (508,228 ~ 515,235)" },
  "guide-hunting:r089": { place: "索奇亞 (578,420 ~ 583,425)" },
};

// Numeric ranges are converted to their lower-middle integer cell.  These
// centers were checked against the complete BlueCG map layers with cg-map's
// GraphicInfo collision classification; only Walkable cells are listed.
const VERIFIED_WALKABLE_RANGE_CENTERS = new Set([
  "guide-flowers:r034", // fantasy flower: Kulus (307,875)..(310,880) -> (308,877)
  "guide-flowers:r036", // mandrake: Kulus (582,498)..(588,503) -> (585,500)
  "guide-flowers:r037", // mandrake: Kulus (660,571)..(670,576) -> (665,573)
  "guide-wood:r013", // hemlock: DeWitt (431,107)..(435,112) -> (433,109)
  "guide-hunting:r035", // bamboo: DeWitt (414,88)..(428,94) -> (421,91)
  "guide-hunting:r088", // parchment: Solqia (508,228)..(515,235) -> (511,231)
  "guide-hunting:r089", // parchment: Solqia (578,420)..(583,425) -> (580,422)
  "guide-hunting:r091", // onion: Kulus (740,555)..(750,565) -> (745,560)
]);

// User-confirmed in-game point that overrides automatic range handling.
const REVIEWED_POINT_OVERRIDES = {
  "guide-mining:r050": { east: 145, south: 135 }, // crimson ore
};

// Stable item ids are shared with releases that bundled the earlier pack, so
// personal gathering markers and icon overrides keep naming the same items.
const ITEM_DEFINITIONS = {
  "mining|銅": ["mining:copper", [190, 110, 62]],
  "mining|星之砂": ["mining:star-sand", [214, 197, 132]],
  "mining|鐵": ["mining:iron", [96, 119, 142]],
  "mining|銀": ["mining:silver", [184, 196, 204]],
  "mining|鋁": ["mining:aluminum", [161, 182, 200]],
  "mining|光之粉末": ["mining:light-powder", [235, 220, 156]],
  "mining|純銀": ["mining:pure-silver", [218, 226, 231]],
  "mining|金": ["mining:gold", [226, 178, 52]],
  "mining|鈦礦石": ["mining:titanium", [132, 154, 164]],
  "mining|白金": ["mining:platinum", [205, 222, 227]],
  "mining|幻之鋼": ["mining:mythril", [150, 164, 210]],
  "mining|幻之銀": ["mining:mithril", [174, 190, 218]],
  "mining|達馬斯礦": ["mining:damascus-ore", [117, 137, 158]],
  "mining|永久冰石": ["mining:eternal-ice-stone", [128, 196, 224]],
  "mining|勒格耐席鉧": ["mining:leconium", [154, 122, 158]],
  "mining|謝爾哈特礦": ["mining:serhatium", [118, 150, 166]],
  "mining|奧利哈鋼": ["mining:orichalcum", [205, 156, 112]],
  "mining|喜馬拉斯礦": ["mining:himalas-ore", [146, 176, 190]],
  "mining|克林姆礦": ["mining:crimson-ore", [194, 93, 88]],

  "hunting|蕃茄": ["hunting:tomato", [224, 74, 70]],
  "hunting|雞蛋": ["hunting:egg", [233, 214, 164]],
  "hunting|小麥粉": ["hunting:flour", [220, 190, 126]],
  "hunting|神聖米": ["hunting:rice", [205, 187, 115]],
  "hunting|鹿皮": ["hunting:deer-hide", [172, 120, 73]],
  "hunting|蔥": ["hunting:green-onion", [92, 158, 87]],
  "hunting|牛奶": ["hunting:milk", [224, 229, 224]],
  "hunting|青椒": ["hunting:pepper", [76, 150, 83]],
  "hunting|鹽": ["hunting:salt", [205, 211, 214]],
  "hunting|醬油": ["hunting:soy-sauce", [118, 82, 62]],
  "hunting|白菜": ["hunting:cabbage", [124, 170, 104]],
  "hunting|芹菜": ["hunting:celery", [145, 178, 104]],
  "hunting|雞肉": ["hunting:chicken", [214, 154, 130]],
  "hunting|竹筍": ["hunting:bamboo-shoot", [178, 158, 108]],
  "hunting|海苔": ["hunting:seaweed", [68, 128, 112]],
  "hunting|狐皮": ["hunting:fox-pelt", [204, 132, 72]],
  "hunting|牛肉": ["hunting:beef", [190, 94, 88]],
  "hunting|星鰻": ["hunting:conger-eel", [180, 158, 136]],
  "hunting|生薑": ["hunting:ginger", [202, 176, 112]],
  "hunting|胡椒": ["hunting:pepper-spice", [150, 126, 102]],
  "hunting|馬鈴薯": ["hunting:potato", [196, 170, 118]],
  "hunting|豬肉": ["hunting:pork", [224, 154, 152]],
  "hunting|砂糖": ["hunting:sugar", [226, 214, 190]],
  "hunting|米": ["hunting:rice-grain", [218, 202, 154]],
  "hunting|高級奶油": ["hunting:premium-butter", [236, 206, 132]],
  "hunting|辣椒": ["hunting:chili", [214, 82, 66]],
  "hunting|咖哩塊": ["hunting:curry-roux", [190, 132, 62]],
  "hunting|螃蟹": ["hunting:crab", [214, 108, 86]],
  "hunting|霜降牛肉": ["hunting:marble-beef", [204, 126, 132]],
  "hunting|阿巴尼斯哈蜜瓜": ["hunting:abanis-melon", [212, 172, 112]],
  "hunting|濕地毒蛇": ["hunting:wetland-viper", [112, 154, 104]],
  "hunting|伊勢蝦": ["hunting:spiny-lobster", [218, 104, 84]],
  "hunting|海膽": ["hunting:sea-urchin", [164, 112, 136]],
  "hunting|魚翅": ["hunting:shark-fin", [176, 186, 190]],
  "hunting|鱉": ["hunting:softshell-turtle", [122, 148, 122]],
  "hunting|皮紙": ["hunting:parchment", [204, 178, 134]],
  "hunting|洋蔥": ["hunting:onion-special", [182, 132, 152]],

  "logging|蘋果薄荷": ["logging:apple-mint", [110, 171, 104]],
  "logging|檸檬草": ["logging:lemongrass", [174, 188, 80]],
  "logging|蝴蝶花": ["logging:butterfly-flower", [198, 133, 160]],
  "logging|果梨": ["logging:anchor-pear", [193, 166, 91]],
  "logging|桃木": ["logging:peachwood", [197, 123, 101]],
  "logging|番紅花": ["logging:saffron", [224, 150, 82]],
  "logging|百里香": ["logging:thyme", [122, 166, 128]],
  "logging|瞿麥": ["logging:dianthus", [206, 138, 176]],
  "logging|香草": ["logging:vanilla", [132, 164, 112]],
  "logging|魔法紅蘿蔔": ["logging:magic-carrot", [226, 132, 88]],
  "logging|茴香": ["logging:fennel", [146, 180, 108]],
  "logging|七葉樹": ["logging:horse-chestnut", [148, 124, 82]],
  "logging|幻想花": ["logging:fantasy-flower", [188, 134, 204]],
  "logging|曼德拉草": ["logging:mandrake", [126, 148, 94]],
  "logging|印度輕木": ["logging:lightwood", [167, 134, 91]],
  "logging|樅": ["logging:fir", [111, 124, 83]],
  "logging|黃月木": ["logging:yellow-moon", [191, 153, 71]],
  "logging|茱萸木": ["logging:cornel", [157, 105, 74]],
  "logging|鐵杉": ["logging:hemlock", [123, 105, 84]],
  "logging|琵琶木": ["logging:pipa", [137, 103, 78]],
  "logging|赤松": ["logging:red-pine", [184, 112, 82]],
  "logging|朴": ["logging:elm", [143, 126, 92]],
  "logging|杉": ["logging:cedar", [108, 140, 112]],
  "logging|單木": ["logging:single-wood", [154, 128, 94]],
  "logging|絲柏": ["logging:cypress", [104, 134, 112]],
  "logging|梣": ["logging:ash", [166, 142, 104]],

  "cutting|麻": ["cutting:hemp", [181, 165, 112]],
  "cutting|木棉": ["cutting:kapok", [219, 208, 170]],
  "cutting|羊毛": ["cutting:wool", [222, 218, 205]],
  "cutting|棉花": ["cutting:cotton", [232, 229, 216]],
  "cutting|紗": ["cutting:yarn", [203, 201, 186]],
  "cutting|蠶絲": ["cutting:silk", [228, 206, 142]],
  "cutting|莎蓮娜紗": ["cutting:satin-silk", [163, 147, 196]],
  "cutting|傑諾瓦紗": ["cutting:genova-silk", [126, 135, 191]],
  "cutting|阿巴尼斯棉": ["cutting:abanis-cotton", [214, 206, 168]],
  "cutting|芎麻": ["cutting:ramie", [196, 186, 154]],
  "cutting|開米士羊毛": ["cutting:camel-wool", [206, 190, 158]],
};

// Common spellings that differ from the reviewed guide text.  These are kept
// separate from the display name so the guide wording and source provenance
// stay intact while search accepts both forms.
const ITEM_SEARCH_ALIASES = {
  "hunting:tomato": ["番茄"],
};

// Width/height from the fixed map headers.  A coordinate is accepted only for
// a map whose bounds contain it (the coordinate itself remains untouched).
const MAP_DIMENSIONS = {
  100: [840, 610],
  300: [800, 532],
  400: [727, 661],
  402: [570, 210],
  4400: [150, 200],
  4405: [80, 80],
  4410: [80, 80],
  4456: [60, 60],
  4457: [70, 70],
  11000: [60, 80],
  11001: [80, 100],
  11501: [40, 60],
  13001: [150, 50],
  14001: [80, 80],
  15000: [30, 50],
  15001: [50, 100],
  15006: [50, 100],
  15568: [100, 100],
  15593: [100, 30],
  30001: [700, 700],
  30002: [500, 400],
  32505: [70, 40],
  33000: [800, 600],
  34000: [50, 70],
  34013: [80, 80],
  43000: [1000, 1020],
  46014: [200, 150],
  59500: [399, 399],
  59502: [399, 399],
  59503: [399, 399],
  59504: [399, 399],
  59505: [399, 399],
  59510: [199, 199],
  59679: [399, 399],
  65200: [800, 800],
  65448: [120, 100],
};

const XML_ENTITIES = { amp: "&", lt: "<", gt: ">", quot: '"', apos: "'" };

function decodeXml(text) {
  return text.replace(/&(#x[0-9a-f]+|#\d+|amp|lt|gt|quot|apos);/gi, (whole, value) => {
    if (value[0] !== "#") return XML_ENTITIES[value.toLowerCase()] ?? whole;
    const radix = value[1].toLowerCase() === "x" ? 16 : 10;
    const digits = radix === 16 ? value.slice(2) : value.slice(1);
    return String.fromCodePoint(Number.parseInt(digits, radix));
  });
}

function readZipEntry(file, wanted) {
  const bytes = fs.readFileSync(file);
  let eocd = -1;
  for (let index = bytes.length - 22; index >= Math.max(0, bytes.length - 65_557); index -= 1) {
    if (bytes.readUInt32LE(index) === 0x06054b50) {
      eocd = index;
      break;
    }
  }
  if (eocd < 0) throw new Error(`${file}: ZIP end record missing`);
  const entries = bytes.readUInt16LE(eocd + 10);
  let cursor = bytes.readUInt32LE(eocd + 16);
  for (let entry = 0; entry < entries; entry += 1) {
    if (bytes.readUInt32LE(cursor) !== 0x02014b50) throw new Error(`${file}: bad ZIP directory`);
    const method = bytes.readUInt16LE(cursor + 10);
    const compressed = bytes.readUInt32LE(cursor + 20);
    const nameLength = bytes.readUInt16LE(cursor + 28);
    const extraLength = bytes.readUInt16LE(cursor + 30);
    const commentLength = bytes.readUInt16LE(cursor + 32);
    const localOffset = bytes.readUInt32LE(cursor + 42);
    const name = bytes.subarray(cursor + 46, cursor + 46 + nameLength).toString("utf8");
    if (name === wanted) {
      if (bytes.readUInt32LE(localOffset) !== 0x04034b50) throw new Error(`${file}: bad ZIP entry`);
      const localName = bytes.readUInt16LE(localOffset + 26);
      const localExtra = bytes.readUInt16LE(localOffset + 28);
      const start = localOffset + 30 + localName + localExtra;
      const body = bytes.subarray(start, start + compressed);
      if (method === 0) return Buffer.from(body);
      if (method === 8) return zlib.inflateRawSync(body);
      throw new Error(`${file}: unsupported ZIP compression ${method}`);
    }
    cursor += 46 + nameLength + extraLength + commentLength;
  }
  throw new Error(`${file}: ${wanted} missing`);
}

function attributes(source) {
  const result = {};
  for (const match of source.matchAll(/([\w:-]+)\s*=\s*(?:"([^"]*)"|'([^']*)')/g)) {
    result[match[1]] = decodeXml(match[2] ?? match[3] ?? "");
  }
  return result;
}

function tidyText(text) {
  return text
    .replace(/\r\n?/g, "\n")
    .replace(/[\u00a0\t ]+/g, " ")
    .split("\n")
    .map((line) => line.trim())
    .filter(Boolean)
    .join("\n")
    .replace(/\(\s+(?=\d)/g, "(")
    .replace(/(?<=\d)\s+\)/g, ")");
}

// Minimal ODF reader for the parts used by the guides: office:text, tables,
// rows, ordinary/covered cells, paragraphs, spans and explicit line breaks.
function readOdt(file) {
  const xml = readZipEntry(file, "content.xml").toString("utf8");
  const tables = [];
  const paragraphs = [];
  let table = null;
  let row = null;
  let cell = null;
  let paragraph = null;
  let inBodyText = false;
  const token = /<!\[CDATA\[[\s\S]*?\]\]>|<!--[\s\S]*?-->|<\?[\s\S]*?\?>|<[^>]+>|[^<]+/g;
  for (const part of xml.matchAll(token)) {
    const value = part[0];
    if (value.startsWith("<![CDATA[")) {
      if (paragraph) paragraph.text += value.slice(9, -3);
      continue;
    }
    if (value.startsWith("<!--") || value.startsWith("<?")) continue;
    if (!value.startsWith("<")) {
      if (paragraph) paragraph.text += decodeXml(value);
      continue;
    }
    if (value.startsWith("</")) {
      const name = value.slice(2, -1).trim();
      if (name === "office:text") inBodyText = false;
      else if (name === "text:p" || name === "text:h") {
        if (paragraph) {
          const text = tidyText(paragraph.text);
          if (cell) {
            if (text) cell.paragraphs.push(text);
          } else if (!table && text) paragraphs.push(text);
          paragraph = null;
        }
      } else if (name === "table:table-cell" || name === "table:covered-table-cell") {
        if (cell && row) {
          const repeat = Math.max(1, Number.parseInt(cell.attrs["table:number-columns-repeated"] ?? "1", 10) || 1);
          for (let index = 0; index < repeat; index += 1) row.cells.push({ ...cell });
        }
        cell = null;
      } else if (name === "table:table-row") {
        if (row && table) table.rows.push(row);
        row = null;
      } else if (name === "table:table") {
        if (table) tables.push(table);
        table = null;
      }
      continue;
    }
    const close = value.endsWith("/>");
    const inner = value.slice(1, close ? -2 : -1).trim();
    const split = inner.search(/\s/);
    const name = split < 0 ? inner : inner.slice(0, split);
    const attrs = attributes(split < 0 ? "" : inner.slice(split + 1));
    if (name === "office:text") inBodyText = true;
    else if (!inBodyText) continue;
    else if (name === "table:table") {
      if (!close) table = { name: attrs["table:name"] ?? "", rows: [] };
    } else if (name === "table:table-row") {
      if (!close) row = { cells: [], attrs };
    } else if (name === "table:table-cell" || name === "table:covered-table-cell") {
      if (close) {
        if (!row) throw new Error("table cell outside row");
        row.cells.push({ covered: name === "table:covered-table-cell", attrs, paragraphs: [] });
      } else {
        cell = { covered: name === "table:covered-table-cell", attrs, paragraphs: [] };
      }
    } else if (name === "text:p" || name === "text:h") {
      if (!close) paragraph = { text: "" };
    } else if (paragraph) {
      if (name === "text:s") {
        const count = Math.max(1, Number.parseInt(attrs["text:c"] ?? "1", 10) || 1);
        paragraph.text += " ".repeat(count);
      } else if (name === "text:tab") paragraph.text += "\t";
      else if (name === "text:line-break") paragraph.text += "\n";
    }
  }
  if (table) tables.push(table);
  if (tables.length !== 1) throw new Error(`${file}: expected one gathering table, got ${tables.length}`);
  return { table: expandVerticalSpans(tables[0]), paragraphs };
}

function expandVerticalSpans(table) {
  const rows = table.rows;
  rows.forEach((current, rowIndex) => {
    current.cells.forEach((origin, column) => {
      if (origin.covered) return;
      const span = Number.parseInt(origin.attrs["table:number-rows-spanned"] ?? "1", 10) || 1;
      for (let offset = 1; offset < span; offset += 1) {
        const target = rows[rowIndex + offset];
        if (!target) throw new Error(`row span runs past table end at row ${rowIndex + 1}`);
        target.cells[column] = {
          covered: true,
          attrs: target.cells[column]?.attrs ?? {},
          paragraphs: [...origin.paragraphs],
          inheritedFrom: rowIndex + 1,
        };
      }
    });
  });
  return {
    ...table,
    rows: rows.map((current) => ({
      ...current,
      cells: current.cells.map((entry) => ({
        ...entry,
        // A covered cell normally has no paragraphs; one reached through a
        // vertical span carries the origin note and intentionally keeps it.
        text: entry.paragraphs.join("\n"),
      })),
    })),
  };
}

function normalizeInline(text) {
  return text.replace(/[\u00a0\t ]+/g, " ").replace(/ *\n */g, "\n").trim();
}

function readGuides(directory) {
  const records = [];
  for (const document of DOCUMENTS) {
    const file = path.join(directory, document.file);
    const { table, paragraphs } = readOdt(file);
    const header = table.rows[1]?.cells.map((entry) => entry.text) ?? [];
    const levelColumn = header.indexOf("等級");
    const nameColumn = header.indexOf("物品名稱") >= 0 ? header.indexOf("物品名稱") : header.indexOf("原料名稱");
    const locationColumn = header.indexOf("位置及座標");
    const noteColumn = header.indexOf("備註");
    if ([levelColumn, nameColumn, locationColumn, noteColumn].some((column) => column < 0)) {
      throw new Error(`${file}: unrecognized table header ${JSON.stringify(header)}`);
    }
    const aliasColumns = ["舊布名稱", "新布名稱"].map((label) => header.indexOf(label)).filter((column) => column >= 0);
    let item = null;
    table.rows.slice(2).forEach((current, offset) => {
      const rowNumber = offset + 3;
      const fields = current.cells.map((entry) => entry.text);
      if (fields.every((value) => !value)) return;
      const levelLabel = normalizeInline(fields[levelColumn] ?? "");
      const name = normalizeInline(fields[nameColumn] ?? "");
      if (levelLabel || name) {
        if (!levelLabel || !name) throw new Error(`${file} row ${rowNumber}: incomplete item columns`);
        const levelMatch = /^(\d+)(.*)$/.exec(levelLabel);
        if (!levelMatch) throw new Error(`${file} row ${rowNumber}: invalid level ${levelLabel}`);
        item = {
          ...document,
          levelLabel,
          levelSuffix: levelMatch[2],
          level: Number.parseInt(levelMatch[1], 10),
          name,
          aliases: [],
          rowNumber,
          locations: [],
        };
        for (const column of aliasColumns) {
          for (const alias of normalizeInline(fields[column] ?? "").split(/[\/\n]/)) {
            const clean = normalizeInline(alias);
            if (clean && !item.aliases.includes(clean)) item.aliases.push(clean);
          }
        }
        records.push(item);
      }
      if (!item) throw new Error(`${file} row ${rowNumber}: location before first item`);
      const place = normalizeInline(fields[locationColumn] ?? "");
      const note = normalizeInline(fields[noteColumn] ?? "");
      if (!place && !note) return;
      if (!place) throw new Error(`${file} row ${rowNumber}: note without location for ${item.name}`);
      item.locations.push({ place, note, rowNumber });
    });
  }
  return records;
}

function mapCandidates(raw) {
  const text = raw.replace(/\s+/g, "");
  const has = (...words) => words.some((word) => text.includes(word));

  if (has("國營第24坑道", "国营第24坑道")) {
    if (has("地下4樓", "地下四樓")) return [11501];
    if (has("地下2樓", "地下二樓")) return [11014];
    return [11013];
  }
  if (has("黑歷史之石洞")) {
    const floor = /([1-7])樓/.exec(text)?.[1];
    return floor === "1" ? [59679] : floor === "2" ? [59680] : [];
  }
  if (has("青龍的洞窟")) return has("地下2樓") ? [4405] : [4404];
  if (has("伊利斯礦山")) return [46014];
  if (has("南恰拉山")) return has("第二", "第2") ? [34002] : [34000];
  if (has("莎蓮娜西邊洞窟", "莎蓮娜西方洞窟")) {
    if (has("地下2樓")) return [14001];
    if (has("地下1樓")) return [14000];
    return [];
  }
  if (has("莎蓮娜海洞", "莎蓮娜海底洞窟")) {
    if (has("地下2樓")) return [15001, 15006];
    if (has("地下1樓")) return [15000];
    return [];
  }
  if (has("維諾亞海底洞窟")) {
    if (has("地下2樓")) return [15593];
    return [];
  }
  if (has("維諾亞洞穴", "維諾亞洞窟")) {
    if (has("地下2樓")) return [11001];
    if (has("地下1樓")) return [11000];
    // The guide's undivided phrase describes the France-side entrance stairs.
    // The catalogue's entrance floor is map 11000; no coordinate is invented.
    if (has("法蘭城側", "法蘭側")) return [11000];
    return [];
  }
  if (has("海峽通道")) return [34013];
  // GMSV MapTransName.txt maps 15564-15567 to 風之洞窟 floors and
  // 15568_hone to 大風穴山頂.  13001 is 角笛大風穴 and 13009 is 流星山丘之頂.
  if (has("風之洞窟頂層", "大風穴山頂", "大風洞山頂", "大风穴山顶", "大风洞山顶")) {
    return [15568];
  }
  // The guide's nearby reference point is the plain outside Fire Cave on Freyja;
  // the earlier reviewed row used for the same coordinate identifies it as 100.
  if (has("炎洞")) return [100];
  if (has("芙蕾雅全域") && has("德威特島全域")) return [100, 30001];
  if (has("哈拿可半島", "哈那可半島")) return [30002];
  if (has("普雷德島")) return [65200];
  if (has("通往摩頓村的通道")) return [32505];
  if (has("德威特島", "克瑞村", "摩頓村")) return [30001];

  if (has("法蘭城遺跡")) return [59510];
  if (has("光之路")) return [59505];
  if (has("織之島")) return [65448];
  if (has("蓋雷布倫森林")) return [59500];
  if (has("梅布爾隘地", "梅布爾盆地", "梅布尔隘地", "梅布尔盆地")) return [59502];
  if (has("布拉基姆高地")) return [59503, 59504];
  if (has("魔術大學", "魔法大學", "魔术大学", "魔法大学")) {
    if (has("地底湖")) {
      if (has("地下2樓", "地下二樓")) return [4457];
      if (has("地下1樓", "地下一樓")) return [4456];
      return [];
    }
    return [4400];
  }
  if (has("庫魯克斯", "哥拉爾", "米諾基亞", "魯米那斯", "雷克塔爾", "貝尼恰斯")) return [43000];
  if (has("米內葛爾", "阿凱魯法", "坎那貝拉")) return [33000];
  if (has("亞留特", "維諾亞村", "芙蕾雅維諾亞", "芙蕾雅", "芙蕾亞")) return [100];
  if (has("索奇亞", "索奇亚", "奇利村", "奇利域")) return [300];
  if (has("傑諾瓦", "傑諾瓦", "杰诺瓦", "蒂娜", "阿巴尼斯", "莎蓮娜", "莎莲娜")) return [400, 402];
  if (has("法蘭城", "法兰城")) return [100];
  return [];
}

function parsePosition(raw) {
  const text = normalizeInline(raw);
  // Standard range: (307,875 ~ 310,880).  Dots are accepted as coordinate
  // separators, matching the guides' other coordinate notation.
  const standardRange = /\(\s*(\d+)\s*[,.]\s*(\d+)\s*[~～]\s*(\d+)\s*[,.]\s*(\d+)\s*\)/.exec(
    text,
  );
  // Compact rectangle used by two DeWitt rows: (414-428.88~94).
  const compactRange = /\(\s*(\d+)\s*[-~～]\s*(\d+)\s*[,.]\s*(\d+)\s*[~～]\s*(\d+)\s*\)/.exec(
    text,
  );
  if (standardRange || compactRange) {
    const values = (standardRange ?? compactRange).slice(1).map(Number);
    const [west, east, north, south] = standardRange
      ? [
          Math.min(values[0], values[2]),
          Math.max(values[0], values[2]),
          Math.min(values[1], values[3]),
          Math.max(values[1], values[3]),
        ]
      : [
          Math.min(values[0], values[1]),
          Math.max(values[0], values[1]),
          Math.min(values[2], values[3]),
          Math.max(values[2], values[3]),
        ];
    return {
      points: [],
      range: { west, east, north, south },
      rangeCenter: {
        east: Math.floor((west + east) / 2),
        south: Math.floor((north + south) / 2),
      },
    };
  }
  const matches = [...text.matchAll(/\(\s*(\d+)\s*[,.]\s*(\d+)\s*\)/g)].map((match) => ({
    east: Number.parseInt(match[1], 10),
    south: Number.parseInt(match[2], 10),
    start: match.index,
    end: match.index + match[0].length,
  }));
  if (matches.length > 1) {
    const alternatives = matches.slice(1).every((right, index) => {
      const left = matches[index];
      const connector = text.slice(left.end, right.start).replace(/\s+/g, "");
      return /^[、,，;；]*$/.test(connector) || connector.includes("或");
    });
    if (!alternatives) return { points: [], range: false, ambiguousRoute: true };
  }
  if (matches.length === 0) {
    // One reviewed row omits the parentheses: 「德威特島克瑞村域430.49」.
    const bare = /域\s*(\d{2,3})\s*[.]\s*(\d{1,3})\s*$/.exec(text);
    if (bare) return { points: [{ east: Number(bare[1]), south: Number(bare[2]) }], range: false };
  }
  return {
    points: matches.map(({ east, south }) => ({ east, south })),
    range: false,
  };
}

function build(sourceDirectory) {
  const records = readGuides(sourceDirectory);
  const items = [];
  const locations = [];
  const report = [];
  const usedIds = new Set();
  const perSkillOrder = new Map();

  for (const record of records) {
    const key = `${record.skill}|${record.name}`;
    const definition = ITEM_DEFINITIONS[key];
    if (!definition) throw new Error(`missing reviewed item definition: ${key}`);
    const [id, color] = definition;
    if (usedIds.has(id)) throw new Error(`duplicate item id ${id}`);
    usedIds.add(id);
    const aliases = [...new Set([...record.aliases, ...(ITEM_SEARCH_ALIASES[id] ?? [])])];
    const order = (perSkillOrder.get(record.skill) ?? 0) + 1;
    perSkillOrder.set(record.skill, order);
    items.push({
      id,
      name: record.name,
      skill: record.skill,
      level: record.level,
      level_label: record.levelLabel,
      order,
      ...(aliases.length ? { aliases } : {}),
      color,
      source_id: record.source,
    });

    record.locations.forEach((entry, locationIndex) => {
      const rowKey = `${record.source}:r${String(entry.rowNumber).padStart(3, "0")}`;
      const correction = REVIEWED_ROW_CORRECTIONS[rowKey];
      const place = correction?.place ?? entry.place;
      const parsed = parsePosition(place);
      let maps = mapCandidates(place);
      let precision = "area";
      const reviewedPoint = REVIEWED_POINT_OVERRIDES[rowKey];
      let points = reviewedPoint
        ? [reviewedPoint]
        : parsed.rangeCenter && VERIFIED_WALKABLE_RANGE_CENTERS.has(rowKey)
          ? [parsed.rangeCenter]
          : parsed.points;
      if (points.length && maps.length) {
        maps = maps.filter((map) => {
          const dimensions = MAP_DIMENSIONS[map];
          return dimensions && points.every(({ east, south }) => east < dimensions[0] && south < dimensions[1]);
        });
        if (!maps.length) {
          throw new Error(`${record.file} row ${entry.rowNumber} ${record.name}: coordinates do not fit ${place}`);
        }
        precision = place.includes("附近") ? "nearby" : "exact";
      } else if (!points.length && maps.length) {
        // Most unbounded rows name one area.  This row explicitly names two.
        if (!(place.includes("芙蕾雅全域") && place.includes("德威特島全域"))) {
          maps = [maps[0]];
        }
        precision = "area";
      } else {
        // Unresolved references keep the guide's complete sentence in place;
        // they never expose an unverified numeric cell as navigation-ready.
        maps = [null];
        precision = "area";
      }

      for (const map of maps) {
        const targets = points.length ? points : [{ east: null, south: null }];
        targets.forEach((point, pointIndex) => {
          const mapPart = map == null ? "reference" : `${map}:${point.east ?? "area"}:${point.south ?? pointIndex + 1}`;
          const id = `${items.at(-1).id}:r${String(entry.rowNumber).padStart(3, "0")}:${locationIndex + 1}:${mapPart}`;
          if (locations.some((location) => location.id === id)) throw new Error(`duplicate location id ${id}`);
          locations.push({
            id,
            item_id: items.at(-1).id,
            map_id: map == null ? REFERENCE_MAP : `${MAP_PREFIX}${map}.dat`,
            place,
            east: point.east,
            south: point.south,
            precision,
            note: entry.note,
            source_id: record.source,
          });
        });
      }
      report.push({
        skill: record.skill,
        item: record.name,
        row: entry.rowNumber,
        place,
        maps,
        precision,
        points: points.length,
        note: Boolean(entry.note),
        routeAmbiguous: Boolean(parsed.ambiguousRoute),
      });
    });
  }

  // The UI presents each skill's rows in the guide's own level order while
  // keeping all flowers and all woods in the one logging category.
  const skillRank = { mining: 0, hunting: 1, logging: 2, cutting: 3 };
  items.sort((left, right) => skillRank[left.skill] - skillRank[right.skill] || left.order - right.order);

  return {
    pack: {
      schema_version: 1,
      sources: DOCUMENTS.map((document, index) => ({
        id: document.source,
        title: document.title,
        url: PRIMARY_SOURCE_URL,
        retrieved_at: IMPORTED_AT,
        attribution: `依据本地资料文件「${document.file}」逐行整理；原文中的等级分支、位置及备注均予以保留。`,
      })),
      items,
      locations,
    },
    report,
  };
}

function printReport(report, pack) {
  const bySkill = {};
  for (const item of pack.items) {
    const group = (bySkill[item.skill] ??= { items: 0, locations: 0 });
    group.items += 1;
  }
  for (const location of pack.locations) {
    const item = pack.items.find((candidate) => candidate.id === location.item_id);
    bySkill[item.skill].locations += 1;
  }
  console.log(JSON.stringify({ items: pack.items.length, locations: pack.locations.length, bySkill }, null, 2));
  const unresolved = report.filter((entry) => entry.maps.includes(null));
  if (unresolved.length) {
    console.log("Unresolved references:");
    for (const entry of unresolved) console.log(`- ${entry.skill} ${entry.item}: ${entry.place}`);
  }
  const noNote = report.filter((entry) => !entry.note).length;
  console.log(`Rows with notes: ${report.length - noNote}/${report.length}`);
}

const sourceArgument = process.argv.indexOf("--source-dir");
const sourceDirectory = sourceArgument >= 0 ? path.resolve(process.argv[sourceArgument + 1]) : DEFAULT_SOURCE;
const { pack, report } = build(sourceDirectory);
fs.writeFileSync(OUTPUT, `${JSON.stringify(pack, null, 2)}\n`, "utf8");
if (process.argv.includes("--report")) printReport(report, pack);
