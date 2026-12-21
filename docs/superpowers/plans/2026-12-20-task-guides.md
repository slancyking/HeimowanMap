# Task Guides and Portable Task Library Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 让玩家把 Wiki 攻略整理成可离线使用的任务方案，在一个侧栏中逐步勾选进度，并把步骤坐标交给现有地图和寻路；任务以“一任务一文件夹”的明文形式持久保存和传播。

**Architecture:** 新增纯领域 crate `cg-tasks`，只负责任务模型、明文格式、文件夹存储、进度和 Wiki HTML 适配器，不访问网络、不绘制界面。`cg-app` 新增独立的任务控制器，负责异步抓取、导航和组合现有地图资料；`cg-ui` 只渲染任务视图模型。任务步骤是地图标记的来源之一，不把步骤复制到现有 `AnnotationStore`，从而让任务内容和自由标记各自独立演进。

**Tech Stack:** Rust 2021、Serde/JSON、`url`、`scraper`、现有 `cg-core::Cell`、`cg-guide::MapCatalog`、egui/eframe、现有 A* 导航。客户端抓取使用 `ureq`，网络代码只在 `cg-app`，CI 不访问真实 Wiki。

---

## 1. 已确定的用户体验

### 1.1 玩家看到的对象

- “任务方案”是界面中的主对象，例如“冰雪牢城任务”。它可以包含多张地图、多个步骤和多个候选坐标。
- “自由标记方案”继续用于采集路线、固定 NPC 和临时路点。它不再是任务攻略的容器。
- 同一时间可以追踪多个任务。侧栏只展开一个主任务，其他已固定任务收起显示进度；切换当前步骤不会改变其他任务的存档。
- 任务进行中，主界面地图只显示已固定且正在追踪的任务标记。当前步骤最醒目，后续步骤降低存在感，已完成步骤默认隐藏。
- 勾选步骤完全由玩家决定。进入地图、走到坐标或重新打开程序都不会自动完成步骤。
- 暂停任务保留进度；完成任务保留完成记录；重新开始需要确认并只清空该任务的当前玩家进度。

### 1.2 三种进入方式使用同一套任务数据

1. **粘贴 Wiki 链接**：后台读取页面，按站点适配器生成预览；玩家修正地图、坐标和步骤后保存。
2. **粘贴论坛明文**：导入 `share.md` 或它末尾的 `heimowan-task` 数据块；打开同一个导入预览，而不是直接写库。
3. **复制任务文件夹**：把整个任务文件夹放进任务库根目录，重新打开任务库后出现；同名、同 ID 和损坏文件分别有明确状态。

手写或编辑攻略通过任务编辑器完成。工具生成的 `share.md` 是可以复制到论坛的产物，不承担本地主数据职责；直接修改该文件不会被静默当成新的主数据，重新生成时以 `task.json` 为准。

### 1.3 坐标行为

- 步骤坐标必须对应已识别地图和地图内的精确格。 “附近”“随机”“范围”仍保留在说明文字里，但没有 `cell`，界面不提供寻路。
- 点击当前游戏地图上的任务坐标，调用现有只读寻路，不控制角色。
- 点击另一张地图的坐标，不启动不可能成功的寻路。工具记住一个待处理目标，并可在后台打开离线地图库中的对应地图；玩家实际进入目标地图后，侧栏出现一次“已到目标地图，前往此步”的按钮。
- 不因为进入目标地图就自动改掉玩家正在走的路线。待处理目标只在玩家再次点击或明确确认后生效。
- 地图编号优先用 `bluecg:map/0/...` 这类稳定目录 ID；文件路径仅作旧数据或未收录地图的备选。导入后地图解析失败时不得换一张同名猜测地图。

## 2. 本地目录与数据边界

```text
<程序所在目录>\
  task_library\
    冰雪牢城任务\
      task.json        # 唯一主数据
      share.md         # 由 task.json 生成，供阅读和 BBS 分享
    树海任务\
      task.json
      share.md
  task_progress.json   # 只属于本机，绝不进入任务文件夹
  task_workspace.json  # 已固定任务、主任务和待到达坐标，只属于本机
  wiki_cache\          # 原始页面缓存，用于诊断和重新解析，不作为可分享任务
```

