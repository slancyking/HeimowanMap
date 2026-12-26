# 多魔力客户端适配约定

通用层只处理规范化的游戏状态、地图、路线和界面。具体客户端差异集中在三个独立适配器 crate，并在编译时选择：

1. `cg_core::ClientKind`：稳定标识、目录可执行文件和展示名称。
2. `cg-adapter-api`：主程序与适配器共享的 `ClientAdapter`、`GameSession`、`GameSnapshot`、只读进程抽象、文本解码和 `ResourceProfile`。它不依赖主程序、地图实现或任何具体客户端。
3. `cg-adapter-bluecg`、`cg-adapter-mainland-classic`：各自拥有进程名、只读布局、解码和 GraphicInfo 文件清单，只依赖 `cg-adapter-api` 与 `cg-core`，彼此没有依赖。
4. `cg_game`：编译时注册表。`client_for_process_name` 询问已链接的适配器，`GameReader` 只持有 `Box<dyn GameSession>`，不包含任何具体地址。
5. `cg_map`：只接受适配器通过 `ResourceProfile` 提供的文件顺序，不再包含 BlueCG 或怀旧服的硬编码清单。

`ClientKind` 表示已编译的适配器。适配器可以声明某项能力暂不支持，界面据此隐藏或禁用入口；不能把另一客户端的地址或规则悄悄当作回退值。

## 编译档案

- `client-bluecg`：正常开发和默认发行，只注册 BlueCG 可执行文件、读取器和 GraphicInfo 清单。
- `client-classic-3000`：大陆怀旧服单端发行，只注册 `cg_se_3000.exe`、其只读布局和旧版资源清单。
- `client-all`：仅用于开发盘联合测试，同时编译两端；它默认不进入正式发行包。

构建命令：

```powershell
cargo build --release -p cg-app --no-default-features --features client-bluecg
cargo build --release -p cg-app --no-default-features --features client-classic-3000
cargo build --release -p cg-app --no-default-features --features client-all
```

运行 `cg-app.exe --print-build-profile` 可核对产物，分别输出 `bluecg`、`mainland-classic-3000` 或 `bluecg,mainland-classic-3000`。正式打包使用 `packaging/release.ps1 -ClientProfile bluecg|mainland-classic-3000`；映射保存在 `packaging/client-profiles.json`，包内 `build-profile.json` 记录实际档案。

每个端使用独立构建目录和输出目录：

| 配置 | Cargo 中间产物 | 可分发目录 | 正式压缩包后缀 |
|---|---|---|---|
| `bluecg` | `target/clients/bluecg` | `dist/bluecg` | 无，保持 `heimowan-map-X.Y.Z-win-x64.zip` |
| `mainland-classic-3000` | `target/clients/mainland-classic-3000` | `dist/mainland-classic-3000` | `-mainland-classic` |

工作流标签发布会调用同一脚本两次，分别生成 ZIP 与 `.sha256`。自动更新清单仍指向默认 BlueCG ZIP，其他端包作为并列资产发布；不能用怀旧服包覆盖默认资产。

## 当前适配器

- **BlueCG 2026-12**（`cg-adapter-bluecg`）：在 `bluecg.exe`、`bluehd.exe`、`cg.exe` 窗口中识别；BIG5 文本，运行时映像特征码定位，必要时回退到已核对的固定地址；使用 `GraphicInfo_66` 等新版资源；支持角色身份、动态 NPC 和动态出口。
- **大陆怀旧服 3.0.0.1988**（`cg-adapter-mainland-classic`）：只匹配 `cg_se_3000.exe`；GBK 文本；按文件版本核对的独立只读布局；地图路径读取客户端实际持有的 `floor`、`sub`、`id`，`floor=0` 使用静态目录 `map\0\<id>.dat`，否则使用运行时目录 `map\<floor>\<sub>\<id>.dat`，例如阿鲁巴斯实验所保持静态路径、奇怪的洞窟按楼层目录读取；从 256 槽对象指针表读取 `0x368` 字节实体对象，以对象 `+0x24` 的类别位 `0x1000` 只选取服务器 NPC（排除 `0x0134` 玩家、`0x0234` 宠物和 `0x0434` 地面物品），再解码 NPC 名称、坐标和模型编号；使用 `GraphicInfo_20.bin`、`GraphicInfoEX_4.bin`、Joy、Puk、SEC 等实际安装清单并固定走旧版 GraphicInfo 碰撞路径。由实体表派生的动态无名出口尚未适配。

