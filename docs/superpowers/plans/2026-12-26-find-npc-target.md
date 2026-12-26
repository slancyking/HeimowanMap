# Find NPC Target Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 在当前实时地图中按名称预约一个 NPC，命中后自动导航到最近的同名目标，并只发出一次声音、任务栏、卡片和地图高亮提醒。

**Architecture:** `cg-app::npc_finder::NpcFinder` 是无界面依赖的纯状态机。`AppController` 把实时 NPC、角色位置、地图和路线接入状态机，并向 `cg-ui` 输出只读 `NpcFinderView`。界面只负责输入确认和绘制；桌面层监听通知序列号并执行一次系统提示音及任务栏注意请求。

**Tech Stack:** Rust、egui/eframe、Windows user32 `MessageBeep`、现有 `cg-route::RoutePlanner` 与中文繁简转换。

---

## 文件边界

- Create `crates/cg-app/src/npc_finder.rs`：名称规范化、精确匹配、最近目标、锁定提醒、地图切换和通知序号。
- Modify `crates/cg-app/src/main.rs`：声明模块、监听通知序号、调用 Windows 提示音。
- Modify `crates/cg-app/src/controller.rs`：接入实时 NPC、自动导航、View Model 和 UI Action。
- Modify `crates/cg-settings/src/lib.rs`：保存“找到 NPC 时播放提示音”，默认开启。
- Modify `crates/cg-ui/src/view_model.rs`：新增只读状态、通知动作及开关动作。
- Create `crates/cg-ui/src/npc_finder_ui.rs`：底部入口、输入确认、搜索/发现浮层和地图光圈。
- Modify `crates/cg-ui/src/app.rs`：接入底部按钮、前景遮挡、弹层与光圈。
- Modify `crates/cg-ui/src/lib.rs`：导出新 UI 模块。
- Modify `crates/cg-app/Cargo.toml`：为 Windows 启用 `Win32_System_Diagnostics_Debug`。
- Modify `USER_GUIDE.md`、`crates/cg-ui/src/app.rs` 内置说明：补充操作说明。

## Task 1: 纯寻找状态机

- [ ] **Step 1: 写失败测试**