- 文件夹名是玩家可识别的标题清理后的结果，身份由文件内稳定 `id` 决定。两个同名任务使用 `标题`、`标题 (2)`。
- 禁止空标题、Windows 非法字符、结尾点和空格、保留设备名（`CON`、`NUL`、`COM1` 等）。清理后为空时使用 `task`。文件夹名最多 80 个字符，稳定 ID 不受标题长度影响。
- `task.json` 使用带缩进的 UTF-8 JSON，写入保持固定字段顺序；不保存机器路径、角色名、进度或 HTML 缓存。
- 保存采用“同目录临时文件 → 刷盘 → 替换目标”；Windows 上替换失败恢复旧文件。一个损坏文件夹只产生一条加载问题，不能阻止其他任务显示。
- 第一版不引入图片附件，也不复制 Wiki 原始 HTML 到分享目录。以后确有附件需求再增加 `assets/`，不让第一版为假想需求增加迁移负担。

### 2.1 核心数据

```rust
pub struct TaskGuide {
    pub id: String,                 // task:<created_at>:<suffix>，导入时保留
    pub title: String,
    pub summary: String,
    pub source: TaskSource,
    pub steps: Vec<TaskStep>,
    pub created_at: i64,
    pub updated_at: i64,
}

pub struct TaskSource {
    pub url: Option<String>,        // 仅 http/https 的来源引用
    pub title: String,
    pub captured_at: Option<i64>,
    pub adapter: Option<String>,    // 例如 gamerch-blue-cg:v1
}

pub struct TaskStep {
    pub id: String,                 // step:<guide id>:<n>，更新攻略保留可识别步骤
    pub title: String,
    pub instruction: String,
    pub optional: bool,
    pub targets: Vec<TaskTarget>,
}

pub struct TaskTarget {
    pub id: String,
    pub label: String,
    pub kind: TaskTargetKind,
    pub map_id: Option<String>,     // 首选稳定地图 ID
    pub fallback_path: Option<String>,
    pub map_name: String,
    pub cell: Option<Cell>,         // None 表示不可导航的模糊位置
    pub note: String,
}

pub enum TaskTargetKind { Npc, Location, Item, Monster, Event }
```

第一版只实现顺序步骤和 `optional`。不预埋没有真实攻略样本支持的复杂分支引擎；将来需要分支时，用独立 schema 迁移增加条件边，不改变现有完成状态的含义。

## 3. 界面与职责

### 3.1 右侧任务坞

主窗口顶栏增加始终可用的“任务”入口。它不是地图库专属入口，因为玩家做任务时需要一边看实时地图、一边操作步骤。宽屏时任务坞占用现有右侧栏；紧凑模式沿用右侧抽屉，不让任务栏和自由标记栏同时挤压地图。

任务坞有四个状态：

1. **任务列表**：搜索、固定/取消固定、打开、新建、导入、打开任务文件夹。
2. **任务步骤**：标题、来源入口、进度 `2 / 7`、主步骤、后续步骤和已完成步骤。按钮包括“完成此步”“跳过可选步骤”“撤销”“重新开始”。
3. **导入/编辑预览**：先显示解析摘要和问题，再允许保存。每个问题直接跳到对应步骤；未解决地图不会悄悄保存成可寻路坐标。
4. **导入冲突**：相同 ID 不同内容时显示“更新此任务”“另存为副本”“取消”。默认另存副本，更新需明确确认并说明将保留哪些步骤进度。

### 3.2 任务标记

任务标记由 `cg-app` 临时组合成 `TaskMapMarkerView`，不写入 `annotations`：

```rust
pub struct TaskMapMarkerView {
    pub key: String,                // task:<guide>:<step>:<target>
    pub guide_id: String,
    pub step_id: String,
    pub title: String,
    pub note: String,
    pub cell: Cell,
    pub kind: TaskTargetKind,
    pub priority: TaskMarkerPriority,
    pub color: [u8; 3],
}

pub enum TaskMarkerPriority { Current, Pending, PendingInOtherMap }
```

- 每张地图只计算当前地图上的目标，避免每帧扫描所有步骤的全部坐标。
- 当前步骤与另一任务当前步骤同格时，沿用已验证的错开绘制；点击判定必须使用错开后的中心。
- 任务标记点击发送 `UiAction::NavigateTaskTarget`。控制器检查当前地图 ID、坐标边界和任务状态后才调用现有寻路。
- 自由标记的四类显示开关不控制任务标记；任务坞总开关和每个固定任务的显隐控制它，避免关闭“NPC 标注”后任务关键 NPC 消失。

### 3.3 进度与追踪状态

