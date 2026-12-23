import { readFileSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const dataDir = path.join(root, 'crates', 'cg-guide', 'data');
const profile = 'mainland-classic-3000';
const retrievedAt = '2026-12-23';

const sources = [
  {
    id: 'molibaike-classic-gathering',
    title: '魔力百科 · 怀旧服 1～10 级花、木、矿纯点坐标及采集时间',
    url: 'https://www.molibaike.com/Article/Detail/7bc9b8c5-3492-4114-a8f8-4c989b058b71',
    retrieved_at: retrievedAt,
    attribution:
      '依据文章逐项整理花、木、矿的等级、坐标、耗时和采集说明；原文更新标注为 KING 2024.12.23。原文采集换算：100 魔约 12 分钟，10 分钟约 87 魔。',
  },
  {
    id: 'molibaike-classic-hunting',
    title: '魔力百科 · 怀旧服料理食材狩猎指南',
    url: 'https://www.molibaike.com/Article/Detail/17a86f8f-52d4-460b-a9f8-a4a8a829856a',
    retrieved_at: retrievedAt,
    attribution:
      '转载自易玩通官方论坛，原作者剑指七星；保留原文坐标、纯点或混合说明、耗时和耗魔。原文注明除高级奶油外路途不远，25 级猎人可单独前往。',
  },
];

// Classic names and fixed map dimensions verified against the mainland 3.0
// client. IDs follow the geometry that contains each documented coordinate,
// which can differ from similarly named maps shipped in newer BlueCG clients.
const maps = [
  { id: 100, name: '芙蕾雅', aliases: ['芙蕾雅岛', '法兰城周边区域'], region: '芙蕾雅', width: 840, height: 610 },
  { id: 300, name: '索奇亚', aliases: ['索奇亚岛', '奇利村域', '加纳域'], region: '索奇亚', width: 800, height: 532 },
  { id: 400, name: '莎莲娜', aliases: ['莎莲娜岛', '杰诺瓦镇域', '蒂娜村域', '阿巴尼斯村域'], region: '莎莲娜', width: 727, height: 661 },
  { id: 4400, name: '魔法大学', aliases: ['魔法大学校区'], region: '莎莲娜', width: 150, height: 200 },
  { id: 15203, name: '海贼之岛', aliases: ['海贼岛'], region: '芙蕾雅', width: 100, height: 100 },
  { id: 30001, name: '德威特岛', aliases: ['摩顿村域'], region: '德威特', width: 700, height: 700 },
  { id: 33000, name: '米内葛尔岛', aliases: ['阿凯鲁法村域', '坎那贝拉村域', '坎村'], region: '米内葛尔', width: 800, height: 600 },
  { id: 43000, name: '库鲁克斯岛', aliases: ['哥拉尔镇域', '米诺基亚村域', '鲁米那斯村域'], region: '库鲁克斯', width: 1000, height: 1020 },
  { id: 11000, name: '维诺亚洞穴 地下1楼', aliases: ['维诺亚洞窟 地下1楼', '维诺亚洞穴地下一楼'], region: '芙蕾雅', width: 60, height: 80 },
  { id: 11013, name: '国营第24坑道 地下1楼', aliases: ['国营第24坑道地下一楼', '国营24坑道 地下1楼'], region: '芙蕾雅', width: 40, height: 40 },
  { id: 11501, name: '国营第24坑道 地下4楼', aliases: ['国营第24坑道地下四楼', '国营24坑道 地下4楼'], region: '芙蕾雅', width: 40, height: 60 },
  { id: 14000, name: '莎莲娜西方洞窟 地下1楼', aliases: ['莎莲娜西方洞窟一楼', '莎莲娜西边洞窟 地下1楼'], region: '莎莲娜', width: 50, height: 50 },
  { id: 14001, name: '莎莲娜西方洞窟 地下2楼', aliases: ['莎莲娜西方洞窟二楼', '莎莲娜西边洞窟 地下2楼'], region: '莎莲娜', width: 80, height: 80 },
  { id: 15001, name: '莎莲娜海底洞窟 地下2楼', aliases: ['莎莲娜海底洞窟地下二楼'], region: '莎莲娜', width: 50, height: 100 },
  { id: 34000, name: '南恰拉山第1通路（1楼）', aliases: ['南恰拉山第一通路一楼', '南恰拉山第1通路'], region: '米内葛尔', width: 50, height: 70 },
  { id: 34001, name: '南恰拉山第1通路（2楼）', aliases: ['南恰拉山第一通路二楼', '南恰拉山第1通路'], region: '米内葛尔', width: 50, height: 50 },
  { id: 34013, name: '海峡通道 地下1楼', aliases: ['海峡通道一楼', '海峡通道坎村侧'], region: '米内葛尔', width: 80, height: 80 },
  { id: 46015, name: '伊利斯矿山 地下1楼', aliases: ['伊利斯矿山地下一楼', '伊利斯矿山（米诺基亚村侧）'], region: '库鲁克斯', width: 100, height: 100 },
  { id: 33200, name: '阿凯鲁法村', aliases: ['阿凯鲁法'], region: '米内葛尔', width: 250, height: 250 },
  { id: 46005, name: '哥拉尔镇', aliases: ['哥拉尔城'], region: '库鲁克斯', width: 300, height: 300 },
];

const mapById = new Map(maps.map((map) => [map.id, map]));
const mapId = (id) => `${profile}:map/0/${id}.dat`;

const baseItems = new Map();
for (const file of ['gathering.json', 'bluecg_hunting.json']) {
  const pack = JSON.parse(readFileSync(path.join(dataDir, file), 'utf8'));
  for (const item of pack.items) {
    if (!baseItems.has(item.id)) baseItems.set(item.id, item);
  }
}

const items = [];
const locations = [];
const itemById = new Map();
const locationCounters = new Map();
const locationKeys = new Set();

function pushItem(item) {
  if (itemById.has(item.id)) throw new Error(`duplicate item ${item.id}`);
  items.push(item);
  itemById.set(item.id, item);
}

function sharedItem(baseId, order, sourceId, extraAliases = [], overrides = {}) {
  const base = baseItems.get(baseId);
  if (!base) throw new Error(`missing base item ${baseId}`);
  const aliases = [...new Set([...(base.aliases ?? []), ...extraAliases])];
  pushItem({
    ...base,
    ...overrides,
    id: base.id,
    name: overrides.name ?? base.name,
    skill: base.skill,
    level: base.level,
    level_label: overrides.level_label ?? base.level_label ?? String(base.level),
    order,
    aliases,
    color: base.color ?? overrides.color ?? [90, 132, 168],
    source_id: sourceId,
  });
}

function newItem(id, name, skill, level, order, aliases, color, sourceId, levelLabel = String(level)) {
  pushItem({
    id,
    name,
    skill,
    level,
    level_label: levelLabel,
    order,
    aliases,
    color,
    source_id: sourceId,
  });
}

function addLocation(itemId, map, x, y, precision, place, note = '', sourceId) {
  const item = itemById.get(itemId);
  if (!item) throw new Error(`location for unknown item ${itemId}`);
  const mapInfo = mapById.get(map);
  if (!mapInfo) throw new Error(`location for unmapped map ${map}`);
  if (precision === 'area') {
    if (x !== null || y !== null) throw new Error(`area location has coordinates: ${itemId} ${map}`);
  } else {
    if (!Number.isInteger(x) || !Number.isInteger(y)) throw new Error(`missing coordinates: ${itemId} ${map}`);
    if (x < 0 || y < 0 || x >= mapInfo.width || y >= mapInfo.height) {
      throw new Error(`${itemId} (${x},${y}) outside ${map} ${mapInfo.width}x${mapInfo.height}`);
    }
  }
  const count = (locationCounters.get(itemId) ?? 0) + 1;
  locationCounters.set(itemId, count);
  const coordKey = x === null ? 'area' : `${x}:${y}`;
  const uniqueKey = `${itemId}|${map}|${coordKey}|${precision}`;
  if (locationKeys.has(uniqueKey)) throw new Error(`duplicate location ${uniqueKey}`);
  locationKeys.add(uniqueKey);
  locations.push({
    id: `${itemId}:classic:${String(count).padStart(2, '0')}:${map}:${coordKey}`,
    item_id: itemId,
    map_id: mapId(map),
    place,
    east: x,
    south: y,
    precision,
    note,
    source_id: sourceId,
  });
}

const gatheringSource = 'molibaike-classic-gathering';
const huntingSource = 'molibaike-classic-hunting';
const exact = 'exact';
const nearby = 'nearby';
const area = 'area';
const UNWALKABLE_NOTE = '文章坐标在当前怀旧服 MAP 不可行走，保留为不可导航参照';

// ── 1～10 级花（15 条位置）与木（24 条位置），同属伐木技能 ──────────────────
const loggingItems = [
  ['logging:apple-mint', '苹果薄荷'],
  ['logging:lemongrass', '柠檬草'],
  ['logging:butterfly-flower', '蝴蝶花'],
  ['logging:anchor-pear', '果梨'],
  ['logging:peachwood', '桃木'],
  ['logging:saffron', '番红花'],
  ['logging:thyme', '百里香'],
  ['logging:dianthus', '瞿麦'],
  ['logging:vanilla', '香草'],
  ['logging:fennel', '茴香'],
  ['logging:cecil-leaf', '赛希尔叶'],
  ['logging:horse-chestnut', '七叶树'],
  ['logging:lightwood', '印度轻木'],
  ['logging:fir', '枞'],
  ['logging:yellow-moon', '黄月木'],
  ['logging:hemlock', '铁杉'],
  ['logging:pipa', '琵琶木'],
  ['logging:red-pine', '赤松'],
  ['logging:elm', '朴'],
  ['logging:cedar', '杉'],
  ['logging:single-wood', '单木'],
  ['logging:cypress', '丝柏'],
  ['logging:long-wood', '长木'],
  ['logging:ash', '梣'],
];

for (const [index, [id, sourceName]] of loggingItems.entries()) {
  if (id === 'logging:cecil-leaf') {
    newItem(id, '賽希爾葉', 'logging', 9, index + 1, [sourceName], [184, 164, 96], gatheringSource);
  } else if (id === 'logging:long-wood') {
    newItem(id, '長木', 'logging', 9, index + 1, [sourceName], [166, 132, 92], gatheringSource);
  } else {
    const aliases = id === 'logging:peachwood' ? [sourceName] : [];
    sharedItem(id, index + 1, gatheringSource, aliases);
  }
}

const flowerPoints = [
  ['logging:apple-mint', 100, 500, 85, '法兰北边花园', '约20分钟/车'],
  ['logging:lemongrass', 100, 515, 100, '法兰北边花园', '约25分钟/车'],
  ['logging:butterfly-flower', 100, 505, 120, '法兰北边花园', '约30分钟/车'],
  ['logging:anchor-pear', 100, 510, 130, '法兰北边花园', '约40分钟/车'],
  ['logging:peachwood', 100, 521, 126, '法兰北边花园', '约50分钟/车'],
  ['logging:saffron', 100, 503, 132, '法兰北边花园', '约1小时10分钟/车'],
  ['logging:saffron', 43000, 202, 350, '出哥拉尔北门，抓潜盾方向', '约50分钟/车'],
  ['logging:thyme', 43000, 477, 407, '出哥拉尔东门，径直向东', '约1小时/车；' + UNWALKABLE_NOTE, nearby],
  ['logging:thyme', 43000, 456, 579, '出哥拉尔东门，过栅栏，向西南（8花右侧）', '约1小时/车'],
  ['logging:dianthus', 43000, 446, 569, '出哥拉尔东门，过栅栏，向西南', '约1小时20分钟/车'],
  ['logging:vanilla', 33000, 476, 242, '出坎村西门，海峡通道坎村侧入口左上方', '40个/组；约2小时40分钟/车'],
  ['logging:vanilla', 43000, 508, 508, '出哥拉尔东门，不过栅栏，栅栏上方河边', '40个/组；约2小时40分钟/车；' + UNWALKABLE_NOTE, nearby],
  ['logging:fennel', 33000, 615, 389, '出坎村西门，径直向南', '约2小时/车'],
  ['logging:cecil-leaf', 33000, 293, 314, '出阿凯鲁法东门，径直向东', '约4小时/车'],
  ['logging:horse-chestnut', 43000, 613, 723, '出米村东门，艾尔卡丝家左上方', '约4小时/车'],
];
for (const [id, map, x, y, place, note, precision = exact] of flowerPoints) {
  addLocation(id, map, x, y, precision, place, note, gatheringSource);
}

addLocation('logging:lightwood', 100, null, null, area, '法兰城外（芙蕾雅全域）', '约20分钟/车', gatheringSource);
const woodPoints = [
  ['logging:fir', 100, 451, 163, '出法兰西门，右上方', '约25分钟/车'],
  ['logging:yellow-moon', 300, 295, 325, '奇利村东门口', '约30分钟/车'],
  ['logging:hemlock', 43000, 485, 537, '出哥拉尔东门，过栅栏，向东南', '约30分钟/车'],
  ['logging:hemlock', 33000, 480, 270, '出坎村西门，海峡通道坎村侧入口上方', '约30分钟/车'],
  ['logging:hemlock', 100, 416, 440, '出维诺亚东门，东北方向', '约40分钟/车'],
  ['logging:hemlock', 100, 640, 71, '出亚留特东门，东北方向', '约40分钟/车'],
  ['logging:pipa', 33000, 203, 346, '阿凯鲁法南门口', '约40分钟/车'],
  ['logging:pipa', 43000, 250, 350, '出哥拉尔北门，径直向北', '约40分钟/车'],
  ['logging:pipa', 100, 347, 410, '出维诺亚东门，西北方向', '约1小时/车'],
  ['logging:red-pine', 33000, 192, 373, '出阿凯鲁法南门，西南方向', '约50分钟/车'],
  ['logging:red-pine', 43000, 360, 430, '出哥拉尔东门，径直向东', '约50分钟/车'],
  ['logging:red-pine', 100, 400, 550, '出维诺亚东门，东南方向', '约1小时10分钟/车'],
  ['logging:elm', 33000, 171, 462, '出阿凯鲁法南门，径直向南', '约1小时/车'],
  ['logging:elm', 43000, 176, 445, '出哥拉尔西门，左下方向', '约1小时/车'],
  ['logging:elm', 33000, 578, 292, '出坎村西门', '约1小时/车'],
  ['logging:cedar', 33000, 582, 327, '出坎村西门', '约1小时20分钟/车'],
  ['logging:cedar', 43000, 441, 687, '出哥拉尔东门，过栅栏，径直往南，麦尼村入口右侧蓝色树下', '约1小时20分钟/车'],
  ['logging:single-wood', 33000, 241, 432, '阿凯鲁法去往南恰拉山第一通路入口的途中', '40个/组；约1小时30分钟/车'],
  ['logging:single-wood', 43000, 501, 442, '出哥拉尔东门，径直向东', '40个/组；约2小时40分钟/车；' + UNWALKABLE_NOTE, nearby],
  ['logging:single-wood', 43000, 688, 632, '米村去往雷克塔尔途中，V型蓝色池塘中央', '40个/组；约2小时40分钟/车'],
  ['logging:cypress', 43000, 351, 594, '出哥拉尔东门，过栅栏，向西南，淑女学校门口', '约2小时/车'],
  ['logging:long-wood', 43000, 700, 570, '米村去往雷克塔尔途中，V型蓝色池塘北侧', '约4小时/车'],
  ['logging:ash', 43000, 501, 723, '出米村东门，火山入口下方', '约4小时/车；' + UNWALKABLE_NOTE, nearby],
];
for (const [id, map, x, y, place, note, precision = exact] of woodPoints) {
  addLocation(id, map, x, y, precision, place, note, gatheringSource);
}

// ── 1～10 级矿（18 条，含两处工房压矿点） ─────────────────────────────────
const miningItems = [
  ['mining:copper', '铜'],
  ['mining:iron', '铁'],
  ['mining:silver', '银'],
  ['mining:pure-silver', '纯银'],
  ['mining:gold', '金'],
  ['mining:platinum', '白金'],
  ['mining:mythril', '幻钢'],
  ['mining:mithril', '幻银'],
  ['mining:damascus-ore', '达马斯矿'],
  ['mining:leconium', '勒格耐席姆'],
  ['mining:serhatium', '谢尔哈特矿'],
  ['mining:orichalcum', '奥利哈钢'],
];
for (const [index, [id, sourceName]] of miningItems.entries()) {
  const aliases = ['mining:mythril', 'mining:orichalcum', 'mining:leconium'].includes(id) ? [sourceName] : [];
  sharedItem(id, index + 1, gatheringSource, aliases);
}

const miningPoints = [
  ['mining:copper', 11013, 12, 29, '出法兰西门，进入国营第24坑道地下一楼', '约20分钟/车；原坐标为楼梯传送格，保留为附近参照', nearby],
  ['mining:iron', 11501, 33, 30, '出法兰西门，进入国营第24坑道地下四楼（进3楼右楼梯）', '需矿山钥匙；约20分钟/车；原坐标为楼梯传送格，保留为附近参照', nearby],
  ['mining:silver', 11501, 26, 21, '出法兰西门，进入国营第24坑道地下四楼（进3楼左楼梯）', '需矿山钥匙；约23分钟/车；原坐标在本机地形为墙体，保留为附近参照', nearby],
  ['mining:pure-silver', 11000, 48, 66, '出法兰南门，进入维诺亚洞穴地下一楼', '约40分钟/车'],
  ['mining:gold', 11000, 54, 9, '出法兰南门，进入维诺亚洞穴地下一楼', '约50分钟/车'],
  ['mining:platinum', 11000, 8, 70, '出法兰南门，进入维诺亚洞穴地下一楼', '约1小时/车'],
  ['mining:mythril', 15001, 43, 55, '出法兰西门，进入莎莲娜海底洞窟地下二楼', '约1小时20分钟/车'],
  ['mining:mithril', 15001, 12, 6, '出法兰西门，进入莎莲娜海底洞窟地下二楼', '约2小时/车'],
  ['mining:damascus-ore', 33200, 157, 208, '阿凯鲁法村内工房压矿点', '压矿点／工房兑换，不是采集点', nearby],
  ['mining:damascus-ore', 46005, 150, 132, '哥拉尔镇内工房压矿点', '压矿点／工房兑换，不是采集点', nearby],
  ['mining:damascus-ore', 34001, 45, 25, '出阿凯鲁法南门，进入南恰拉山第一通路二楼', '约45分钟/车'],
  ['mining:damascus-ore', 34000, 9, 33, '出阿凯鲁法南门，进入南恰拉山第一通路一楼', '约1小时20分钟/车'],
  ['mining:damascus-ore', 46015, 75, 40, '出米村西门，进入伊利斯矿山地下一楼', '约1小时20分钟/车'],
  ['mining:leconium', 14000, 21, 27, '出阿巴尼斯村南门，径直往东，进入莎莲娜西方洞窟一楼', '约5小时/车'],
  ['mining:serhatium', 33200, 157, 208, '阿凯鲁法村内工房压矿点（同达马斯矿）', '压矿点／工房兑换，不是采集点', nearby],
  ['mining:serhatium', 46005, 150, 132, '哥拉尔镇内工房压矿点（同达马斯矿）', '压矿点／工房兑换，不是采集点', nearby],
  ['mining:serhatium', 34013, 44, 44, '出坎村西门，进入海峡通道一楼，圆形小溪中央', '约2小时/车'],
  ['mining:orichalcum', 14001, 50, 50, '出阿巴尼斯南门，径直往东，进入莎莲娜西方洞窟二楼', '约10小时以上/车'],
];
for (const [id, map, x, y, place, note, precision = exact] of miningPoints) {
  addLocation(id, map, x, y, precision, place, note, gatheringSource);
}

// ── 狩猎：1～10 级料理食材（30 种，61 条位置说明） ────────────────────────
const huntingItems = [
  ['hunting:tomato', '番茄', ['番茄']],
  ['hunting:flour', '小麦', ['小麦']],
  ['hunting:egg', '鸡蛋'],
  ['hunting:deer-hide', '鹿皮'],
  ['hunting:milk', '牛奶'],
  ['hunting:green-onion', '葱'],
  ['hunting:pepper', '青椒'],
  ['hunting:salt', '盐'],
  ['hunting:soy-sauce', '酱油'],
  ['hunting:celery', '芹菜'],
  ['hunting:chicken', '鸡肉'],
  ['hunting:bamboo-shoot', '竹笋'],
  ['hunting:seaweed', '海苔'],
  ['hunting:beef', '牛肉'],
  ['hunting:pepper-spice', '胡椒'],
  ['hunting:conger-eel', '星鳗'],
  ['hunting:potato', '马铃薯'],
  ['hunting:ginger', '姜'],
  ['hunting:rice-grain', '米'],
  ['hunting:sugar', '砂糖'],
  ['hunting:premium-butter', '高级奶油'],
  ['hunting:chili', '辣椒'],
  ['hunting:curry-roux', '咖喱块', ['咖喱', '咖哩块']],
  ['hunting:crab', '螃蟹'],
  ['hunting:marble-beef', '霜降牛肉'],
  ['hunting:abanis-melon', '阿巴尼斯哈蜜瓜'],
  ['hunting:sea-urchin', '海胆'],
  ['hunting:spiny-lobster', '伊势虾'],
  ['hunting:shark-fin', '鱼翅'],
  ['hunting:softshell-turtle', '鳖'],
];
for (const [index, [id, sourceName, extraAliases = []]] of huntingItems.entries()) {
  sharedItem(id, index + 1, huntingSource, [sourceName, ...extraAliases]);
}

const H = huntingSource;
addLocation('hunting:tomato', 100, null, null, area, '芙蕾雅岛全域', '原文未给具体坐标', H);

addLocation('hunting:flour', 15203, null, null, area, '海贼岛', '原文建议带宠邮前往；未给具体坐标', H);
addLocation('hunting:flour', 33000, 600, 366, exact, '坎村', '纯点', H);
addLocation('hunting:flour', 100, null, null, area, '伊尔村上方白色沙滩', '原文未给具体坐标；约50分钟/车；耗魔420', H);

addLocation('hunting:egg', 300, 297, 361, exact, '奇利村', '纯点；约28分钟/车；耗魔220', H);
addLocation('hunting:egg', 15203, null, null, area, '海贼岛', '纯点；原文未给具体坐标', H);

addLocation('hunting:deer-hide', 100, 599, 251, exact, '芙蕾雅岛', '需使用狩猎体验技能；纯点；约25分钟/车；耗魔220', H);
addLocation('hunting:deer-hide', 15203, null, null, area, '海贼岛', '纯点；6级狩猎可同时挖钢骑；原文未给具体坐标', H);

addLocation('hunting:milk', 100, null, null, area, '伊尔村外门口树下', '原文未给具体坐标；约50分钟/车；耗魔420', H);
addLocation('hunting:milk', 33000, 586, 368, exact, '坎村', '纯点', H);

addLocation('hunting:green-onion', 43000, 287, 436, exact, '哥拉尔镇东门外', '纯点；约25分钟/车；耗魔220', H);
addLocation('hunting:green-onion', 15203, null, null, area, '海贼岛', '纯点；原文未给具体坐标', H);

addLocation('hunting:pepper', 100, 590, 289, exact, '过了伊尔桥后的海滩', '混合番茄；约50分钟/车；耗魔420', H);
addLocation('hunting:pepper', 100, 598, 303, exact, '过了伊尔桥后的海滩', '混合番茄和鹿皮；约50分钟/车；耗魔420', H);
addLocation('hunting:pepper', 15203, 58, 45, exact, '海贼岛', '纯点', H);
addLocation('hunting:pepper', 15203, 64, 42, exact, '海贼岛', '混合鸡蛋', H);
addLocation('hunting:pepper', 43000, 461, 889, nearby, '米诺基亚村门口，胡椒点下方海滩', '原文标为附近，MISS率低；约20～25分钟/车；当前怀旧服 MAP 该格不在可行走地形', H);

addLocation('hunting:salt', 100, 712, 172, exact, '亚留特村东门外，沿路向东南到海滩边', '纯点', H);
addLocation('hunting:salt', 100, 720, 143, exact, '亚留特区域', '约35分钟/车；耗魔280', H);
addLocation('hunting:salt', 15203, null, null, area, '海贼岛', '纯点；原文未给具体坐标', H);

addLocation('hunting:soy-sauce', 100, 500, 161, exact, '法兰城东门外，山男家的田里', '混合番茄；约35分钟/车；耗魔280', H);
addLocation('hunting:soy-sauce', 15203, 75, 61, exact, '海贼岛', '纯点', H);
addLocation('hunting:soy-sauce', 100, 624, 110, exact, '亚留特村东南的水池旁', '', H);
addLocation('hunting:soy-sauce', 30001, 340, 555, nearby, '摩顿村外', '无 MISS 纯点；' + UNWALKABLE_NOTE, H);

addLocation('hunting:celery', 100, 498, 56, exact, '法兰城西门出去向上，山间', '混合番茄；约40分钟/车；耗魔320', H);
addLocation('hunting:celery', 100, 501, 48, exact, '法兰城西门出去向上，山间', '混合番茄、竹笋；约40分钟/车；耗魔320', H);

addLocation('hunting:chicken', 43000, 275, 394, exact, '哥拉尔镇北门外', '纯点；约38分钟/车；耗魔300', H);
addLocation('hunting:bamboo-shoot', 100, 529, 41, exact, '亚留特村北门外，向左拐到狗洞附近', '纯点；时间、耗魔同芹菜（约40分钟/车；耗魔320）', H);
addLocation('hunting:seaweed', 100, 621, 27, exact, '亚留特村北门外，向右的海边', '有 MISS 的纯点；约25分钟/车', H);

addLocation('hunting:beef', 300, 359, 375, exact, '奇利村', '纯点；比哥拉尔镇快；约37分钟/车；耗魔310', H);
addLocation('hunting:beef', 43000, 347, 406, exact, '哥拉尔镇东门外', '纯点；约46～55分钟/车', H);
addLocation('hunting:pepper-spice', 300, 365, 355, exact, '奇利村东门外', '混合牛肉（1：1）；约80分钟/车；耗魔650', H);
addLocation('hunting:pepper-spice', 43000, null, null, area, '米诺基亚村出门，往抓1级猪的方向旁边', 'MISS率低、纯点；建议有高级带队；原文未给具体坐标', H);
addLocation('hunting:conger-eel', 100, 425, 466, exact, '维诺亚村外出，沿路向北绕过海底洞所在的山到海滩', '纯点', H);
addLocation('hunting:potato', 400, 182, 487, exact, '杰诺瓦镇西门外', '纯点', H);
addLocation('hunting:potato', 43000, 256, 870, exact, '鲁米那斯村外', '约40分钟/车；路程较远', H);
addLocation('hunting:ginger', 300, 415, 298, exact, '角笛大风穴加纳侧出口旁', '纯点；约45分钟/车；耗魔370', H);

addLocation('hunting:rice-grain', 43000, 257, 348, exact, '哥拉尔镇北门出去向北', '纯点；约45分钟/车', H);
addLocation('hunting:rice-grain', 400, 286, 512, exact, '杰诺瓦镇西门外', '约60分钟/车；耗魔约500', H);
addLocation('hunting:rice-grain', 300, 626, 304, exact, '索奇亚加纳域', '纯点；约50分钟/车；耗魔约500', H);
addLocation('hunting:sugar', 100, null, null, area, '维诺亚村村长家的小房间（NPC购买）', '非采集获得；NPC出售，每个4G', H);

addLocation('hunting:premium-butter', 400, 154, 349, exact, '贝兹雷姆迷宫入口附近', '纯点', H);
addLocation('hunting:premium-butter', 43000, 476, 662, nearby, '哥拉尔镇外，过桥后', '纯点；约55分钟/车；耗魔500；MISS率低；' + UNWALKABLE_NOTE, H);
addLocation('hunting:chili', 43000, 321, 367, exact, '哥拉尔镇北门出去向上，雷姆尔山附近', '纯点；约60分钟/车', H);
addLocation('hunting:curry-roux', 400, 270, 426, exact, '杰诺瓦镇东门外', '纯点；出门2步即可采集；约90分钟/车（2019更新）', H);
addLocation('hunting:curry-roux', 400, 491, 296, exact, '蒂娜村外，朝杰诺瓦镇方向', '纯点', H);

addLocation('hunting:crab', 400, 323, 495, nearby, '杰诺瓦镇东门桥边', '纯点；约120分钟/车；不推荐；' + UNWALKABLE_NOTE, H);
addLocation('hunting:crab', 400, 555, 352, nearby, '蒂娜村出门', '纯点；约120分钟/车；' + UNWALKABLE_NOTE, H);
addLocation('hunting:crab', 33000, 554, 351, exact, '坎村', '纯点；约80分钟/车', H);
addLocation('hunting:marble-beef', 43000, 408, 442, nearby, '哥拉尔镇东门出去沿路', '纯点；约80分钟/车；耗魔约700；' + UNWALKABLE_NOTE, H);
addLocation('hunting:marble-beef', 400, 117, 322, nearby, '杰诺瓦镇方向抓白狗附近', '纯点；' + UNWALKABLE_NOTE, H);
addLocation('hunting:marble-beef', 400, 554, 271, exact, '蒂娜村出南门', '纯点', H);
addLocation('hunting:abanis-melon', 4400, 88, 74, exact, '魔法大学教学楼屋顶左边', '纯点', H);

addLocation('hunting:sea-urchin', 43000, 163, 411, exact, '哥拉尔镇北门出去向左，走山间小道进入并沿海岸', '纯点；约120～130分钟/车；与伊势虾MISS率相同', H);
addLocation('hunting:sea-urchin', 4400, 130, 112, nearby, '魔法大学出门', '约4.5～5小时挖满；耗魔2000～2500；哥拉尔镇可节约一半；' + UNWALKABLE_NOTE, H);
addLocation('hunting:spiny-lobster', 43000, 147, 400, exact, '哥拉尔镇北门出去向左，走山间小道进入并沿海岸', '纯点；约120～130分钟/车；与海胆MISS率相同', H);
addLocation('hunting:spiny-lobster', 4400, 95, 112, exact, '魔法大学出门', '纯点；约4.5～5小时挖满；耗魔2000～2500；哥拉尔镇可节约一半', H);

addLocation('hunting:shark-fin', 43000, 389, 528, nearby, '哥拉尔镇东门出去向右到海滩', '纯点；约4～4.5小时/车；' + UNWALKABLE_NOTE, H);
addLocation('hunting:shark-fin', 400, 302, 123, nearby, '阿巴尼斯村出门', '纯点；' + UNWALKABLE_NOTE, H);
addLocation('hunting:softshell-turtle', 43000, 286, 294, nearby, '哥拉尔镇北门出去向北到海边', '纯点；' + UNWALKABLE_NOTE, H);
addLocation('hunting:softshell-turtle', 4400, 87, 135, exact, '魔法大学出门', '', H);

const pack = {
  schema_version: 1,
  sources,
  items,
  locations,
};

const mapFile = {
  schema_version: 1,
  profile,
  maps: maps.map((map) => ({
    id: mapId(map.id),
    name: map.name,
    aliases: map.aliases,
    category: '经典地图',
    region: map.region,
    bindings: [{ profile, relative_path: `map\\0\\${map.id}.dat` }],
  })),
};

writeFileSync(path.join(dataDir, 'mainland_classic_gathering.json'), `${JSON.stringify(pack, null, 2)}\n`, 'utf8');
writeFileSync(path.join(dataDir, 'mainland_classic_maps.json'), `${JSON.stringify(mapFile, null, 2)}\n`, 'utf8');

const skillCounts = Object.fromEntries(
  ['mining', 'hunting', 'logging', 'cutting'].map((skill) => [
    skill,
    items.filter((item) => item.skill === skill).length,
  ]),
);
const precisionCounts = Object.fromEntries(
  ['exact', 'nearby', 'area'].map((precision) => [
    precision,
    locations.filter((location) => location.precision === precision).length,
  ]),
);
console.log(JSON.stringify({ items: items.length, locations: locations.length, skillCounts, precisionCounts, maps: maps.length }, null, 2));