在 `crates/cg-app/src/npc_finder.rs` 底部先写以下测试，`normalize_name`、`NpcFinder` API 暂时不存在，测试必须编译失败。

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use cg_adapter_api::Npc;

    fn npc(name: &str, east: i32, south: i32) -> Npc {
        Npc { east, south, name: name.into(), unit_id: 0, model_id: 0 }
    }

    #[test]
    fn exact_name_matching_normalizes_script_width_case_and_edge_spaces() {
        assert_eq!(normalize_name("  倉庫管理員  "), normalize_name("仓库管理员"));
        assert_eq!(normalize_name("ＮＰＣ　Ａ"), "npc a");
        assert_ne!(normalize_name("仓库管理员"), normalize_name("仓库管理员助手"));
    }

    #[test]
    fn first_match_latches_nearest_npc_and_notifies_once() {
        let mut finder = NpcFinder::default();
        assert!(finder.start("仓库管理员", r"map\0\100.dat"));
        assert!(finder.observe(
            &[npc("仓库管理员", 8, 2), npc("仓库管理员", 3, 1)],
            Some(Cell::new(0, 0)),
        ));
        assert_eq!(finder.notification_serial(), 1);
        assert_eq!(finder.found().unwrap().cell, Cell::new(3, 1));
        assert_eq!(finder.found().unwrap().matching_count, 2);
        assert!(!finder.observe(&[], Some(Cell::new(0, 0))));
        assert_eq!(finder.notification_serial(), 1);
        assert!(finder.found().is_some());
    }

    #[test]
    fn map_change_stops_search_but_keeps_a_latched_find_until_dismissed() {
        let mut finder = NpcFinder::default();
        finder.start("医师", "map-a");
        finder.map_available(Some("map-b"));
        assert!(finder.searching() == false);
        assert_eq!(finder.notice(), Some(&NpcFinderNotice::MapChanged { target_name: "医师".into() }));
        finder.dismiss();

        finder.start("医师", "map-a");
        finder.observe(&[npc("医师", 4, 5)], Some(Cell::new(0, 0)));
        finder.map_available(Some("map-b"));
        assert!(finder.found().is_some());
    }
}
```

- [ ] **Step 2: 运行测试确认红灯**

Run: `cargo test -p cg-app npc_finder --lib`

Expected: 编译失败，提示 `normalize_name` 和 `NpcFinder` 尚未定义。

- [ ] **Step 3: 实现最小状态机**

在 `npc_finder.rs` 定义以下公开接口；字段保持私有。

```rust
use cg_adapter_api::Npc;
use cg_core::chinese::{convert, ChineseScript};
use cg_core::Cell;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NpcFinderNotice {
    MapChanged { target_name: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoundNpc {
    pub name: String,
    pub cell: Cell,
    pub matching_count: usize,
}

#[derive(Default)]
pub struct NpcFinder {
    session: Option<Session>,
    notice: Option<NpcFinderNotice>,
    notification_serial: u64,
}

impl NpcFinder {
    pub fn start(&mut self, name: &str, map_key: &str) -> bool {
        let normalized_name = normalize_name(name);
        if normalized_name.is_empty() || map_key.is_empty() {
            return false;
        }
        self.notice = None;
        self.session = Some(Session {
            map_key: map_key.to_owned(),
            target_name: name.trim().to_owned(),
            normalized_name,
            found: None,
        });
        true
    }

    pub fn observe(&mut self, npcs: &[Npc], player: Option<Cell>) -> bool {
        let Some(session) = self.session.as_mut() else { return false };
        if session.found.is_some() {
            return false;
        }
        let mut matches = npcs.iter().filter(|npc| {
            normalize_name(&npc.name) == session.normalized_name
        });
        let Some(first) = matches.next() else { return false };
        let mut selected = first;
        let mut selected_distance = distance_key(first, player);
        let mut count = 1;
        for npc in matches {
            count += 1;
            let key = distance_key(npc, player);
            if key < selected_distance {
                selected = npc;
                selected_distance = key;
            }
        }
        session.found = Some(FoundNpc {
            name: selected.name.clone(),
            cell: Cell::new(selected.east, selected.south),
            matching_count: count,
        });
        self.notification_serial += 1;
        true
    }

    pub fn searching(&self) -> bool {
        self.session.as_ref().is_some_and(|session| session.found.is_none())
    }

    pub fn found(&self) -> Option<&FoundNpc> {
        self.session.as_ref().and_then(|session| session.found.as_ref())
    }

    pub fn target_name(&self) -> Option<&str> {
        self.session.as_ref().map(|session| session.target_name.as_str())
    }

    pub fn map_matches(&self, path: &str) -> bool {
        self.session.as_ref().is_some_and(|session| session.map_key.eq_ignore_ascii_case(path))
    }

    pub fn map_available(&mut self, current_map: Option<&str>) {
        let Some(path) = current_map else { return };
        let Some(session) = self.session.as_ref() else { return };
        if session.found.is_none() && !session.map_key.eq_ignore_ascii_case(path) {
            let target_name = session.target_name.clone();
            self.session = None;
            self.notice = Some(NpcFinderNotice::MapChanged { target_name });
        }
    }

    pub fn notice(&self) -> Option<&NpcFinderNotice> { self.notice.as_ref() }
    pub fn notification_serial(&self) -> u64 { self.notification_serial }
    pub fn dismiss(&mut self) { self.session = None; self.notice = None; }
    pub fn reset_session(&mut self) { self.session = None; self.notice = None; }
}

fn distance_key(npc: &Npc, player: Option<Cell>) -> (i64, i32, i32, &str) {
    let distance = player.map_or(i64::MAX, |player| {
        let east = i64::from(npc.east - player.east);
        let south = i64::from(npc.south - player.south);
        east * east + south * south
    });
    (distance, npc.south, npc.east, npc.name.as_str())
}

pub fn normalize_name(name: &str) -> String {
    let simplified = convert(name.trim(), ChineseScript::Traditional, ChineseScript::Simplified);
    simplified.chars().flat_map(|ch| {
        let mapped = match ch {
            '\u{3000}' => ' ',
            '\u{FF01}'..='\u{FF5E}' => char::from_u32(ch as u32 - 0xFEE0).unwrap_or(ch),
            _ => ch,
        };
        mapped.to_lowercase()
    }).collect()
}
```

- [ ] **Step 4: 运行纯状态机测试**

Run: `cargo test -p cg-app npc_finder --lib`

Expected: 3 个测试通过。

- [ ] **Step 5: 提交状态机**

```powershell
git add -- crates/cg-app/src/npc_finder.rs
git commit -m "feat: add NPC finder state machine"
```

## Task 2: 提示音设置

- [ ] **Step 1: 写失败测试**

在 `crates/cg-settings/src/lib.rs` 添加测试模块，验证旧设置缺少字段时默认开启，并验证关闭值可持久化。

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn npc_finder_sound_defaults_on_and_round_trips() {
        let legacy = decode_settings(r#"{"dark_mode":false}"#).unwrap();
        assert!(legacy.npc_finder_sound);
        let mut changed = Settings::default();
        changed.npc_finder_sound = false;
        let encoded = serde_json::to_string(&changed).unwrap();
        assert!(!decode_settings(&encoded).unwrap().npc_finder_sound);
    }
}
```

Run: `cargo test -p cg-settings npc_finder_sound --lib`

Expected: 编译失败，`npc_finder_sound` 不存在。

- [ ] **Step 2: 添加设置字段**

在 `Settings` 结构加入 `pub npc_finder_sound: bool`，在 `Settings::default()` 设为 `true`。保留结构级 `#[serde(default)]`，确保旧设置缺少该字段时使用默认值。

- [ ] **Step 3: 运行设置测试**

Run: `cargo test -p cg-settings --lib`

Expected: 全部通过。

- [ ] **Step 4: 提交设置**

```powershell
git add -- crates/cg-settings/src/lib.rs
git commit -m "feat: persist NPC finder sound preference"
```

## Task 3: View Model 与控制器接线

- [ ] **Step 1: 定义只读 View Model**

在 `crates/cg-ui/src/view_model.rs` 添加：

```rust
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum NpcFinderViewState {
    #[default]
    Hidden,
    Searching { target_name: String, paused: bool },
    Found {
        target_name: String,
        matched_name: String,
        cell: Cell,
        matching_count: usize,
        map_available: bool,
        navigating: bool,
        remaining_steps: Option<usize>,
    },
    Notice { target_name: String },
}

#[derive(Clone, Debug, Default)]
pub struct NpcFinderView {
    pub state: NpcFinderViewState,
    pub sound_enabled: bool,
    pub available_names: Vec<String>,
}

impl NpcFinderView {
    pub fn target_name(&self) -> Option<&str> {
        match &self.state {
            NpcFinderViewState::Hidden => None,
            NpcFinderViewState::Searching { target_name, .. }
            | NpcFinderViewState::Found { target_name, .. }
            | NpcFinderViewState::Notice { target_name } => Some(target_name),
        }
    }

    pub fn overlays_map(&self) -> bool {
        !matches!(self.state, NpcFinderViewState::Hidden)
    }
}
```

在 `ViewModel` 增加 `pub npc_finder: NpcFinderView`。在 `UiAction` 增加：

```rust
StartNpcFinder { name: String },
DismissNpcFinder,
NavigateNpcFinder,
SetNpcFinderSound(bool),
```

- [ ] **Step 2: 接入控制器字段和动作**

在 `crates/cg-app/src/main.rs` 添加 `mod npc_finder;`。在 `AppController` 增加 `npc_finder: NpcFinder`，构造器用 `Default::default()`。

`apply` 中实现：

```rust
UiAction::StartNpcFinder { name } => {
    if self.npc_supported() {
        if let Some(path) = self.tracker.visible_map_path().map(str::to_owned) {
            if self.npc_finder.start(&name, &path) {
                self.last_poll = None;
            }
        }
    }
}
UiAction::DismissNpcFinder => self.npc_finder.dismiss(),
UiAction::NavigateNpcFinder => {
    if let Some(cell) = self.npc_finder.found().map(|found| found.cell) {
        if self.tracker.visible_map_path().is_some_and(|path| self.npc_finder.map_matches(path)) {
            self.start_npc_finder_navigation(cell);
        }
    }
}
UiAction::SetNpcFinderSound(enabled) => {
    self.settings.npc_finder_sound = enabled;
    self.save_settings();
}
```

新增辅助函数：

```rust
fn start_npc_finder_navigation(&mut self, cell: Cell) {
    self.automatic_target = false;
    self.tracker.select_item(Some(format!("npc-finder:{}:{}", cell.east, cell.south)));
    self.selected_cell = Some(cell);
    self.tracker.set_target(Some(cell));
    self.rebuild_route();
}
```

`UiAction::Start` 与 `UiAction::Stop` 调用 `self.npc_finder.reset_session()`。手动导航动作不清除寻找目标。

- [ ] **Step 3: 接入轮询和自动导航**

`poll` 读取快照时把 `include_npcs` 改为 `self.settings.npc_visible || self.npc_finder.searching()`。

在 `tracker.observe_with_memory_login` 之后调用 `self.npc_finder.map_available(self.tracker.visible_map_path())`。在线且已赋值 `self.snapshot` 后、最终 `rebuild_route()` 前调用：

```rust
if self.npc_finder.observe(&self.snapshot.npcs, self.snapshot.player) {
    if let Some(cell) = self.npc_finder.found().map(|found| found.cell) {
        self.start_npc_finder_navigation(cell);
    }
}
```

`CancelNavigation` 不清除 `npc_finder`，所以取消路线后提醒仍锁定。

- [ ] **Step 4: 构造 View Model**

新增 `npc_finder_view(&self) -> NpcFinderView`：

- `available_names` 从 `self.snapshot.npcs` 取名称，经 `self.game_text` 转换并按出现顺序去重。
- 正在寻找时，`paused` 为连接不是 `Online` 或没有当前地图场景。
- 已找到时，`map_available` 比较当前可见地图和寻找会话地图；`navigating` 要求 `tracker.target()==Some(cell)` 且 `route.is_some()`；`remaining_steps` 取 `route.path.len().saturating_sub(1)`。
- `Notice::MapChanged` 输出 `NpcFinderViewState::Notice { target_name }`，界面负责本地化文字。
- `sound_enabled` 取 `settings.npc_finder_sound`。

增加桌面层 getter：

```rust
pub fn npc_finder_notification_serial(&self) -> u64 {
    self.npc_finder.notification_serial()
}

pub fn npc_finder_sound_enabled(&self) -> bool {
    self.settings.npc_finder_sound
}
```

在现有 `view_model()` 返回结构填入 `npc_finder`。

- [ ] **Step 5: 添加控制器测试并运行**

在 `controller.rs` 测试模块加入一个从 `tracker.start/observe` 建立在线地图、设置 `snapshot.npcs`、点击 `StartNpcFinder` 的测试，断言：

```rust
controller.apply(UiAction::StartNpcFinder { name: "仓库管理员".into() });
controller.snapshot.npcs = vec![/* 两个同名 NPC，一个更近 */];
controller.advance_npc_finder_for_test();
assert_eq!(controller.tracker.target(), Some(nearest));
assert_eq!(controller.npc_finder_notification_serial(), 1);
controller.apply(UiAction::CancelNavigation);
assert!(controller.view_model().npc_finder.state_is_found());
controller.apply(UiAction::DismissNpcFinder);
assert!(matches!(controller.view_model().npc_finder.state, NpcFinderViewState::Hidden));
```

为 View state 增加 `state_is_found()` 小辅助函数或直接用 `matches!`。测试不能依赖真实游戏进程。

Run: `cargo test -p cg-app --lib`

Expected: 原有测试和新增测试通过。

- [ ] **Step 6: 提交控制器接线**

```powershell
git add -- crates/cg-ui/src/view_model.rs crates/cg-app/src/controller.rs crates/cg-app/src/main.rs
git commit -m "feat: connect NPC finder to live navigation"
```

## Task 4: 输入、确认和锁定提醒界面

- [ ] **Step 1: 创建界面辅助模块**

创建 `crates/cg-ui/src/npc_finder_ui.rs` 并在 `lib.rs` 导出。定义：

```rust
#[derive(Default)]
pub(crate) struct NpcFinderUi {
    pub open: bool,
    pub input: String,
    pub confirming: bool,
    pub error: Option<String>,
}
```

实现四个职责明确的方法，由 `MapperUi` 持有并在 `app.rs` 调用：

- `open(view)`：打开输入浮层；已有寻找目标时预填输入并回到输入阶段。
- `input_popup(...)`：输入框、候选名称、错误提示、“继续”和关闭按钮。
- `confirm_popup(...)`：显示目标名称、三条匹配规则、“返回修改”和“开始寻找”。
- `status_overlay(...)`：绘制正在寻找、已找到、切换地图提示及其按钮。

候选只显示 `view.npc_finder.available_names` 中与当前输入包含匹配的前 5 项；点击候选会填入完整名称并直接进入确认。任意自由输入仍可进入确认。

状态浮层使用 `egui::Area`：

```rust
egui::Area::new(Id::new("npc-finder-status"))
    .order(egui::Order::Foreground)
    .pivot(Align2::CENTER_BOTTOM)
    .fixed_pos(pos2(canvas.center().x, dock_top - 8.0))
    .constrain_to(canvas)
```

“正在找”按钮产生 `DismissNpcFinder`；已找到但 `navigating == false && map_available` 时显示“重新导航”并产生 `NavigateNpcFinder`；“知道了”只产生 `DismissNpcFinder`。地图切换提示也由关闭按钮产生 `DismissNpcFinder`。

- [ ] **Step 2: 接入底部“找人”按钮**

在 `MapperUi` 字段与 `Default` 加入 `npc_finder: NpcFinderUi`。把 `COMPACT_MAP_DOCK_WIDTH` 调整为足够容纳新按钮的宽度，并在 `compact_map_tools_overlay` 的“NPC”后加入：

```rust
let finder_active = view.npc_finder.overlays_map();
if ui.add_enabled(
    view.npc_supported && view.scene.is_some(),
    egui::Button::new(self.t("找人")).selected(finder_active || self.npc_finder.open),
).on_hover_text(self.t("按名称寻找当前地图的 NPC")).clicked() {
    self.npc_finder.open(view);
}
```

没有场景时悬停说明“开始读取当前地图后可用”。

- [ ] **Step 3: 绘制输入与确认浮层**

在 `central_map` 已算出 `dock_rect` 后绘制输入/确认浮层，位置锚定工具条上方。输入框获得焦点，Enter 在输入阶段只进入确认，在确认阶段才发送 `StartNpcFinder`；Esc 在确认阶段返回修改，在输入阶段关闭。

开始寻找发送动作后关闭浮层并清空错误。点击浮层外关闭但不发送动作。

- [ ] **Step 4: 防止穿透地图**

将状态浮层和输入浮层的实际 `Rect` 纳入 `pointer_on_map_chrome`，并在悬停格计算与滚轮缩放中排除这些矩形。浮层上点击不能改变 `hover_cell`、触发 `Navigate`、拖动地图或缩放。

- [ ] **Step 5: 提交界面浮层**

```powershell
git add -- crates/cg-ui/src/npc_finder_ui.rs crates/cg-ui/src/lib.rs crates/cg-ui/src/app.rs
git commit -m "feat: add NPC finder search and confirmation UI"
```

## Task 5: 地图光圈、动画与已有提示优先级

- [ ] **Step 1: 高亮锁定目标**

在 `central_map` 绘制 NPC 后、玩家前，根据 `NpcFinderViewState::Found { cell, map_available: true, .. }` 绘制脉冲光圈：

```rust
let phase = (self.blink_epoch.elapsed().as_secs_f32() % 1.0).min(1.0);
let radius = 11.0 + phase * 12.0;
let alpha = (220.0 * (1.0 - phase) + 35.0) as u8;
painter.circle_stroke(
    to_screen(cell),
    radius,
    Stroke::new(3.0, Color32::from_rgba_unmultiplied(
        theme.selection.r(), theme.selection.g(), theme.selection.b(), alpha,
    )),
);
```

该绘制不依赖 `view.npc_visible`，所以隐藏普通 NPC 时仍只显示目标的特殊光圈。

- [ ] **Step 2: 请求动画重绘并处理遮挡**

`MapperUi::show` 在 `NpcFinderViewState::Found { map_available: true, .. }` 时每 40ms 请求重绘。当 `view.npc_finder.overlays_map()` 为真时隐藏原有楼梯附近提示，避免与寻找提示或锁定提醒重叠。

在无地图场景分支也绘制 `Searching { paused: true }` 或已找到提醒，使短暂登录等待期间仍能看到目标。

- [ ] **Step 3: 构建 UI 并运行测试**

Run: `cargo test -p cg-ui --lib`

Expected: 全部通过，包含现有紧凑布局、提示条宽度和地图命中测试。

- [ ] **Step 4: 提交地图表现**

```powershell
git add -- crates/cg-ui/src/app.rs crates/cg-ui/src/npc_finder_ui.rs
git commit -m "feat: highlight found NPC and lock reminder state"
```

## Task 6: 一次性系统提示音和任务栏注意

- [ ] **Step 1: 增加 Windows API feature**

在 `crates/cg-app/Cargo.toml` 的 Windows 依赖 features 加入 `Win32_System_Diagnostics_Debug`。

- [ ] **Step 2: 监听通知序号**

在 `DesktopApp` 增加 `applied_npc_notification_serial: u64`，构造时读取 controller 当前序号。`logic` 每次轮询后执行：

```rust
let serial = self.controller.npc_finder_notification_serial();
if serial != self.applied_npc_notification_serial {
    self.applied_npc_notification_serial = serial;
    ctx.send_viewport_cmd(ViewportCommand::RequestUserAttention(
        egui::UserAttentionType::Informational,
    ));
    if self.controller.npc_finder_sound_enabled() {
        notify_npc_found();
    }
}
```

新增平台函数：

```rust
fn notify_npc_found() {
    #[cfg(windows)]
    unsafe {
        windows_sys::Win32::System::Diagnostics::Debug::MessageBeep(
            windows_sys::Win32::UI::WindowsAndMessaging::MB_ICONASTERISK,
        );
    }
}
```

非 Windows 平台函数体为空。忽略 `MessageBeep` 返回值，不因系统声音不可用阻断界面。

- [ ] **Step 3: 设置界面开关**

在 `settings_modal` 加入“找到 NPC 时播放提示音”复选框，修改时发送 `UiAction::SetNpcFinderSound`，并说明关闭后卡片、光圈和任务栏提醒仍保留。

- [ ] **Step 4: 构建并运行相关测试**

Run: `cargo test -p cg-settings -p cg-app -p cg-ui --lib`

Expected: 全部通过。

- [ ] **Step 5: 提交通知**

```powershell
git add -- crates/cg-app/Cargo.toml crates/cg-app/src/main.rs crates/cg-ui/src/app.rs
git commit -m "feat: notify once when target NPC is found"
```

## Task 7: 文档与完整验证

- [ ] **Step 1: 更新用户文档**

在 `USER_GUIDE.md` 的实时地图与寻路章节增加“寻找 NPC”小节，说明入口、确认规则、自动接管导航、锁定提醒、重新导航、提示音开关及地图切换规则。同步更新 `crates/cg-ui/src/app.rs` 内置《使用说明》的“导航与提示”文本。

- [ ] **Step 2: 运行格式与静态检查**

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
```

Expected: 两条命令退出码均为 0。

- [ ] **Step 3: 运行完整测试**

```powershell
cargo test --workspace
```

Expected: 全部测试通过。

- [ ] **Step 4: 检查工作区只包含预期改动**

```powershell
git status --short
git diff --check
git diff --stat
```

Expected: 不包含用户原有的 `README.md` 本地改动与未跟踪 `packaging/publish-release.ps1`；没有空白错误。

- [ ] **Step 5: 提交文档**

```powershell
git add -- USER_GUIDE.md crates/cg-ui/src/app.rs
git commit -m "docs: explain how to find an NPC"
```