```rust
pub struct TaskProgressFile { pub schema_version: u32, pub guides: BTreeMap<String, GuideProgress> }
pub struct GuideProgress { pub owners: BTreeMap<String, OwnerProgress> }
pub struct OwnerProgress {
    pub done: BTreeSet<String>,
    pub skipped: BTreeSet<String>,
    pub selected_step: Option<String>,
}
```

第一版 UI 使用 `owner = "default"`，但磁盘格式保留 owner，未来才能增加按角色保存而不重写所有进度文件。当前步骤不单独写入 `done`：默认取第一个未完成且非跳过的步骤；玩家点选其他步骤只更新 `selected_step`。

## 4. 明文分享格式

`task.json` 是规范 JSON。`share.md` 由同一模型生成，前面是给人看的说明，末尾只有一个带围栏的数据块：

````markdown
<!-- 黑魔丸任务分享稿，由工具生成；导入时请保留末尾数据块。 -->
# 冰雪牢城任务

来源：https://example.invalid/wiki/task

## 步骤
### 1. 取得冰之钥匙
在法兰城与管理员对话。

### 2. 进入冰洞
地图：莎莲娜岛 · 东 123，南 45

```heimowan-task
{
  "format": "heimowan-task",
  "schema_version": 1,
  "task": { "...": "完整的 TaskGuide" }
}
```
````

- “复制分享明文”复制整个 Markdown；玩家直接贴在论坛代码块中即可阅读。
- 解析优先提取唯一的 `heimowan-task` 围栏；没有围栏时接受完整 JSON。允许前后有论坛说明，只有多个数据块或字段无效时拒绝。
- `share.md` 中的人类正文不参与反向解析；所有地图、坐标和步骤都从数据块还原，避免正文与结构不一致。
- 导入预览中的文案、坐标或标题修改会生成新任务内容；默认生成新 ID。只有明确“更新已有任务”才保留原 ID。
- 分享格式不含进度、角色、机器路径、缓存、自由标记方案或 Wiki HTML。

## 5. Wiki 链接解析边界

Wiki 页面抓取和站点解析是两个独立单元。抓取器只返回状态、最终 URL、限长后的响应字节、字符集和抓取时间；适配器只接收规范化后的 HTML，从不自行联网。这样离线测试可以覆盖每个站点的页面变化，抓取库替换不影响解析规则。

第一版只接入玩家提供真实样本的站点。适配器注册表按域名和页面模式精确匹配；没有适配器时显示“这个站点尚未支持”，提供“将正文粘贴为草稿”和手动新建，不运行一个声称通用但经常把任务正文误拆成步骤的启发式解析器。

第一个适配器必须是“水蓝魔力攻略 Wiki（Gamerch）”的一个具体任务页样本。实现前收集并保存不少于三个有授权保存的必要测试夹具：普通单页、多地图任务、随机或分支坐标任务。夹具只保留测试所需的结构化节选并记录来源；测试不在线抓取。选择器、步骤拆分和坐标规则只写在适配器内，输出统一 `DraftTaskGuide`。

```rust
pub trait WikiAdapter: Send + Sync {
    fn id(&self) -> &'static str;
    fn matches(&self, url: &Url) -> bool;
    fn parse(&self, page: &WikiPage) -> Result<ParsedTask, WikiParseError>;
}

pub struct ParsedTask {
    pub draft: DraftTaskGuide,
    pub issues: Vec<ImportIssue>,
}
```

解析器不得直接匹配本地地图并创建可寻路目标。它只输出原页面地图名、候选坐标和原文；`cg-app` 用 `MapCatalog` 的编号、繁简名称和已知别名提出解析建议，预览编辑器确认后才有稳定地图 ID。坐标识别至少要求成对坐标语法；单数字、等级、伤害和物品数量不能当成坐标。若地图文件存在，再检查宽高范围。

网络抓取限制为 http/https、最多 5 次重定向、15 秒超时、响应正文最多 2 MiB，拒绝把 `file:` 或响应内容当成代码执行。抓取在后台线程进行，关闭导入窗口可取消显示但不得阻止程序退出。HTML 只用于提取文本和属性，不加载脚本、图片或远程资源。

## 6. 文件结构与依赖方向

