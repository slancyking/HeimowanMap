# 内置资料说明

`gathering.json` 与 `gathering_items.json` 的物品名称、等级和采集资料来自水藍魔力攻略 wiki（Gamerch）：

- 挖掘情报：<https://gamerch.com/blue-cg/452884>
- 狩猎情报：<https://gamerch.com/blue-cg/452901>
- 伐木情报：<https://gamerch.com/blue-cg/452900>
- 剪取情报：<https://gamerch.com/blue-cg/452906>

资料取用于 2026-12-18，只整理物品、等级、分类及位置。当前内置四个技能表与特殊任务表中的 119 个物品及 378 条位置记录：282 条精确坐标、19 条带锚点的附近位置、77 条区域或参考资料。90 个物品至少有一个地图坐标点；其余物品也保留 Wiki 原文，并明确标为范围资料或尚未绑定地点，不会伪装成精确位置或开放导航。狩猎页的 16 个特殊任务道具会标为“特殊任务”；其中蝙蝠所在地点描述的是从法兰城住宅进入厨房的路线，未把住宅外坐标当成蝙蝠所在格。

`gathering_locations_wiki.json` 由 `tools/import_gathering_wiki.py` 从四张页面表生成，并用本机 BlueCG `map/0` 文件核对地图编号、宽高和坐标范围。更新 Wiki 数据时可重新运行导入器，再将生成结果和统计一并审阅。

`bluecg_maps.json` 的名称和文件绑定以本机 BlueCG 安装中实际存在的地图文件核对。实时经过任意 `map\...\*.dat` 时，工具会在 `%APPDATA%\HeimowanMap\learned_maps.json` 记录游戏显示的名称、相对路径、首次/最近检出时间、文件大小与宽高。`map\0` 的新固定地图会进入本机地图库目录；`map\1` 等动态楼层只保留辨识记录，不伪装成固定地形。

目前不随仓库复制 Wiki 的物品图片。界面先使用按物品配置的本地代色与名称首字。取得允许再分发的 PNG 或 GIF 图标后，可按物品编号或 `icon_key` 命名，放入程序旁的 `assets/gathering/`，或放到 `%APPDATA%\HeimowanMap\gathering_icons/`；程序只读取本机文件，不热链 wiki。