## 增加客户端

先确定它属于哪种变化：

- 只改服务器地图、标注或时段：增加内容包，不增加读取器。
- 同一引擎的新版本：增加版本档案；优先复用定位器和读取代码，只覆盖改变的文件清单、编码、地址或结构。
- 新的内存结构或保护方式：实现新的只读状态读取器，并让每个字段的定位结果带明确状态。
- 新的地图或 GraphicInfo 格式：在资源层增加解析器，再在客户端资源清单中引用。

新增适配器时按以下顺序完成契约：

1. 在 `ClientKind` 中添加稳定 ID 和目录特征，并为枚举的穷尽匹配补全元数据。
2. 新建 `cg-adapter-<client>` crate，只依赖 `cg-adapter-api` 和必要的底层解析库，实现 `ClientAdapter`、`GameSession` 以及自己的 `ResourceProfile`。启动器不能进入窗口列表。
3. 在该 crate 中保存经过运行验证的只读布局并输出统一 `GameSnapshot`。缺少的可选字段应声明为不支持，不能读取猜测地址。
4. 在 `cg-game` 增加可选依赖和 Cargo 特性，并把实现注册到编译时 `adapters()`；不要让未选择的依赖重新启用默认特性。`cg-map` 不需要增加该客户端的条件分支。
5. 在适配器信息的 `capabilities` 中声明动态 NPC、动态出口、角色名、是否显示“支持作者”等档案差异，并声明蓝服专属规则。界面由能力控制，不在核心流程散落客户端判断。
6. 为客户端的文本解码、路径生成、地址读取和资源选择增加离线夹具测试。上线前还要用真实客户端核对角色名、地图、坐标随移动的变化、切图和一次完整寻路。

管理员权限属于读取器打开进程时的诊断状态。只有 `AccessDenied` 才允许提示“管理员重启”；重启参数会接续原 PID，新实例仍要重新核对窗口身份和状态字段。

世界时间属于所有服务器共用的领域规则，不属于客户端能力或适配器。界面以现实 UTC 时刻为锚点计算当前昼夜时段；增加新客户端时不能再次把时钟做成端专属开关。

产品名称与可执行文件名属于 `ClientKind` 元数据：BlueCG 保持“黑魔丸地图助手”/`heimowan-map.exe` 以兼容历史更新，怀旧服为“黑魔丸怀旧服地图助手”/`heimowan-map-classic.exe`。更新器按档案读取 Ed25519 签名清单；静态适配器代码仍全部编译进 exe，不通过远程 DLL 更新。采集坐标等声明式资料可由 `content/<profile>/gathering` 的签名内容包装载，包必须声明匹配的 `profile`、`pack_id`、`revision` 和 `min_app`，每个文件都与清单哈希核对，失败时使用 exe 内置底包。

## 地图库绑定

正式单端构建的地图库与采集包在编译时绑定唯一档案，不提供 BlueCG／怀旧服范围切换。BlueCG 使用原有 `bluecg:` 目录与 `GatheringPack::bundled()` 的完整多来源资料；怀旧服使用 `mainland-classic-3000:` 身份，只保留本机实际存在且格式校验通过的地图，并以 `mainland_classic_maps.json` 的经典地图绑定、`mainland_classic_gathering.json` 的怀旧服采集资料和运行时观察名作为目录。两端的位置记录带各自档案前缀，`GuideState` 只读取已编译档案的资料包；`GatheringPack::available_skills()` 从实际物品派生可用技能，主界面采集页签、设置分类、实时地图筛选与地图库“采集图层”共用它，不写死四类列表。当前资料包不存在的技能不会出现在界面，手动或旧状态传来的不支持筛选也会归一为“全部”；来源链接同样由资料包提供。以后新增只含部分技能的服务器资料包时，只需提供物品与位置数据，无需修改这些界面入口。运行时名称按输出目录隔离。地图包清单记录 `client_profile`，导入时档案必须匹配；缺少该字段的旧包按 `bluecg` 解释。