```text
crates/cg-tasks/src/
  lib.rs            导出公共 API
  model.rs          TaskGuide、步骤、目标、验证
  storage.rs        扫描、文件夹命名、原子保存、删除
  share.rs          share.md 渲染、围栏提取、明文校验
  progress.rs       独立进度与追踪状态存储
  wiki.rs           WikiAdapter、WikiPage、DraftTaskGuide、ImportIssue
  wiki/gamerch.rs   首个真实站点适配器
crates/cg-app/src/
  tasks.rs          任务库控制器、筛选、编辑草稿、保存和导入冲突
  wiki_fetch.rs     后台 HTTP、大小/超时限制、字符集处理
crates/cg-ui/src/
  task_panel.rs     任务坞列表、步骤、进度、预览编辑器
  task_view.rs      纯展示模型与标记优先级计算
```

依赖只能是 `cg-ui → view model`、`cg-app → cg-tasks/cg-ui/cg-guide`；`cg-tasks` 不依赖 `cg-ui` 或 `cg-app`。当前 `crates/cg-app/src/local_maps.rs` 已超过 1600 行，不把任务控制器追加进去。当前 `crates/cg-ui/src/app.rs` 已超过 2600 行，任务界面放在独立模块并由主界面调用。

## 7. 实施任务

### Task 1: 任务模型、验证与版本边界

**Files:** Create `crates/cg-tasks/Cargo.toml`, `src/lib.rs`, `src/model.rs`; Modify workspace `Cargo.toml`; Test `crates/cg-tasks/tests/model_tests.rs`.

- [ ] 先在测试中构造跨两张地图的任务，断言 JSON 往返后稳定 ID、步骤顺序、可选状态、两个候选坐标和模糊坐标 `None` 完全保留；加入空标题、重复步骤 ID、负数坐标、非 http(s) 来源和未知版本拒绝用例。
- [ ] 运行 `cargo test -p cg-tasks --test model_tests`，确认因 crate/类型不存在失败。
- [ ] 实现不可变意义清楚的模型，`validate()` 返回带步骤和字段位置的领域错误；JSON 解析后先检查 `schema_version == 1`，未知版本保留“由更新版本创建”的拒绝信息，不能默认成空任务。
- [ ] 给 `TaskGuide` 增加 `validate_and_normalize()`：修剪名称、限制标题 120 字、说明 8000 字、备注 4000 字、步骤 500、目标每步 50；ID 只允许 ASCII 字母数字及 `:._-`。
- [ ] 运行 `cargo test -p cg-tasks --test model_tests` 与 `cargo clippy -p cg-tasks --all-targets -- -D warnings`，预期全部通过。

### Task 2: 一任务一文件夹的持久化

**Files:** Create `crates/cg-tasks/src/storage.rs`, `tests/storage_tests.rs`; Modify `src/lib.rs`.

核心入口固定为：

```rust
pub struct TaskLibrary { root: PathBuf, guides: Vec<TaskGuide>, issues: Vec<TaskLoadIssue> }
impl TaskLibrary {
    pub fn load(root: impl Into<PathBuf>) -> Self;
    pub fn guides(&self) -> &[TaskGuide];
    pub fn save_new(&mut self, draft: TaskDraft, now: i64) -> Result<TaskGuide, TaskStoreError>;
    pub fn save_existing(&mut self, guide: TaskGuide) -> Result<SavedLocation, TaskStoreError>;
    pub fn delete_and_recycle(&mut self, id: &str, now: i64) -> Result<(), TaskStoreError>;
}
```

- [ ] 测试 `folder_name("CON") == "_CON"`、非法字符替换、尾点和空格清理、长中文标题安全截断、`树海任务` 第二次保存得到 `树海任务 (2)`；测试重命名后旧目录消失而稳定 ID 不变。
- [ ] 测试在临时根目录保存两个任务并重新 `load`，断言只扫描一级任务文件夹、忽略 `.tmp`，一个损坏 `task.json` 只进入 `issues`，另一个任务仍可读取。
- [ ] 实现标题清理和目录分配。目录名不承担身份解析；扫描以 `task.json` 内容为准。发现重复 ID 时两处都列入问题，禁止任选一个继续保存。
- [ ] 实现原子写：写同目录 `task.json.tmp`、`sync_all`、替换目标；Windows 更新采用目标改名为同目录备份、临时文件改名目标、成功后删备份，失败则恢复。写入失败不得改变内存中的已保存列表。
- [ ] 实现新保存先生成 ID 和 `share.md`，目录或文件创建失败回滚新建目录；删除先二次确认，再把整个任务目录移动到根目录的 `.trash/<folder>-<timestamp>`，启动时清理超过 30 天的回收项。绝不递归删除库根目录或计算得到的父目录。
- [ ] 运行 `cargo test -p cg-tasks --test storage_tests`。测试注入“目标目录无写权限”的替身文件写入器，验证旧内容保持不变。

