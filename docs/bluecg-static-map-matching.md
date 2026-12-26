# BlueCG Pocket 静态地图目录匹配

运行时的 `cg_route::StaticMapDirectory` 把 BlueCG Pocket 静态节点与现有 `MapCatalog` 的关系编译成两个产物：

- `crates/cg-route/data/bluecg-static-map-directory.hmmatch`：约 266 KB 的紧凑二进制匹配表，随程序离线使用。
- `docs/bluecg-static-map-match-report.json`：可逐项审计的交叉匹配报告。

当前表为 265,621 字节，SHA-256 `F3C6DA703BED9617172B05F7B9A46467CA11AF6A1BB9D8A1535EEE5C14B00914`；报告 SHA-256 为 `0A732E9849FA3197E87BDD35EA4347C0AF2235D4CD55D40F3BEAA2A1C08DC6D2`。相同输入重复构建得到逐字节一致的结果。

匹配表不重复保存节点名称、尺寸和类型；这些基础字段继续来自 `cg_route::WorldMapGraph`，查询时按数字 ID 连接。表内只保存 Web 存储描述、规范绑定、别名和解释状态。

## 查询 API

- `StaticMapDirectory::get(id)`：按数字 ID 获取完整描述，包括原文名称、类型、pack/room、宽高、Web 文件、预期相对路径和匹配状态。
- `StaticMapDirectory::get_by_catalog_id("bluecg:map/0/<id>.dat")`：按现有 `MapCatalog` 身份查询。
- `StaticMapDirectory::lookup_name(query)`：按繁体、简体或兼容别名查询，始终返回全部候选；`NameLookup::is_ambiguous` 标明是否需要用户选择。
- `WorldMapGraph::bundled().node(id)` 仍是节点名称、宽高和类型的唯一来源。

## 匹配状态

| 状态 | 含义 | 是否带绑定路径 |
|---|---|---|
| `numeric_id_and_existing_binding` | 数字 ID 或规范路径已存在于原 `MapCatalog`，保留其身份和精选元数据 | 是 |
| `numeric_id_with_new_canonical_binding` | 原目录没有该节点，按明确的数字 ID 规则新增 `map\0\<id>.dat` | 是 |
| `traditional_to_simplified_name_only` | 没有规范路径，只按繁简转换后的唯一名称找到候选 | 否 |
| `ambiguous_name_not_guessed` | 名称对应多个候选，保留全部候选而不绑定 | 否 |
| `unmatched` | 没有安全匹配 | 否 |

只有前两种状态允许出现 `relative_path`。表构建器和读取器都会拒绝给歧义或未匹配项附加伪造路径。

## 当前归档结果

4,211 个静态节点全部有明确的数字 ID 规范路径：

- 1,232 个沿用原 `MapCatalog` 的现有绑定；
- 2,979 个新增规范绑定；
- 0 个仅名称匹配、歧义或未匹配；
- 620 组重复名称，其中“水曜之域”保留 7 个 ID，“古月祠”相关名称保留 9 个 ID；
- 原目录中有 1 个条目（41029）没有对应的当前静态节点，报告予以保留但不删除。

客户端实际名称使用繁体原文；新建目录条目以仓库约定的简体名称显示，并把 Web 原文保存为别名。`日耀之域`（31954）编译了异体字别名 `日曜之域`，`水曜之域` 的 7 个节点都编译了别名 `水耀之域`。

## 重新生成

构建器读取 BlueCGWeb 的 `catalog.json`、`bluecg_pocket_map_graph.json`、`raw/landing.json`、`raw/places.json`、travel 文档、pack 文档和仓库内原 `MapCatalog`，校验文件存在性、ID、名称、尺寸和存储类型后写表与报告：

```powershell
cargo run --release -p static-map-match-builder -- `
  --source <path-to>/protocol/maps/full `
  --output crates/cg-route/data/bluecg-static-map-directory.hmmatch `
  --report docs/bluecg-static-map-match-report.json
```

构建器不复制采集或分析脚本，运行时也不访问 BlueCGWeb 或网络。
