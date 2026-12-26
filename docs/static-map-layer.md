# BlueCG 静态完整底图与本机已探索格

BlueCG 地图以 `crates/cg-map/data/bluecg-static-maps.hmapack` 中的编译归档作为完整底图。归档由 `tools/static-map-pack-builder` 从 BlueCGWeb `protocol/maps/full/raw` 的 travel、pack 和 city JSON 生成，不使用已废弃的转换地图实验产物；产品运行时不读取 BlueCGWeb，也不发起地图 HTTP 请求。

## 数据与逐格决策

- `g`、`o` 是 Base64 编码的小端 Uint16 数组；前导 `~` 表示 `(count, value)` RLE 对。解码结果必须恰好等于 `w * h`。
- `walk[i >> 3] & (1 << (i & 7))` 是最终静态可走位，`i = x + y * w`。
- `travel/z<id>.json`、`travel/z<id>s<line>.json` 和 pack `rooms[<id>]` 都保留文档身份；`city.json` 编译为 ID 1000。
- 同一 ID 同时存在 base 与分线文档时，按 ID 查询采用编号最高的分线作为运行时规范图；base 和任一分线仍可显式加载。
- 只有本机 `.dat` 与静态尺寸一致，且 `flags[i] >> 8 != 0` 时，该格才使用本机 `ground`、`objects`、`flags`，并采用现有 GraphicInfo/flag `TerrainMap` 判定。
- 其余格始终使用静态 `g`、`o` 和 `walk`。本机未探索区的零值不会擦除静态内容；本机地图缺失、损坏或尺寸不一致时整图保持静态。
- `CompositeMap` 一次性产生逐格地面、物件、flag 和 `TerrainMap`。渲染像素与寻路读取同一个 `TerrainMap`，所以不存在两套探索规则。动态物码原样保留，示意图层不依赖静态 `frames`。
- 静态 `gates` 与 `relations` 编译出的 BlueCG 关系图共同补充传送提示；本机已探索格产生的运行时传送仍保留。地图库中可直接点击目的地唯一的传送点打开目标地图；多目的地或歧义传送点不猜测，会提示从右侧“跨图传送”选择。

## 地图库检索

BlueCG 地图库通过编译后的静态匹配目录把 4,211 个节点并入搜索，不再局限于最初手工维护的少量精选地图；这些条目无需安装本机 `.dat` 也能直接打开。现有精选条目的名称、类别、区域和绑定保持不变，新增条目使用规范数字路径。指南与客户端常见的近音异字作为别名保留，例如 `日曜之域` ↔ 客户端名称 `日耀之域`、`水耀之域` ↔ 客户端名称 `水曜之域`。搜索 `古月祠` 会返回入口、外苑、内堂及同名层级在内的全部 9 张关联地图。匹配状态、API、统计和重新生成方式见 [BlueCG Pocket 静态地图目录匹配](bluecg-static-map-matching.md)。

## 懒加载与缓存

归档只常驻固定索引。每个地图条目独立 Deflate 压缩；`StaticMapArchive::load` 仅在请求某个 ID 时解压该文档，`StaticMapCache` 只保留最近使用的少量地图。本机覆盖层由 `OverlayCache` 按 `.dat` 路径、字节大小、修改时间、静态文档和碰撞模式缓存；文件变化只替换对应路径的条目。

## 离线导航转为路线标记

地图库用静态与本机合成后的 `TerrainMap` 计算单图离线导航。地图左上角悬浮高对比的“开始导航/取消导航”控件，状态文字在宽画布位于按钮右侧、窄画布自动换到下一行。路线中点附近直接提供“转为路线标记”：点击后立即把路径（只移除共线中间格）保存为单向、推荐样式的路线标记，自动名称采用紧凑的 `x,y→x,y`，归入当前方案并启用，无需二次确认；随后自动选中并滚动到右侧新条目。仅方向示意的近似路线禁止转换；经过未知区域的路线自动降级为备选样式并写入风险备注。路线进入既有方案体系后，可继续编辑、隐藏、删除、随方案导出并在主地图显示。

在右侧路线列表选中一条可见路线时，地图会以移动高亮光点表现它：单向路线沿起点到终点流动，无方向路线在首尾之间往返。动画仅在选中且可见期间以约 30 FPS 重绘，隐藏、删除、切图或取消选中后停止。

## 重新生成归档

从仓库根目录运行（`--source` 指向外部只读静态归档目录）：

```powershell
cargo run --release -p static-map-pack-builder -- `
  --source <path-to>/protocol/maps/full `
  --output crates/cg-map/data/bluecg-static-maps.hmapack
```

构建器会拒绝长度不符的 `g`、`o`、过短的 `walk`、重复的 `(id, line)` 和非法维度，并打印文档数、总格数和产物字节数。生成的二进制通过 `cg-map/bundled-bluecg-static-maps` 特性编入 BlueCG 构建；怀旧服构建不启用该特性。