### Task 3: 明文分享生成与无损导入

**Files:** Create `crates/cg-tasks/src/share.rs`, `tests/share_tests.rs`; Modify `src/storage.rs`（保存时同步生成 `share.md`）。

```rust
pub fn render_share_markdown(guide: &TaskGuide) -> Result<String, ShareError>;
pub fn parse_shared_task(text: &str) -> Result<TaskGuide, ShareError>;
```

- [ ] 先写往返测试：两个步骤、两张地图、一个 `cell: None`、中文引号和换行在 `render_share_markdown → parse_shared_task` 后完全相等；断言生成稿不出现 `done`、`skipped`、角色名或本机数据目录。
- [ ] 写论坛兼容测试：在生成稿前后加入“复制下面这段”、Windows 换行、外层 Markdown 代码围栏和 BOM；解析仍只取唯一的 `heimowan-task` 块。两个数据块必须报错，不能把后一个覆盖前一个。
- [ ] 实现生成器：人类正文从模型固定生成并对 Markdown 标题字符转义；末尾使用一个 `heimowan-task` JSON 围栏。JSON 使用 pretty 输出，不转义中文，正文与数据块之间保留空行。
- [ ] 实现解析器：先限制 UTF-8 字节数 2 MiB，再扫描精确标记围栏，找不到时只接受以 `{` 开始并以 `}` 结束的单个 JSON。解析后调用模型验证，错误信息包含“不是任务分享稿”“版本较新”“第几步缺标题”等可行动原因。
- [ ] 运行 `cargo test -p cg-tasks --test share_tests`。保存同一任务后再次读取，确认 `share.md` 写入 UTF-8 无 BOM。

### Task 4: 进度和任务坞状态与任务内容隔离

**Files:** Create `crates/cg-tasks/src/progress.rs`, `tests/progress_tests.rs`.

```rust
pub struct TaskLocalStore { path: PathBuf, progress: TaskProgressFile, workspace: TaskWorkspace }
impl TaskLocalStore {
    pub fn load(data_dir: &Path) -> Self;
    pub fn complete(&mut self, guide: &TaskGuide, owner: &str, step_id: &str, now: i64) -> Result<(), TaskStoreError>;
    pub fn skip(&mut self, guide: &TaskGuide, owner: &str, step_id: &str, now: i64) -> Result<(), TaskStoreError>;
    pub fn restart(&mut self, guide_id: &str, owner: &str, now: i64) -> Result<(), TaskStoreError>;
    pub fn pin(&mut self, guide_id: &str, pinned: bool, now: i64) -> Result<(), TaskStoreError>;
}
```

- [ ] 测试完成、跳过可选、撤销、重启只改变指定 owner/guide；同一步不能同时在 `done` 和 `skipped`；完成不写进度到 `TaskGuide`，序列化任务与分享稿均无变化。
- [ ] 测试两个 owner 同一任务互不影响；固定两个任务并选择第二个为展开任务后重载 `TaskLocalStore` 仍保持。已完成或被移除的选中步骤回退到第一个未完成非可选步骤。
- [ ] 实现分别写入程序目录的 `task_progress.json` 与 `task_workspace.json` 的原子保存；任一保存失败恢复操作前快照。进度保留一个活动 `owner`，第一版固定为 `default`，界面不展示尚未实现的角色管理。
- [ ] 运行 `cargo test -p cg-tasks --test progress_tests`。

### Task 5: 应用控制器中的任务边界

**Files:** Create `crates/cg-app/src/tasks.rs`; Modify `main.rs`, `controller.rs`（在 `AppController` 增加 `tasks`，以程序目录的 `task_library` 初始化；不修改 `local_maps.rs`）；Test `controller.rs` 的任务模块测试和 `tasks.rs` 单元测试。

```rust
pub(crate) struct TaskState {
    library: TaskLibrary,
    local: TaskLocalStore,
    draft: Option<TaskEditSession>,
    import: Option<ImportSession>,
    message: Option<String>,
}
pub(crate) struct TaskEditSession {
    base_id: Option<String>,
    draft: TaskDraft,
    issues: Vec<ImportIssue>,
    dirty: bool,
}
```

- [ ] 为任务动作定义窄接口 `UiAction::{OpenTasks, CloseTasks, SelectTask, NewTask, EditTask, ImportTaskText, ImportTaskFile, ImportWikiUrl, SaveTaskDraft, CompleteTaskStep, SkipTaskStep, RestartTask, PinTask, NavigateTaskTarget, CopyTaskShare, ExportTaskFolder}`；控制器用穷尽匹配保证遗漏会编译失败。
- [ ] `TaskState` 接受显式 `now` 和临时目录，不读取全局 AppData；测试新建、保存、选择、固定、完成、重启和重新加载都经过同一组动作，避免测试绕过真实边界。
- [ ] 给 `ViewModel` 增加独立 `tasks: TaskView`，包含列表摘要、活动任务、当前步骤、步骤视图、固定状态和待处理跨图目标。UI 不读取 `TaskLibrary` 或文件。
- [ ] 测试应用更新时只替换 exe，不删除已有 `task_library`、`task_progress.json` 或 `task_workspace.json` 的约定；不需要重新导入。
- [ ] 运行 `cargo test -p cg-app tasks --lib` 和 `cargo check -p cg-app`。

### Task 6: 任务坞与手动创建，不依赖游戏

**Files:** Create `crates/cg-ui/src/task_panel.rs`; Modify `cg-ui/src/lib.rs`, `view_model.rs`、`app.rs`（顶栏入口、右侧路由与紧凑抽屉）；Test `task_panel.rs` 的纯函数/状态测试及 `view_model_tests.rs`。

- [ ] 先固定布局行为：宽屏任务坞与现有右侧栏共用宽度；窄屏打开任务时不叠加第二个抽屉；Esc 优先关闭嵌套导入窗口，其次关闭任务坞。顶栏“任务”在未开始检测时仍可打开。
- [ ] 实现空状态“还没有任务方案”，三个主动作“粘贴 Wiki 链接”“粘贴/选择明文”“新建任务”；列表每项显示标题、步骤进度和固定状态。搜索匹配标题、步骤标题和说明，不按隐藏坐标搜索。
- [ ] 实现步骤页：手动完成、跳过可选、撤销、点选后续步骤、重新开始二次确认。当前步骤折叠面板保持展开，已完成步骤折叠；尺寸变化不丢输入。
- [ ] 实现纯展示函数 `ordered_steps(guide, progress)` 和 `next_step`，UI 不自行决定完成或当前步骤。给顺序、已完成、跳过后回退写单测。
- [ ] 运行 `cargo test -p cg-ui --lib task_panel` 与 `cargo test -p cg-app tasks --lib`。手动创建任务即使游戏目录无效、地图文件缺失也能保存和编辑文字。

### Task 7: 可编辑导入预览与明文复制/导入冲突

**Files:** Modify `cg-ui/src/task_panel.rs`、`cg-app/src/tasks.rs`、`controller.rs`、`view_model.rs`; Test controller tasks 与 UI draft reducer。

- [ ] 为导入、Wiki 解析和手工新建共用 `TaskEditSession`。预览标题显示“确认后才会保存”；点击取消不创建目录，点击保存失败保留草稿和所有输入。
- [ ] 实现步骤编辑动作：新增、删除（二次确认）、上移/下移、切换可选、修改标题/说明、为步骤增加目标、修改地图/类型/名称/备注。目标坐标允许“仅文字、不可导航”，精确坐标必须整数且由用户确认。
- [ ] 地图选择先按当前 `MapCatalog` 查稳定 ID；未知名称保留原文并显示问题“尚未识别地图”，不提供导航。若地图宽度存在，坐标越界显示错误并阻止“可寻路”状态。
- [ ] 明文导入使用 `parse_shared_task`；同 ID 内容完全相同显示“已经导入”，同 ID 不同内容进入冲突页；更新确认时比较步骤 ID，保留仍存在步骤的完成状态，新增步骤未完成，删除步骤进度清除。
- [ ] “复制分享明文”调用 `render_share_markdown` 并复制整个文本；保存成功状态明确写“已保存任务文件夹并更新分享稿”。导出文件夹使用系统文件选择器只选择父目录，不覆盖已有同名非任务目录。
- [ ] 加入损坏库文件测试：界面显示加载问题及文件夹名，提供打开文件夹，不提供“全部忽略覆盖”；本机其他任务仍正常操作。

### Task 8: 任务标记与现有地图/寻路整合

**Files:** Create `crates/cg-app/src/task_markers.rs`; Modify `controller.rs`、`view_model.rs`、`map_view.rs`、`app.rs`; Test `task_markers.rs` 和 controller 集成测试。

- [ ] 写纯函数测试：两个固定任务在同一地图各有当前步骤，同格两个目标全部输出；已完成和未固定任务不输出；某步骤有“附近”和精确坐标时只输出精确坐标。
- [ ] 实现 `markers_for_map(&TaskState, map_id, visible, now)`，稳定 key 为任务/步骤/目标 ID，颜色从任务 ID 确定性分配，优先级由固定任务的当前步骤决定。不要在现有个人标记存储中创建镜像。
- [ ] 地图绘制调用现有错开中心和标记命中算法；任务当前步骤使用现有高亮脉冲，后续步骤缩小或降低透明度，工具提示包含任务名、步骤号和方案类型。个人标记与任务标记同格也一起错开，不让一种覆盖另一种。
- [ ] `NavigateTaskTarget` 在控制器内重新检查任务仍固定、步骤未完成、目标是精确坐标、当前地图目录 ID 一致且坐标在地图范围内；全部通过才调用现有寻路入口。UI 的按钮可用性不能作为安全前提。
- [ ] 跨图点击只更新待处理目标并尝试打开地图库对应地图，不调用寻路。地图切换后若 ID 相同，任务坞出现“已到目标地图，前往此步”；用户确认后才清除待处理并导航，取消可以保留目标但不再持续提示。
- [ ] 运行 `cargo test -p cg-app task_markers --lib`、`cargo test -p cg-ui --lib`，再加入一个当前地图切换集成测试，确认进入新图本身不会调用 `RoutePlanner`，点击确认才调用。

### Task 9: 纯 Wiki 解析基础设施与首个适配器

**Files:** Create `crates/cg-tasks/src/wiki.rs`, `src/wiki/gamerch.rs`, `tests/wiki_parser_tests.rs`, `crates/cg-tasks/tests/fixtures/gamerch/*.html`; Modify `Cargo.toml` 增加 `scraper`、`url`。

**进入编码的门槛：** 先由产品负责人提供三个真实任务链接和可保存的必要 HTML 节选，确认站点条款允许这种本地解析测试。没有样本时 Task 5–8 仍可交付，不能猜选择器并声称支持该站点。

```rust
pub struct WikiPage { pub url: String, pub title: String, pub html: String, pub fetched_at: i64 }
pub struct DraftTaskGuide { pub title: String, pub source: TaskSource, pub steps: Vec<TaskDraftStep>, pub issues: Vec<ImportIssue> }
pub struct TaskDraftStep { pub title: String, pub instruction: String, pub optional: bool, pub candidates: Vec<TargetCandidate> }
pub struct TargetCandidate { pub map_name: String, pub label: String, pub kind: TaskTargetKind, pub east: Option<i32>, pub south: Option<i32>, pub source_text: String }
```

- [ ] 先写夹具测试，输入只从仓库 fixture 读取，网络测试单独标记且默认忽略。三个样本分别断言：步骤顺序和正文保留；跨地图标题切换后的坐标归属正确；随机候选和“附近”得到 `east/south = None`，不能被写成可导航整数。
- [ ] `WikiAdapterRegistry::parse(url, page)` 只选择 `matches` 为真的适配器。零个适配器返回“尚未支持这个站点”；多个匹配在构造注册表测试中失败。适配器 panic 不捕获为成功，测试必须暴露。
- [ ] `gamerch.rs` 把 CSS 选择、标题清理、步骤分隔和坐标规则封装为 `GamerchBlueCgV1`，记录 `id = "gamerch-blue-cg:v1"`。只使用文本、链接和明确表格结构；脚本、隐藏元素、样式和图片不进入说明。来源为原始 URL，不把图片里的坐标猜成文字。
- [ ] 解析结果只产生候选：地图名映射、别名消歧、坐标范围验证、保存权限全部留给应用草稿。适配器输出始终经过 `TaskDraft::validate`，任何一条规则失效只形成问题，不创建半成品任务文件夹。
- [ ] 修复样本时先改期望测试再改适配器。新增站点只新增 `src/wiki/<site>.rs`、注册一行和独立 fixture，不改模型、存储、任务坞或寻路代码。

### Task 10: Wiki 异步抓取、预览修订与长期回归

**Files:** Create `crates/cg-app/src/wiki_fetch.rs`, `tests/wiki_fetch_tests.rs`; Modify `cg-app/src/tasks.rs`、`controller.rs`、`main.rs`、`Cargo.toml`; Modify `README.md`、`CHANGELOG.md`。

- [ ] 把网络封装在可替换 `WikiFetcher` 接口后，测试不访问互联网。使用本地受控 HTTP 服务测试 302 上限、超时、正文超过 2 MiB、不支持的 scheme、错误状态和 GB18030 声明；请求后台运行，主界面每帧只 `try_recv`。
- [ ] 实现 `ureq` 抓取：只允许 http/https，限制重定向 5 次、连接/整体超时 15 秒、最多读取 2 MiB，按响应字符集或声明转换为字符串。抓取原始响应的缓存键是 SHA-256(规范化 URL)，缓存写入 `wiki_cache`，从不写任务目录。
- [ ] 粘贴 URL 后先显示“正在读取”，可取消关闭；成功后直接进入同一编辑预览。网络失败保留 URL，提供“重试”“粘贴网页正文作为草稿”“取消”，不把 HTML 原文塞进步骤说明。
- [ ] 给已知任务提供“检查来源更新”：只重新抓取并解析，按步骤和目标键做差异比较，展示新增/修改/移除；玩家确认前不替换本地内容，不修改进度。更新解析建议只作为草稿，仍可拒绝。
- [ ] 记录解析器 ID、规则版本和 fixture 更新日期；CI 运行全部离线夹具。真实站点冒烟测试由人工发布前执行，失败不阻止用户打开已保存任务，只影响重新抓取。
- [ ] README 说明任务库目录、备份/同步、明文传播、进度的本机边界、当前支持的 Wiki 页面和“解析结果需确认”；CHANGELOG 只列实际支持的站点和已验证动作，不宣传“任意 Wiki 一键解析”。

## 8. 交付顺序与验收

### 阶段 A：可以先独立发布

Task 1–8。玩家可以手动创建或从明文导入任务，按多地图步骤记录进度、查看任务标记并点击寻路，复制论坛明文并分享整个任务文件夹。该阶段完全不依赖外网，已经解决本地持久化、分享和游戏内使用。

验收场景：

1. 无游戏连接时创建包含三张地图、五个步骤和两个候选坐标的任务，重启后标题、顺序、坐标不变。
2. 同一任务勾选到第三步后固定第二个任务；切换当前步骤、重启程序、重启任务都只影响应有任务和 owner。
3. 复制生成的论坛正文，删除本机任务后粘贴回来，步骤、地图、坐标、分支文字无损恢复；不恢复任何完成状态。
4. 把任务文件夹复制到另一空数据目录，工具识别为一个任务，分享稿不含本机路径和进度；删除原目录不需修改 JSON。
5. 点击当前地图精确坐标进入现有寻路；点击另一地图坐标不会误导航，进入目标地图后出现确认按钮。
6. 修改或损坏一个任务文件夹，其他任务仍显示；原文件不被自动覆盖。

### 阶段 B：按真实样本逐步开放

Task 9–10。先交付一个站点的三个真实样本，再增加其他适配器。每个适配器独立发布和回退；解析失败时仍可手动编辑草稿。

验收场景：

1. 三个固定夹具解析出确定的步骤、地图归属和候选坐标；普通数字不被当作坐标，模糊位置不可寻路。
2. 断网、站点改版、超时和超大响应都有可恢复提示，不修改已保存任务。
3. 更新同一来源的攻略时先展示差异；确认前任务与进度不变，确认后只保留仍存在步骤的进度。
4. 新增站点不改 `model.rs`、`storage.rs`、`progress.rs`、任务坞或导航测试以外的应用逻辑。

## 9. 维护规则

- 每次存储格式改变都提升明确 `schema_version` 并提供从上一版读取的纯迁移函数；迁移先写同目录备份，不能读取的新版本只提示升级工具，不用空对象覆盖。
- 任务主数据、生成分享稿和本机进度始终分开。任何分享 API 只接收 `TaskGuide`，类型上拿不到进度与工作区。
- 测试时钟和目录显式传入领域 API；控制器测试使用临时目录，不在 `%APPDATA%` 产生状态；任务数据只写程序目录，旧 APPDATA 文件仅允许只读迁移。
- 网络、HTML、地图目录和 UI 四层独立测试。只有控制器集成测试同时使用真实存储和假游戏地图，不 mock 核心数据结构。
- 不在第一版加入云同步、账号、在线任务市场、自动执行游戏操作、Wiki 自动拆词的复杂分支引擎或通用自然语言解析。它们都不能替代已经完成的本地任务、明确进度、明文传播与用户确认。
