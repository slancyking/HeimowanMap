//! Original egui presentation layer.

use crate::exploration::{paint_sight, paint_trail, TrailPanel};
use crate::icon_cache::GatheringIconCache;
use crate::map_view::{
    annotation_color, annotation_glyph, annotation_kind_label, gathering_tooltip_text,
    hovered_saved_route, overlapping_marker_centers, paint_annotation_marker, paint_saved_route,
    route_style_color, saved_route_tooltip_text, teleport_tooltip_text, MapLibraryUi,
};
use crate::npc_finder_ui::{
    paint_found_target, show_search_popup, show_status_overlay, NpcFinderUi,
};
use crate::task_panel::TaskPanelUi;
use crate::theme::{legend_swatch, Theme};
use crate::view_model::{
    direction_arrow, gathering_skill_label, map_file_name, ConnectionStatus, GatheringAreaView,
    GatheringItemView, GatheringLocationView, GatheringPointView, GatheringSourceView,
    MapRouteView, MapScene, StairPoint, UiAction, ViewModel,
};
use cg_clues::parse_coordinate;
use cg_core::chinese::{ui_text, ChineseScript};
use cg_core::{Cell, ClientKind};
use cg_guide::{AnnotationKind, CoordinatePrecision, MarkerOrigin, RouteDirection, RouteStyle};
use cg_map::{MarkerKind, TeleportGroup};
use cg_settings::UpdateSource;
use eframe::egui::{
    self, pos2, vec2, Align2, Color32, FontData, FontDefinitions, FontFamily, Id, Key, Pos2, Rect,
    RichText, Sense, Shape, Stroke, TextureHandle, TextureOptions, Vec2,
};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const DEFAULT_WINDOW_SIZE: [f32; 2] = [640.0, 500.0];
pub const MIN_WINDOW_SIZE: [f32; 2] = [520.0, 360.0];
pub const WINDOW_LAYOUT_VERSION: u8 = 1;

const COMPACT_DRAWER_MIN_WIDTH: f32 = 200.0;
const COMPACT_DRAWER_MAX_WIDTH: f32 = 256.0;
const WINDOW_PICKER_CHROME_HEIGHT: f32 = 104.0;
const COMPACT_MAP_DOCK_HEIGHT: f32 = 33.0;
const COMPACT_MAP_DOCK_WIDTH: f32 = 480.0;
const STAIR_GUIDANCE_LABEL: &str = "楼梯指引";
const STAIR_GUIDANCE_HINT: &str =
    "靠近楼梯、洞口或传送点时显示方向和距离，点击提示条可导航。\n关闭指引后仍显示地图标记。";
const COMPACT_MAP_LEGEND_WIDTH: f32 = 236.0;
const GATHERING_SOURCE_FORUM_URL: &str =
    "https://www.bluecg.net/forum.php?mod=viewthread&tid=238653&extra=page%3D2";
const GATHERING_SOURCE_WIKI_URL: &str =
    "https://wiki.biligame.com/bluecg/%E7%8B%A9%E7%8C%8E%E8%B0%83%E6%9F%A5";
const CONTACT_QQ: &str = "119985151";
const CONTACT_WECHAT: &str = "heitong2008";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GamePeriod {
    Dawn,
    Day,
    Dusk,
    Night,
}

impl GamePeriod {
    const fn label(self) -> &'static str {
        match self {
            Self::Dawn => "清晨",
            Self::Day => "白天",
            Self::Dusk => "黄昏",
            Self::Night => "夜晚",
        }
    }

    const fn next(self) -> Self {
        match self {
            Self::Dawn => Self::Day,
            Self::Day => Self::Dusk,
            Self::Dusk => Self::Night,
            Self::Night => Self::Dawn,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct GameTimeInfo {
    period: GamePeriod,
    remaining_seconds: u32,
    next_period: GamePeriod,
    next_transition_minute: u32,
}

impl GameTimeInfo {
    fn next_transition_label(self) -> String {
        format!(
            "{:02}:{:02}",
            self.next_transition_minute / 60,
            self.next_transition_minute % 60
        )
    }

    fn display_label(self) -> String {
        format!(
            "{} · 剩余 {}分{}秒",
            self.period.label(),
            self.remaining_seconds / 60,
            self.remaining_seconds % 60
        )
    }
}

fn game_time_at_unix(unix_seconds: u64) -> GameTimeInfo {
    const UTC8_OFFSET_SECONDS: u64 = 8 * 60 * 60;
    const CYCLE_SECONDS: u64 = 2 * 60 * 60;
    let utc8_second_of_day = unix_seconds
        .wrapping_add(UTC8_OFFSET_SECONDS)
        .rem_euclid(24 * 60 * 60);
    let cycle = utc8_second_of_day % CYCLE_SECONDS;
    let (period, remaining_seconds) = if cycle < 2 * 60 {
        (GamePeriod::Dawn, 2 * 60 - cycle)
    } else if cycle < 47 * 60 {
        (GamePeriod::Day, 47 * 60 - cycle)
    } else if cycle < 62 * 60 {
        (GamePeriod::Dusk, 62 * 60 - cycle)
    } else if cycle < 107 * 60 {
        (GamePeriod::Night, 107 * 60 - cycle)
    } else {
        // The final Dawn segment crosses the even-hour cycle boundary.
        (GamePeriod::Dawn, CYCLE_SECONDS + 2 * 60 - cycle)
    };
    let next_second_of_day = (utc8_second_of_day + remaining_seconds).rem_euclid(24 * 60 * 60);
    GameTimeInfo {
        period,
        remaining_seconds: remaining_seconds as u32,
        next_period: period.next(),
        next_transition_minute: (next_second_of_day / 60) as u32,
    }
}

fn current_game_time() -> GameTimeInfo {
    let unix_seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    game_time_at_unix(unix_seconds)
}

fn game_period_color(period: GamePeriod, theme: &Theme) -> Color32 {
    match (period, theme.dark) {
        (GamePeriod::Dawn, false) => Color32::from_rgb(35, 125, 139),
        (GamePeriod::Dawn, true) => Color32::from_rgb(111, 202, 211),
        (GamePeriod::Day, false) => Color32::from_rgb(139, 88, 0),
        (GamePeriod::Day, true) => Color32::from_rgb(247, 203, 92),
        (GamePeriod::Dusk, false) => Color32::from_rgb(186, 84, 36),
        (GamePeriod::Dusk, true) => Color32::from_rgb(244, 146, 91),
        (GamePeriod::Night, false) => Color32::from_rgb(76, 88, 171),
        (GamePeriod::Night, true) => Color32::from_rgb(158, 173, 246),
    }
}

const GUIDE_SECTIONS: [(&str, &str); 8] = [
    (
        "快速开始",
        "1. 当前版本仅支持水蓝魔力（BlueCG）。在顶部“游戏窗口”中选择要读取的窗口。\n2. 助手会从所选窗口对应的 bluecg.exe 自动识别并保存游戏目录。若未识别，可在“设置”中点击“选择文件夹…”，选择包含 bluecg.exe 和 map 文件夹的游戏根目录。\n3. 联机迷宫探索默认开启，需要水蓝版官方发行包，无需登录。进入迷宫并通过发行版验证后，助手会在后台共享地形、楼梯和跳转点，并发送角色名统计贡献。不想参与时，请先在“设置 → 联机迷宫探索”中关闭共享。\n4. 点击“开始读取”。助手只读游戏数据，不会操作角色。探索时地图会逐步补全，底栏显示角色位置和世界时段倒计时，宽度足够时还会显示地图文件名。",
    ),
    (
        "导航与提示",
        "• 双击地图目标格；或单击楼梯、出口、传送点、NPC、精确采集坐标、道具坐标和玩家标注即可导航。\n• 按 Ctrl+Q 打开“坐标定位”，支持 123 123、123,123、全角数字，也能直接粘贴“NPC(561,387)”这类攻略片段。按 Esc 取消导航。\n• 蓝色实线表示已探明的路线，空心圆标出部分转弯。找不到完整的已探明通路时，经过未知区域的路线会整条显示为红色虚线。\n• 打开“视界”，金色虚线框会随角色移动，标出四向各 17 格的范围。\n• 点击“轨迹”从脚下开始记录，粉紫色线表示走过的路。换图后分别保留，回来可接着走。再点“轨迹”可隐藏、暂停或清空本图。停止读取会清空全部轨迹。\n• 外框标出整张地图的范围，包括未探索区域。点击地图上方的缩放百分比可恢复 100%，查看角色在全图中的位置。鼠标停在长地图名上可查看全名。放大拖动后重新开启“跟随”，视图会移回角色位置。\n• 路线严格遵守当前真实通行模型；不可寻路目标保持“模糊方向”与红色虚线，不会放宽碰撞强行画成蓝色实线。\n• 地图和右侧“道具”列表默认显示附近的宝箱和掉落物，点击标记即可导航。可在设置中关闭“显示地面物品”。\n• 点击底部“找NPC”，输入关键词即可查找名称包含该词的 NPC。勾选“完整匹配”可限定全名。换图后继续寻找，首次发现时提醒并导航到最近的匹配目标。目标移动时路线随之更新。\n• 默认在目标消失时保留远处的最后位置。距离该位置 5 格以内仍看不到目标时，立即清除旧路线并按原条件重找。勾选“持续寻找”后，任何距离都要连续 3 次有效读取未见原目标才会重找。重新找到时保留手动路线。点击“知道了”只收起提醒，点击“停止寻找”才会结束寻找。\n• BlueCG 的传送点会按静态出口图显示目标地名，例如“◆ 芙蕾雅”“◆ 大聖堂的入口”，右侧列表、悬停提示和方向提示条使用同一名称；未识别目的地的传送点仍显示“传送点”。点击传送点只会在当前地图导航到该出口格。\n• 开启地图底部的“楼梯指引”后，靠近楼梯、洞口、传送石或传送点时会显示方向、剩余格数和高亮圈。点击提示条可导航。关闭指引后仍显示地图标记。",
    ),
    (
        "地图库与地图包",
        "• “地图库”是独立窗口，不要求开始游戏检测。已经打开但被最小化或遮挡时，再次点击主窗口“地图库”会恢复并激活它。\n• 可按名称、繁简别名、编号、采集物或玩家标注名搜索固定地图；地图左上角悬浮“开始导航/取消导航”，依次点击起点和终点可查看离线路线。\n• 离线路线生成后可点路线上的“转为路线标记”，立即保存到当前方案并自动选中，随后可在右侧继续编辑或在主地图查看。\n• 在右侧选中可见路线后，地图上的高亮光点会沿单向路线流动，无方向路线会在首尾之间往返。\n• BlueCG 地图上的跨图传送点可直接点击打开唯一目标；右侧“跨图传送”仍列出出口关系、出口格和谨慎提示，歧义传送点请从右侧选择。该资料仅供查阅与切换地图参考，实际传送由服务器与任务或动态事件决定。\n• 鼠标悬停地图上的采集图标、标注、传送点或可见路线时，右侧对应条目会高亮并自动滚动到该条目；添加标注、画路线和选导航点期间暂停联动。\n• “导出地图包”会生成本机全部地图的 .hmmap 文件；“导入地图包”把地图保存到程序目录的 shared_maps，不修改游戏目录。主地图和地图库都优先使用本机已探明的格子，尺寸一致时用导入地图补充未知区域。大文件在后台处理。\n• 地图库窗口的关闭不会卸载已保存的标记方案或删除地图；需要再次查看时从主窗口重新打开。",
    ),
    (
        "标记方案与路线",
        "• 标记按“方案 → 地图 → 标记 / 路线”组织。方案是顶层单位，例如“任务 A”和“任务 B”可以同时加载并在同一张地图叠加。\n• 在地图库左侧“标记方案”中新建方案；勾选方案会加载整个方案，展开后可查看或暂时隐藏其中的地图。\n• 点标记有 NPC、采集、怪物 / 战斗、特殊事件、地点 / 入口五类；独立路线按点击顺序连成折线，可设置推荐 / 备选 / 危险样式、方向箭头、名称和备注。\n• 画路线时，切图、换方案或关闭地图库前可选“保存并继续”“放弃草稿”或“取消切换”。保存失败后可继续编辑。\n• 展开方案后可导出 UTF-8 JSON 明文，可选择整个方案或仅当前地图。复制到论坛代码块即可分享，也可保存为 .hmmark 文件；导入支持粘贴含代码围栏的明文或选择 .json / .hmmark，不会覆盖同名方案。\n• 明文包含坐标、名称和备注，分享前请检查隐私内容。",
    ),
    (
        "采集资料",
        "• 点击顶部“采集”，选择挖掘、狩猎、伐木或剪取，再按等级筛选物品。展开物品即可查看位置。\n• 点击当前地图的精确坐标即可导航。其他地图、附近、全域和范围资料只供查阅。当前地图有范围或全域资料时，地图左上方会显示“本图范围采集”提示。\n• 在设置中打开“显示采集坐标”可显示全部采集分类，也可以分别勾选。右侧选中物品会让它的标记闪烁，不会隐藏其他已启用分类。\n• 主要来源包括 BlueCG 论坛采集指南帖和水蓝魔力 WIKI「狩猎调查」等页面。可在下方查看来源链接。",
    ),
    (
        "任务与 Wiki",
        "• 点击顶部“任务”打开任务攻略。可手动新建，也可用“Wiki 链接”或“粘贴明文”导入；当前支持 Gamerch 水蓝魔力攻略的 BlueCG 数字任务页。\n• 解析会读取编号步骤、坐标表格、嵌套攻略框以及 10a / 10b / 10c 多分支，并先进入可编辑预览。未确定地图或坐标的步骤只保留文字，不开放寻路。\n• 一个任务可以覆盖多张地图和多个步骤。正文中的坐标会高亮，点击当前地图坐标即可导航；其他地图目标会记录为待处理并准备对应固定地图。\n• 点击“固定”后，当前步骤会叠加到实时地图。完成、跳过、撤销和重新开始都由玩家手动操作，进入地图不会自动完成。\n• “复制分享明文”得到可贴进论坛的 Markdown，不包含完成进度、固定状态或待处理目标。任务保存在 task_library/<任务名>/ 下的 task.json 和 share.md。",
    ),
    (
        "更新与数据",
        "• 设置修改后立即生效并自动保存，没有“保存 / 取消”。游戏目录、简体 / 繁体、采集坐标和五类玩家标注开关都可即时调整。未手动选择语言时，简体中文系统自动使用简体，其余系统默认繁体；手动切换后会记住选择。\n• 每次启动后，助手会在后台检查一次更新。发现新版或采集资料包时，会弹窗询问是否更新。选择“否，稍后更新”后，仍可到“设置 → 软件更新”点击“下载并更新”。\n• 更新源可选“自动选择 / Gitee / GitHub”：自动模式在大陆网络优先 Gitee，其他地区优先 GitHub，无法判断时默认 Gitee；手动可指定优先来源。发现新版后，下载也优先使用所选来源，失败时自动回退另一官方源。也可在设置中手动检查更新。新版下载支持断点续传与重试，SHA-256 校验、解压、替换和确认启动均在后台完成并显示阶段。\n• 更新只替换程序，不删除设置、标记方案、任务攻略、地图学习记录或导入缓存。替换失败会回滚并显示原因，更新时请保持窗口打开。\n• 所有持久数据只保存在程序目录，不写入 APPDATA 或 LOCALAPPDATA。程序目录不可写时会提示保存失败；旧 APPDATA 数据只会在首次启动时只读复制迁移。",
    ),
    (
        "常见问题",
        "• 找不到游戏窗口时，请确认水蓝魔力已启动。若提示权限不足，点击“管理员重启”并确认 Windows 提示，助手会继续读取原窗口。\n• 地图无法读取时，请检查游戏根目录是否包含 bluecg.exe 和 map 文件夹。\n• 迷宫共享连不上或中途断线时，助手会使用本机地图规划路线。临时网络故障会触发后台自动重连。若长时间未恢复，请在“设置 → 联机迷宫探索”中查看状态。若区服未识别，可先关闭共享，展开“区服与共享说明”补填区服和线路，再开启共享。\n• 日间和夜间都用浅色表示通道，深色表示墙体。未探索区域会在角色接近后更新。各类地形的颜色可在地图底部的“图例”中查看。红色虚线表示路线经过未知区域或只能提示方向。\n• Wiki 读取失败时，请确认能访问 Gamerch 且链接属于 BlueCG 数字任务页，也可改用“粘贴明文”。\n• 更新失败时，请查看界面提示的阶段与原因，检查网络和代理。助手会保留或自动恢复旧程序。\n• 软件不会写进程内存、注入 DLL、创建远程线程、调用游戏函数或自动操作角色。",
    ),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Modal {
    Coordinate,
    Guide,
    About,
    Support,
    Settings,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RightTab {
    All,
    Stairs,
    Teleports,
    Npcs,
    Clues,
    Annotations,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RightKind {
    Stair,
    Teleport,
    Npc,
    GroundItem,
    Clue,
    Annotation(AnnotationKind),
}

struct RightEntry {
    kind: RightKind,
    key: String,
    label: String,
    cell: Cell,
    note: String,
}

const NEARBY_STAIR_RADIUS: i32 = 8;
const NEARBY_TELEPORT_RADIUS: i32 = 6;
type TeleportGuidanceCandidate<'a> = (i32, i64, i32, i32, Cell, [f32; 2], Option<&'a str>);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GuidanceKind {
    Stair(MarkerKind),
    Teleport,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct NearbyGuidance<'a> {
    cell: Cell,
    center: Pos2,
    kind: GuidanceKind,
    distance: i32,
    arrow: &'static str,
    name: Option<&'a str>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HoveredMarkerKind {
    Standard,
    Annotation,
    Gathering,
}

struct HoveredMapMarker {
    key: String,
    cell: Cell,
    position: Pos2,
    radius: f32,
    priority: u8,
    tooltip: Option<String>,
    kind: HoveredMarkerKind,
    navigates_on_click: bool,
}

impl HoveredMapMarker {
    fn click_action(&self) -> UiAction {
        match self.kind {
            HoveredMarkerKind::Gathering => UiAction::NavigateGathering {
                location_id: self.key.clone(),
            },
            HoveredMarkerKind::Standard | HoveredMarkerKind::Annotation => {
                UiAction::NavigateMarker {
                    key: self.key.clone(),
                    cell: self.cell,
                }
            }
        }
    }
}

impl NearbyGuidance<'_> {
    fn key(self) -> String {
        match self.kind {
            GuidanceKind::Stair(_) => stair_marker_key(self.cell),
            GuidanceKind::Teleport => teleport_marker_key(self.cell),
        }
    }

    fn marker_name(self) -> &'static str {
        match self.kind {
            GuidanceKind::Stair(kind) => marker_name(kind),
            GuidanceKind::Teleport => marker_name(MarkerKind::Teleport),
        }
    }
}

pub struct MapperUi {
    online: crate::online_panel::OnlinePanel,
    modal: Option<Modal>,
    update_hint_until: Option<Instant>,
    right_tab: RightTab,
    right_filter: String,
    coordinate_input: String,
    coordinate_focus_pending: bool,
    coordinate_error: Option<String>,
    settings_dir_draft: Option<String>,
    texture: Option<(u64, TextureHandle)>,
    zoom: f32,
    scene_key: Option<String>,
    center: Pos2,
    manual_pan: bool,
    last_player: Option<Cell>,
    last_follow_player: bool,
    last_dark_mode: Option<bool>,
    blink_epoch: Instant,
    show_right: bool,
    compact_legend_open: bool,
    trail_panel: TrailPanel,
    hovered_map_marker: Option<String>,
    hover_cell: Option<Cell>,
    guide_section: usize,
    script: ChineseScript,
    gathering_filter: String,
    annotation_filter: Option<AnnotationKind>,
    library_view: MapLibraryUi,
    task_panel: TaskPanelUi,
    npc_finder: NpcFinderUi,
    gathering_icons: GatheringIconCache,
    window_picker_open: bool,
    window_picker_anchor: Option<Rect>,
}

impl Default for MapperUi {
    fn default() -> Self {
        Self {
            online: Default::default(),
            modal: None,
            update_hint_until: None,
            right_tab: RightTab::All,
            right_filter: String::new(),
            coordinate_input: String::new(),
            coordinate_focus_pending: false,
            coordinate_error: None,
            settings_dir_draft: None,
            texture: None,
            zoom: 1.0,
            scene_key: None,
            center: Pos2::ZERO,
            manual_pan: false,
            last_player: None,
            last_follow_player: false,
            last_dark_mode: None,
            blink_epoch: Instant::now(),
            show_right: true,
            compact_legend_open: false,
            trail_panel: TrailPanel::default(),
            hovered_map_marker: None,
            hover_cell: None,
            guide_section: 0,
            script: ChineseScript::Traditional,
            gathering_filter: String::new(),
            annotation_filter: None,
            library_view: MapLibraryUi::default(),
            task_panel: TaskPanelUi::default(),
            npc_finder: NpcFinderUi::default(),
            gathering_icons: GatheringIconCache::default(),
            window_picker_open: false,
            window_picker_anchor: None,
        }
    }
}

impl MapperUi {
    fn t(&self, text: &str) -> String {
        ui_text(text, self.script)
    }

    fn game_time_tooltip(&self, info: GameTimeInfo) -> String {
        self.t(&format!(
            "魔力宝贝世界时间（各服务器共用，以现实 UTC 时刻为锚，按 UTC+8 昼夜周期显示）\n当前：{}\n剩余：{}分{}秒\n下一次：{} 转为{}",
            info.period.label(),
            info.remaining_seconds / 60,
            info.remaining_seconds % 60,
            info.next_transition_label(),
            info.next_period.label()
        ))
    }

    pub fn install_fonts(ctx: &egui::Context) {
        let candidates = [
            r"C:\Windows\Fonts\msyh.ttc",
            r"C:\Windows\Fonts\msyh.ttf",
            r"C:\Windows\Fonts\simsun.ttc",
            r"C:\Windows\Fonts\simhei.ttf",
        ];
        let Some(bytes) = candidates.iter().find_map(|path| std::fs::read(path).ok()) else {
            return;
        };
        let mut fonts = FontDefinitions::default();
        fonts.font_data.insert(
            "heimowan-cjk".to_owned(),
            Arc::new(FontData::from_owned(bytes)),
        );
        for family in [FontFamily::Proportional, FontFamily::Monospace] {
            fonts
                .families
                .entry(family)
                .or_default()
                .insert(0, "heimowan-cjk".to_owned());
        }
        ctx.set_fonts(fonts);
    }

    pub fn show(&mut self, root_ui: &mut egui::Ui, view: &ViewModel) -> Vec<UiAction> {
        let ctx = root_ui.ctx().clone();
        self.script = view.chinese_script;
        let theme = Theme::for_dark_mode(view.dark_mode);
        if self.last_dark_mode != Some(view.dark_mode) {
            theme.apply(&ctx);
            self.last_dark_mode = Some(view.dark_mode);
        }

        let mut actions = Vec::new();
        self.synchronize_scene(view);
        // Let an open dialog finish first. Escape belongs to the prompt while it is visible.
        if let Some(label) = view
            .startup_update
            .as_deref()
            .filter(|_| self.modal.is_none() && !self.window_picker_open && !self.npc_finder.open)
        {
            self.startup_update_prompt(&ctx, label, &theme, &mut actions);
        } else {
            self.handle_shortcuts(&ctx, view, &mut actions);
        }
        let width = ctx.content_rect().width();
        let compact = is_compact_layout(width);
        if !compact {
            self.compact_legend_open = false;
        }
        self.top_bar(root_ui, view, &theme, &mut actions, compact);
        self.bottom_bar(root_ui, view, &theme, &mut actions, compact);
        if !compact {
            self.right_side(root_ui, view, &theme, &mut actions);
            self.left_side(root_ui, view, &theme, &mut actions);
        } else if self.show_right {
            self.compact_right_drawer(root_ui, view, &theme, &mut actions);
        }
        self.central_map(root_ui, view, &theme, &mut actions, compact);
        self.modals(&ctx, view, &mut actions);
        self.update_hint(&ctx);
        self.update_overlay(&ctx, view);
        self.show_window_picker(&ctx, view, &theme, &mut actions);
        self.library_view.show(root_ui, view, &mut actions);

        if (view.follow_player && view.connection == ConnectionStatus::Online)
            || view.connection == ConnectionStatus::WaitingForLogin
            || matches!(view.connection, ConnectionStatus::Error(_))
            || view
                .npc_finder
                .found_target()
                .is_some_and(|(_, map_available, _)| map_available)
        {
            ctx.request_repaint_after(Duration::from_millis(40));
        }
        if actions.iter().any(|action| {
            matches!(
                action,
                UiAction::SetChineseScript(_) | UiAction::OpenLibrary
            )
        }) {
            ctx.request_repaint();
        }
        actions
    }

    fn startup_update_prompt(
        &mut self,
        ctx: &egui::Context,
        label: &str,
        theme: &Theme,
        actions: &mut Vec<UiAction>,
    ) {
        let mut install = false;
        let mut later = false;
        let response = egui::Modal::new(Id::new("startup-update"))
            .frame(egui::Frame::window(&ctx.style_of(ctx.theme())).inner_margin(18.0))
            .show(ctx, |ui| {
                ui.set_width(350.0);
                ui.heading(self.t(&format!("发现可用更新 {label}")));
                ui.add_space(4.0);
                ui.label(
                    RichText::new(self.t("是否立即下载并更新？\n安装完成后，助手会自动重启。"))
                        .size(16.0),
                );
                ui.add_space(8.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let primary = egui::Button::new(
                        RichText::new(self.t("是，立即更新"))
                            .size(15.0)
                            .strong()
                            .color(theme.surface),
                    )
                    .fill(theme.accent);
                    install = ui.add(primary).clicked();
                    later = ui
                        .button(RichText::new(self.t("否，稍后更新")).size(15.0))
                        .clicked();
                });
            });
        if install {
            actions.push(UiAction::InstallUpdate);
        } else if later || response.should_close() {
            actions.push(UiAction::DismissUpdatePrompt);
            self.update_hint_until = Some(Instant::now() + Duration::from_secs(4));
        }
    }

    fn update_hint(&mut self, ctx: &egui::Context) {
        let Some(until) = self.update_hint_until else {
            return;
        };
        let remaining = until.saturating_duration_since(Instant::now());
        if remaining.is_zero() || self.modal == Some(Modal::Settings) {
            self.update_hint_until = None;
            return;
        }
        egui::Area::new(Id::new("update-settings-hint"))
            .anchor(Align2::CENTER_BOTTOM, [0.0, -18.0])
            .order(egui::Order::Foreground)
            .interactable(false)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style())
                    .inner_margin(12.0)
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(
                                self.t("稍后可在「设置 → 软件更新」中点击「下载并更新」。"),
                            )
                            .size(15.0),
                        );
                    });
            });
        ctx.request_repaint_after(remaining);
    }

    fn update_overlay(&mut self, ctx: &egui::Context, view: &ViewModel) {
        let Some(progress) = view.update_progress else {
            return;
        };
        egui::Window::new(self.t("软件更新"))
            .id(Id::new("update-progress-overlay"))
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .movable(false)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .fixed_size(vec2(460.0, 188.0))
            .frame(
                egui::Frame::new()
                    .fill(ctx.style_of(ctx.theme()).visuals.window_fill)
                    .stroke(Stroke::new(
                        1.5,
                        ctx.style_of(ctx.theme()).visuals.selection.stroke.color,
                    ))
                    .corner_radius(12.0)
                    .inner_margin(22.0),
            )
            .show(ctx, |ui| {
                ui.heading(view.update_status.as_str());
                ui.add_space(14.0);
                let bar = egui::ProgressBar::new(progress)
                    .desired_width(ui.available_width())
                    .desired_height(26.0);
                let bar = if let Some(text) = &view.update_progress_text {
                    bar.text(text.clone())
                } else {
                    bar
                };
                ui.add(bar);
                ui.add_space(10.0);
                ui.label(self.t("下载完成后会自动校验、解压并替换程序，请保持窗口打开。"));
                ui.label(
                    RichText::new(self.t("确认新版本成功启动后，旧窗口才会自动关闭。")).strong(),
                );
                if view.update_progress_text.is_none() {
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(self.t("正在处理，请稍候…"));
                    });
                }
            });
    }

    fn show_window_picker(
        &mut self,
        ctx: &egui::Context,
        view: &ViewModel,
        theme: &Theme,
        actions: &mut Vec<UiAction>,
    ) {
        if !self.window_picker_open {
            return;
        }
        if view.detection_running || self.modal.is_some() {
            self.window_picker_open = false;
            return;
        }
        let Some(anchor) = self.window_picker_anchor else {
            self.window_picker_open = false;
            return;
        };

        let content = ctx.content_rect();
        let max_popup_height = (content.bottom() - anchor.bottom() - 12.0).max(180.0);
        let max_list_height = (max_popup_height - WINDOW_PICKER_CHROME_HEIGHT).max(31.0);
        let row_height = 31.0;
        let row_gap = ctx.style_of(ctx.theme()).spacing.item_spacing.y;
        let max_rows = ((max_list_height + row_gap) / (row_height + row_gap))
            .floor()
            .max(1.0) as usize;
        let max_columns = ((content.width() - 24.0 + 8.0) / (260.0 + 8.0))
            .floor()
            .max(1.0) as usize;
        let (columns, rows_per_column) =
            window_picker_layout(view.windows.len(), max_rows, max_columns);
        let popup_width = (columns as f32 * 260.0 + columns.saturating_sub(1) as f32 * 8.0 + 22.0)
            .min(content.width() - 24.0)
            .max(260.0);
        let popup_x = anchor
            .left()
            .clamp(content.left() + 8.0, content.right() - popup_width - 8.0);
        let desired_list_height = if view.windows.is_empty() {
            100.0
        } else {
            (rows_per_column as f32 * (row_height + row_gap) - row_gap).min(max_list_height)
        };
        let popup_height =
            (desired_list_height + WINDOW_PICKER_CHROME_HEIGHT).min(max_popup_height);
        let mut selected_process = None;
        let response = egui::Window::new(self.t("选择游戏窗口"))
            .id(Id::new("window-picker-popup"))
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .movable(false)
            .fixed_pos(pos2(popup_x, anchor.bottom() + 4.0))
            .fixed_size(vec2(popup_width, popup_height))
            .frame(
                egui::Frame::new()
                    .fill(theme.panel)
                    .stroke(Stroke::new(1.0, theme.selection))
                    .corner_radius(8.0)
                    .inner_margin(10.0),
            )
            .show(ctx, |ui| {
                ui.set_width(popup_width - 20.0);
                ui.label(
                    RichText::new(self.t("选择要读取的游戏窗口"))
                        .strong()
                        .size(16.0),
                );
                ui.label(
                    RichText::new(self.t("程序会读取这个窗口所在角色的地图位置，不会操作角色。"))
                        .small()
                        .color(theme.muted),
                );
                ui.add_space(2.0);
                ui.separator();
                if view.windows.is_empty() {
                    ui.add_space(6.0);
                    ui.label(RichText::new(self.t("未发现游戏窗口")).strong());
                    ui.label(
                        RichText::new(self.t("请先启动 BlueCG，再重新查找正在运行的游戏窗口。"))
                            .small()
                            .color(theme.muted),
                    );
                    ui.add_space(4.0);
                    if ui.button(self.t("重新查找")).clicked() {
                        actions.push(UiAction::RefreshWindows);
                    }
                    debug_assert!(
                        ui.min_rect().bottom() <= ui.max_rect().bottom() + 0.5,
                        "empty window picker content exceeded its popup"
                    );
                    return;
                }
                egui::ScrollArea::vertical()
                    .id_salt("window-picker-scroll")
                    .max_height((popup_height - WINDOW_PICKER_CHROME_HEIGHT).max(31.0))
                    .show(ui, |ui| {
                        ui.columns(columns, |column_uis| {
                            for (column_index, column_ui) in column_uis.iter_mut().enumerate() {
                                let start = column_index * rows_per_column;
                                let end =
                                    ((column_index + 1) * rows_per_column).min(view.windows.len());
                                if start >= end {
                                    continue;
                                }
                                for window in &view.windows[start..end] {
                                    let selected =
                                        view.selected_process_id == Some(window.process_id);
                                    let label = if selected {
                                        format!("✓  {}", window.display)
                                    } else {
                                        format!("　  {}", window.display)
                                    };
                                    let tooltip = if window.native_title == window.display {
                                        window.display.clone()
                                    } else {
                                        format!(
                                            "{}\n{}：{}",
                                            window.display,
                                            self.t("窗口标题"),
                                            window.native_title
                                        )
                                    };
                                    let button =
                                        egui::Button::new(label).selected(selected).truncate();
                                    let item = column_ui
                                        .add_sized(
                                            [column_ui.available_width(), row_height],
                                            button,
                                        )
                                        .on_hover_text(tooltip);
                                    if item.clicked() {
                                        selected_process = Some(window.process_id);
                                    }
                                }
                            }
                        });
                    });
                debug_assert!(
                    ui.min_rect().bottom() <= ui.max_rect().bottom() + 0.5,
                    "window picker content exceeded its popup"
                );
            });
        if let Some(response) = &response {
            debug_assert!(
                content.contains_rect(response.response.rect),
                "window picker must stay inside the viewport: picker={:?}, viewport={content:?}",
                response.response.rect
            );
        }

        if let Some(process_id) = selected_process {
            actions.push(UiAction::SelectWindow(process_id));
            self.window_picker_open = false;
            return;
        }
        let escape = ctx.input(|input| input.key_pressed(Key::Escape));
        let clicked_outside = ctx.input(|input| {
            input.pointer.any_click()
                && input.pointer.interact_pos().is_some_and(|pointer| {
                    !response
                        .as_ref()
                        .is_some_and(|response| response.response.rect.contains(pointer))
                        && !anchor.contains(pointer)
                })
        });
        if escape || clicked_outside {
            self.window_picker_open = false;
        }
    }

    fn synchronize_scene(&mut self, view: &ViewModel) {
        let Some(scene) = view.scene.as_ref() else {
            self.trail_panel.close();
            self.scene_key = None;
            self.texture = None;
            self.last_player = None;
            return;
        };
        if self.scene_key.as_deref() != Some(scene.key.as_str()) {
            self.trail_panel.close();
            self.scene_key = Some(scene.key.clone());
            self.texture = None;
            self.right_tab = RightTab::All;
            self.annotation_filter = None;
            self.right_filter.clear();
            self.zoom = view.zoom.clamp(1.0, 16.0);
            self.manual_pan = false;
            let map_center = pos2(
                scene.pixels.width as f32 * 0.5,
                scene.pixels.height as f32 * 0.5,
            );
            self.center = if self.zoom <= 1.001 {
                map_center
            } else {
                view.player
                    .map(|cell| pos2(cell.east as f32 + 0.5, cell.south as f32 + 0.5))
                    .unwrap_or(map_center)
            };
        }
        if view.follow_player && (!self.last_follow_player || self.last_player != view.player) {
            self.manual_pan = false;
        }
        self.last_player = view.player;
        self.last_follow_player = view.follow_player;
    }

    fn open_coordinate_popup(&mut self) {
        self.trail_panel.close();
        self.npc_finder.close();
        self.coordinate_input.clear();
        self.coordinate_error = None;
        self.coordinate_focus_pending = true;
        self.modal = Some(Modal::Coordinate);
    }

    fn handle_shortcuts(
        &mut self,
        ctx: &egui::Context,
        view: &ViewModel,
        actions: &mut Vec<UiAction>,
    ) {
        let coordinate_shortcut =
            ctx.input_mut(|input| input.consume_key(egui::Modifiers::CTRL, Key::Q));
        if coordinate_shortcut {
            self.open_coordinate_popup();
        }
        if ctx.input(|input| input.key_pressed(Key::Escape)) {
            if self.npc_finder.escape() {
                // The NPC finder popup consumes Escape before navigation.
            } else if self.modal.is_some() {
                self.modal = None;
            } else if self.trail_panel.open {
                self.trail_panel.close();
            } else if self.compact_legend_open {
                self.compact_legend_open = false;
            } else if view.selected_cell.is_some() {
                actions.push(UiAction::CancelNavigation);
            }
        }
    }

    fn top_bar(
        &mut self,
        ui: &mut egui::Ui,
        view: &ViewModel,
        theme: &Theme,
        actions: &mut Vec<UiAction>,
        compact: bool,
    ) {
        let root_rect = ui.max_rect();
        let top_panel = egui::Panel::top("top-bar")
            .exact_size(if compact { 84.0 } else { 58.0 })
            .frame(
                egui::Frame::new()
                    .fill(theme.surface)
                    .inner_margin(if compact { 8.0 } else { 10.0 }),
            )
            .show(ui, |ui| {
                if compact {
                    self.compact_top_bar_content(ui, view, theme, actions);
                    return;
                }
                ui.horizontal_centered(|ui| {
                    ui.label(
                        RichText::new(view.product_name.as_str())
                            .strong()
                            .size(18.0)
                            .color(theme.accent),
                    );
                    ui.separator();

                    let selected_text = self.selected_window_text(view);
                    let selector_text = self.window_selector_text(view, &selected_text);
                    let window_button = ui.add_enabled(
                        !view.detection_running,
                        egui::Button::new(selector_text)
                            .truncate()
                            .selected(self.window_picker_open)
                            .min_size(vec2(260.0, 30.0)),
                    );
                    if window_button.clicked() {
                        self.window_picker_open = !self.window_picker_open;
                        self.window_picker_anchor = Some(window_button.rect);
                    }
                    let window_button = window_button
                        .on_hover_text(self.window_selector_hover(view, &selected_text));
                    paint_dropdown_arrow(ui, window_button.rect, !view.detection_running, theme);
                    if view.detection_running {
                        self.window_picker_open = false;
                    } else if self.window_picker_open {
                        self.window_picker_anchor = Some(window_button.rect);
                    }

                    let (dot, color) = match &view.connection {
                        ConnectionStatus::Online => ("●", theme.clue),
                        ConnectionStatus::WaitingForLogin => ("◌", theme.selection),
                        ConnectionStatus::Stopped => ("○", theme.muted),
                        ConnectionStatus::Error(_) => ("!", theme.route_unknown),
                    };
                    ui.label(RichText::new(dot).color(color).strong());
                    self.connection_label(ui, view, theme);
                    if !view.gathering.available_skills.is_empty()
                        && ui
                            .selectable_label(view.gathering.open, self.t("采集"))
                            .on_hover_text(self.t("按技能和等级查找采集物"))
                            .clicked()
                    {
                        actions.push(UiAction::SetGatheringOpen(!view.gathering.open));
                    }
                    if ui
                        .selectable_label(view.tasks.open, self.t("任务"))
                        .on_hover_text(self.t("任务步骤、进度和明文攻略"))
                        .clicked()
                    {
                        let open = !view.tasks.open;
                        actions.push(UiAction::SetTasksOpen(open));
                        if open {
                            actions.push(UiAction::SetGatheringOpen(false));
                        }
                    }
                    if ui
                        .button(match view.chinese_script {
                            ChineseScript::Traditional => "地圖庫",
                            ChineseScript::Simplified => "地图库",
                        })
                        .on_hover_text(self.t("打开地图库；已打开时会恢复并切换到该窗口"))
                        .clicked()
                    {
                        actions.push(UiAction::OpenLibrary);
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("⚙").on_hover_text(self.t("设置")).clicked() {
                            self.settings_dir_draft = None;
                            self.modal = Some(Modal::Settings);
                        }
                        let theme_toggle_hint = if view.dark_mode {
                            self.t("当前为夜间模式，点击切换日间模式")
                        } else {
                            self.t("当前为日间模式，点击切换夜间模式")
                        };
                        if theme_toggle_button(ui, theme, view.dark_mode, &theme_toggle_hint)
                            .on_hover_text(theme_toggle_hint)
                            .clicked()
                        {
                            actions.push(UiAction::SetDarkMode(!view.dark_mode));
                        }
                        if ui.selectable_label(view.top_most, self.t("置顶")).clicked() {
                            actions.push(UiAction::SetTopMost(!view.top_most));
                        }

                        if view.detection_running {
                            if ui.button(self.t("■ 停止读取")).clicked() {
                                actions.push(UiAction::Stop);
                            }
                        } else {
                            let enabled = view.selected_process_id.is_some();
                            if ui
                                .add_enabled(enabled, egui::Button::new(self.t("▶ 开始读取")))
                                .clicked()
                            {
                                if let Some(pid) = view.selected_process_id {
                                    actions.push(UiAction::Start(pid));
                                }
                            }
                        }
                    });
                });
            });
        debug_assert!(
            top_panel.response.rect.top() >= root_rect.top() - 0.5
                && top_panel.response.rect.bottom() <= root_rect.bottom() + 0.5,
            "top bar must stay inside the root viewport: bar={:?}, root={root_rect:?}",
            top_panel.response.rect
        );
    }

    fn compact_top_bar_content(
        &mut self,
        ui: &mut egui::Ui,
        view: &ViewModel,
        theme: &Theme,
        actions: &mut Vec<UiAction>,
    ) {
        theme.toolbar(ui);
        ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
        ui.allocate_ui_with_layout(
            vec2(ui.available_width(), 28.0),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                let (logo, _) = ui.allocate_exact_size(vec2(23.0, 24.0), Sense::hover());
                paint_layers(ui.painter(), logo.center(), theme);
                ui.label(
                    RichText::new(&view.product_name)
                        .strong()
                        .size(16.5)
                        .color(theme.text),
                );
                ui.add_space(4.0);
                let (dot, color) = match &view.connection {
                    ConnectionStatus::Online => ("●", theme.clue),
                    ConnectionStatus::WaitingForLogin => ("◌", theme.selection),
                    ConnectionStatus::Stopped => ("○", theme.muted),
                    ConnectionStatus::Error(_) => ("!", theme.route_unknown),
                };
                egui::Frame::new()
                    .fill(theme.surface.blend(color.gamma_multiply(0.10)))
                    .corner_radius(12.0)
                    .inner_margin(egui::Margin::symmetric(8, 2))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            ui.label(RichText::new(dot).color(color).size(11.0));
                            self.connection_label(ui, view, theme);
                        });
                    });

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("⚙").on_hover_text(self.t("设置")).clicked() {
                        self.settings_dir_draft = None;
                        self.modal = Some(Modal::Settings);
                    }
                    let theme_toggle_hint = if view.dark_mode {
                        self.t("当前为夜间模式，点击切换日间模式")
                    } else {
                        self.t("当前为日间模式，点击切换夜间模式")
                    };
                    if theme_toggle_button(ui, theme, view.dark_mode, &theme_toggle_hint)
                        .on_hover_text(theme_toggle_hint)
                        .clicked()
                    {
                        actions.push(UiAction::SetDarkMode(!view.dark_mode));
                    }
                    if ui.selectable_label(view.top_most, self.t("置顶")).clicked() {
                        actions.push(UiAction::SetTopMost(!view.top_most));
                    }
                    if view.detection_running {
                        if ui.button(self.t("■ 停止读取")).clicked() {
                            actions.push(UiAction::Stop);
                        }
                    } else if ui
                        .add_enabled(
                            view.selected_process_id.is_some(),
                            egui::Button::new(
                                RichText::new(self.t("▶ 开始读取")).color(theme.surface),
                            )
                            .fill(theme.accent),
                        )
                        .clicked()
                    {
                        if let Some(pid) = view.selected_process_id {
                            actions.push(UiAction::Start(pid));
                        }
                    }
                });
            },
        );
        ui.add_space(2.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .button(match view.chinese_script {
                    ChineseScript::Traditional => "地圖庫",
                    ChineseScript::Simplified => "地图库",
                })
                .on_hover_text(self.t("打开地图库；已打开时会恢复并切换到该窗口"))
                .clicked()
            {
                actions.push(UiAction::OpenLibrary);
            }
            if ui
                .selectable_label(view.tasks.open, self.t("任务"))
                .on_hover_text(self.t("任务步骤、进度和明文攻略"))
                .clicked()
            {
                let open = !view.tasks.open;
                actions.push(UiAction::SetTasksOpen(open));
                if open {
                    actions.push(UiAction::SetGatheringOpen(false));
                    self.show_right = true;
                }
            }
            if !view.gathering.available_skills.is_empty()
                && ui
                    .selectable_label(view.gathering.open, self.t("采集"))
                    .on_hover_text(self.t("按技能和等级查找采集物"))
                    .clicked()
            {
                actions.push(UiAction::SetGatheringOpen(!view.gathering.open));
                actions.push(UiAction::SetTasksOpen(false));
                self.show_right = true;
            }
            let info_selected = self.show_right && !view.tasks.open && !view.gathering.open;
            if ui
                .selectable_label(info_selected, self.t("标记"))
                .on_hover_text(self.t("楼梯、传送点、NPC 与玩家标注"))
                .clicked()
            {
                self.show_right = !info_selected;
                if self.show_right {
                    actions.push(UiAction::SetTasksOpen(false));
                    actions.push(UiAction::SetGatheringOpen(false));
                }
            }

            let selected_text = self.selected_window_text(view);
            let chooser_width = ui.available_width().max(120.0);
            let selector_text = if chooser_width < 420.0 && view.detection_running {
                format!("{}：{selected_text}", self.t("游戏窗口"))
            } else {
                self.window_selector_text(view, &selected_text)
            };
            ui.visuals_mut().disabled_alpha = 0.83;
            let window_button = ui.add_enabled(
                !view.detection_running,
                egui::Button::new(RichText::new(selector_text).color(theme.text))
                    .truncate()
                    .selected(self.window_picker_open)
                    .min_size(vec2(chooser_width, 28.0)),
            );
            if window_button.clicked() {
                self.window_picker_open = !self.window_picker_open;
                self.window_picker_anchor = Some(window_button.rect);
            }
            let hint = self.window_selector_hover(view, &selected_text);
            let window_button = window_button
                .on_disabled_hover_text(format!("{selected_text}\n{hint}"))
                .on_hover_text(hint);
            if view.detection_running {
                self.window_picker_open = false;
            } else {
                paint_dropdown_arrow(ui, window_button.rect, true, theme);
                if self.window_picker_open {
                    self.window_picker_anchor = Some(window_button.rect);
                }
            }
        });
    }

    fn selected_window_text(&self, view: &ViewModel) -> String {
        view.selected_process_id
            .and_then(|pid| {
                view.windows
                    .iter()
                    .find(|window| window.process_id == pid)
                    .map(|window| window.display.clone())
            })
            .unwrap_or_else(|| {
                if view.windows.is_empty() {
                    self.t("未发现游戏")
                } else {
                    self.t("请选择游戏窗口")
                }
            })
    }

    fn connection_label(&self, ui: &mut egui::Ui, view: &ViewModel, theme: &Theme) {
        if view.sharing.enabled && matches!(view.connection, ConnectionStatus::Online) {
            let state = if view.sharing.connected {
                "已联机"
            } else {
                "本机图"
            };
            let color = if view.sharing.connected {
                theme.clue
            } else {
                theme.selection
            };
            ui.colored_label(color, self.t(state))
                .on_hover_text(format!(
                    "{} · {}\n{}",
                    view.status_text(),
                    self.t(&view.sharing.status),
                    self.t("设置 → 联机迷宫探索")
                ));
        } else {
            ui.label(view.status_text());
        }
    }

    fn window_selector_text(&self, view: &ViewModel, selected_text: &str) -> String {
        if view.detection_running {
            format!(
                "{}：{} · {selected_text}",
                self.t("游戏窗口"),
                self.t("停止后可切换")
            )
        } else {
            format!("{}：{selected_text}    ", self.t("游戏窗口"))
        }
    }

    fn window_selector_hover(&self, view: &ViewModel, selected_text: &str) -> String {
        if view.detection_running {
            return self.t("正在读取，停止读取后可切换游戏窗口");
        }
        let selected = view
            .selected_process_id
            .and_then(|pid| view.windows.iter().find(|window| window.process_id == pid));
        match selected {
            Some(window) if window.native_title != selected_text => format!(
                "{}\n{}",
                self.t("点击切换要读取的游戏窗口"),
                window.native_title
            ),
            Some(_) => self.t("点击切换要读取的游戏窗口"),
            None if view.windows.is_empty() => self.t("未发现 BlueCG 游戏窗口，点击可重新查找"),
            None => self.t("点击选择要读取的游戏窗口"),
        }
    }

    fn left_side(
        &mut self,
        root_ui: &mut egui::Ui,
        view: &ViewModel,
        theme: &Theme,
        actions: &mut Vec<UiAction>,
    ) {
        egui::Panel::left("left-tools")
            .exact_size(190.0)
            .resizable(false)
            .frame(egui::Frame::new().fill(theme.panel).inner_margin(12.0))
            .show(root_ui, |ui| {
                ui.heading(self.t("探索工具"));
                ui.add_space(4.0);
                if ui
                    .add_sized(
                        [160.0, 34.0],
                        egui::Button::new(self.t("⌖ 坐标定位  Ctrl+Q")),
                    )
                    .clicked()
                {
                    self.open_coordinate_popup();
                }
                ui.add_space(8.0);
                let mut npc = view.npc_visible;
                if ui
                    .add_enabled(
                        view.npc_supported,
                        egui::Checkbox::new(&mut npc, self.t("显示 NPC")),
                    )
                    .on_disabled_hover_text(self.t("当前客户端尚未适配运行时 NPC 列表"))
                    .changed()
                {
                    actions.push(UiAction::SetNpcVisible(npc));
                }
                let mut follow = view.follow_player;
                if ui.checkbox(&mut follow, self.t("跟随角色")).changed() {
                    actions.push(UiAction::SetFollow(follow));
                }
                let mut stair_guidance = view.stair_guidance;
                if ui
                    .checkbox(&mut stair_guidance, self.t(STAIR_GUIDANCE_LABEL))
                    .on_hover_text(self.t(STAIR_GUIDANCE_HINT))
                    .changed()
                {
                    actions.push(UiAction::SetStairGuidance(stair_guidance));
                }
                ui.add_space(16.0);
                ui.label(RichText::new(self.t("图例")).strong());
                legend_row(ui, &self.t("可通行"), theme.walkable);
                legend_row(ui, &self.t("不可通行"), theme.wall);
                legend_row(ui, &self.t("墙体内部"), theme.wall_interior);
                legend_row(ui, &self.t("未探索"), theme.unexplored);
                if view.sharing.enabled {
                    legend_row(ui, &self.t("共享道路"), theme.shared_road());
                    legend_row(ui, &self.t("共享墙体"), theme.shared_wall());
                    legend_row(ui, &self.t("共享出口"), theme.shared_stair());
                }
                legend_row(ui, &self.t("楼梯 / 出口"), theme.selection);
                legend_row(ui, &self.t("传送点"), theme.teleport);
                legend_row(ui, "NPC", theme.npc);
                if view.ground_items_visible {
                    legend_row(ui, &self.t("地面物品"), GROUND_ITEM_COLOR);
                }
                legend_row(ui, &self.t("道具坐标"), theme.clue);
                ui.add_space(12.0);
                ui.separator();
                ui.label(
                    RichText::new(self.t("只读游戏数据\n不注入、不写内存、不自动操作"))
                        .small()
                        .color(theme.muted),
                );
            });
    }

    fn right_side(
        &mut self,
        root_ui: &mut egui::Ui,
        view: &ViewModel,
        theme: &Theme,
        actions: &mut Vec<UiAction>,
    ) {
        egui::Panel::right("right-info")
            .exact_size(282.0)
            .resizable(false)
            .frame(egui::Frame::new().fill(theme.panel).inner_margin(12.0))
            .show(root_ui, |ui| {
                self.right_content(ui, view, theme, actions);
            });
    }

    fn compact_right_drawer(
        &mut self,
        root_ui: &mut egui::Ui,
        view: &ViewModel,
        theme: &Theme,
        actions: &mut Vec<UiAction>,
    ) {
        let drawer_width = compact_drawer_width(root_ui.ctx().content_rect().width());
        let root_rect = root_ui.max_rect();
        let drawer = egui::Panel::right("compact-right-drawer")
            .exact_size(drawer_width)
            .resizable(false)
            .frame(egui::Frame::new().fill(theme.surface).inner_margin(10.0))
            .show(root_ui, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("compact-drawer-scroll-info")
                    .max_height(ui.available_height().max(1.0))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        self.right_content(ui, view, theme, actions);
                    });
            });
        debug_assert!(
            root_rect.contains_rect(drawer.response.rect),
            "compact drawer must stay inside the root viewport: drawer={:?}, root={root_rect:?}",
            drawer.response.rect
        );
    }

    fn right_content(
        &mut self,
        ui: &mut egui::Ui,
        view: &ViewModel,
        theme: &Theme,
        actions: &mut Vec<UiAction>,
    ) {
        if view.gathering.open {
            self.gathering_content(ui, view, theme, actions);
            return;
        }
        if view.tasks.open {
            self.task_panel.show(ui, view, theme, actions);
            return;
        }
        let short = ui.available_height() < 280.0;
        ui.spacing_mut().item_spacing.y = 6.0;
        if !short || view.scene.is_none() {
            ui.label(
                RichText::new(self.t("地图标记"))
                    .size(16.0)
                    .strong()
                    .color(theme.text),
            );
        }
        let Some(scene) = view.scene.as_ref() else {
            ui.label(RichText::new(self.t("等待读取地图…")).color(theme.muted));
            return;
        };

        let annotation_count = view.map_annotations.len();
        let all_count = scene.stairs.len()
            + scene.teleports.len()
            + scene.npcs.len()
            + scene.ground_items.len()
            + scene.clues.len()
            + annotation_count;
        let filters = [
            (RightTab::All, "全部", all_count),
            (RightTab::Stairs, "楼梯", scene.stairs.len()),
            (RightTab::Teleports, "传送", scene.teleports.len()),
            (RightTab::Npcs, "NPC", scene.npcs.len()),
            (
                RightTab::Clues,
                "道具",
                scene.clues.len() + scene.ground_items.len(),
            ),
            (RightTab::Annotations, "标注", annotation_count),
        ];
        ui.scope(|ui| {
            theme.toolbar(ui);
            ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
            ui.spacing_mut().button_padding = vec2(1.0, 3.0);
            let width = ((ui.available_width() - 8.0) / 3.0).floor();
            for row in filters.chunks(3) {
                ui.horizontal(|ui| {
                    for &(tab, title, count) in row {
                        let selected = tab == self.right_tab;
                        let label = format!("{} {count}", self.t(title));
                        let text = RichText::new(&label).size(12.5).color(if selected {
                            theme.accent
                        } else if count == 0 {
                            theme.muted
                        } else {
                            theme.text
                        });
                        let hint = match tab {
                            RightTab::Stairs => "楼梯 / 出口",
                            RightTab::Teleports => "传送点",
                            RightTab::Clues if view.ground_items_visible => "地面物品和道具坐标",
                            RightTab::Clues => "道具坐标",
                            RightTab::Annotations => "用户标注",
                            _ => title,
                        };
                        if ui
                            .add_sized(
                                [width, 26.0],
                                egui::Button::new(text).selected(selected).truncate(),
                            )
                            .on_hover_text(format!("{} {count}", self.t(hint)))
                            .clicked()
                        {
                            self.right_tab = tab;
                        }
                    }
                });
            }
        });

        if self.right_tab == RightTab::Annotations {
            ui.horizontal_wrapped(|ui| {
                let all_label = self.t(&format!("全部 {annotation_count}"));
                if ui
                    .selectable_label(self.annotation_filter.is_none(), all_label)
                    .clicked()
                {
                    self.annotation_filter = None;
                }
                for kind in AnnotationKind::ALL {
                    let count = view
                        .map_annotations
                        .iter()
                        .filter(|annotation| annotation.kind == kind)
                        .count();
                    let label = format!(
                        "{} {count}",
                        self.t(match kind {
                            AnnotationKind::Npc => "NPC",
                            AnnotationKind::Gathering => "采集",
                            AnnotationKind::LevelOneMonster => "怪物 / 战斗",
                            AnnotationKind::SpecialEvent => "特殊事件",
                            AnnotationKind::Location => "地点 / 入口",
                        })
                    );
                    if ui
                        .selectable_label(self.annotation_filter == Some(kind), label)
                        .clicked()
                    {
                        self.annotation_filter = Some(kind);
                    }
                }
            });
            ui.separator();
        }

        let search_hint = self.t("搜索名称或坐标");
        ui.scope(|ui| {
            ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::new(1.0, theme.divider());
            ui.add(
                egui::TextEdit::singleline(&mut self.right_filter)
                    .hint_text(RichText::new(search_hint).color(theme.muted))
                    .margin(egui::Margin::symmetric(10, 6))
                    .desired_width(f32::INFINITY),
            );
        });

        let mut entries = Vec::with_capacity(all_count);
        for point in &scene.stairs {
            entries.push(RightEntry {
                kind: RightKind::Stair,
                key: stair_marker_key(point.cell),
                label: stair_label(view, point),
                cell: point.cell,
                note: String::new(),
            });
        }
        let unnamed_teleport_text = self.t("◆ 传送点");
        for teleport in &scene.teleports {
            let teleport_text = teleport
                .name
                .as_deref()
                .map(|name| format!("◆ {}", self.t(name)))
                .unwrap_or_else(|| unnamed_teleport_text.clone());
            entries.push(RightEntry {
                kind: RightKind::Teleport,
                key: teleport_marker_key(teleport.anchor),
                label: teleport_text,
                cell: teleport.anchor,
                note: String::new(),
            });
        }
        for npc in &scene.npcs {
            entries.push(RightEntry {
                kind: RightKind::Npc,
                key: npc.key.clone(),
                label: format!("● {}", npc.name),
                cell: npc.cell,
                note: String::new(),
            });
        }
        for item in &scene.ground_items {
            entries.push(RightEntry {
                kind: RightKind::GroundItem,
                key: item.key.clone(),
                label: format!("■ {}", item.name),
                cell: item.cell,
                note: String::new(),
            });
        }
        for clue in &scene.clues {
            entries.push(RightEntry {
                kind: RightKind::Clue,
                key: clue.key.clone(),
                label: format!("♦ {}", clue.name),
                cell: clue.cell,
                note: String::new(),
            });
        }
        for annotation in &view.map_annotations {
            entries.push(RightEntry {
                kind: RightKind::Annotation(annotation.kind),
                key: annotation.id.clone(),
                label: format!("{} {}", annotation_glyph(annotation.kind), annotation.name),
                cell: annotation.cell,
                note: if annotation.note.is_empty() {
                    format!("{}：{}", self.t("方案"), annotation.scheme_name)
                } else {
                    format!(
                        "{}：{} · {}",
                        self.t("方案"),
                        annotation.scheme_name,
                        annotation.note
                    )
                },
            });
        }

        let selected_tab = self.right_tab;
        entries.retain(|entry| match selected_tab {
            RightTab::All => true,
            RightTab::Stairs => entry.kind == RightKind::Stair,
            RightTab::Teleports => entry.kind == RightKind::Teleport,
            RightTab::Npcs => entry.kind == RightKind::Npc,
            RightTab::Clues => matches!(entry.kind, RightKind::Clue | RightKind::GroundItem),
            RightTab::Annotations => matches!(entry.kind, RightKind::Annotation(_)),
        });
        if selected_tab == RightTab::Annotations {
            if let Some(kind) = self.annotation_filter {
                entries.retain(|entry| entry.kind == RightKind::Annotation(kind));
            }
        }
        entries.retain(|entry| matches_right_filter(entry, &self.right_filter));
        sort_right_entries(&mut entries, view.player);

        let summary_height = if short {
            40.0
        } else if view.route.as_ref().is_some_and(|r| r.uses_unknown) {
            94.0
        } else {
            70.0
        };
        let list_height = (ui.available_height() - summary_height).max(48.0);
        egui::ScrollArea::vertical()
            .max_height(list_height)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                if entries.is_empty() {
                    ui.label(RichText::new(self.t("没有匹配的坐标")).color(theme.muted));
                }
                for entry in &entries {
                    let accent = match entry.kind {
                        RightKind::Stair => theme.selection,
                        RightKind::Teleport => theme.teleport,
                        RightKind::GroundItem => theme.selection,
                        RightKind::Npc => theme.npc,
                        RightKind::Clue => theme.clue,
                        RightKind::Annotation(kind) => annotation_color(kind),
                    };
                    let map_highlighted =
                        self.hovered_map_marker.as_deref() == Some(entry.key.as_str());
                    item_button(ui, view, entry, accent, theme, map_highlighted, actions);
                    if !entry.note.is_empty() {
                        ui.label(
                            RichText::new(format!("　{}：{}", self.t("备注"), entry.note))
                                .size(14.0)
                                .color(theme.text.gamma_multiply(if theme.dark {
                                    0.80
                                } else {
                                    0.78
                                })),
                        );
                        ui.add_space(2.0);
                    }
                }
            });
        ui.separator();
        if let Some(route) = &view.route {
            let caution = route.uses_unknown || route.approximate;
            let color = if caution {
                theme.route_unknown
            } else {
                theme.route
            };
            let target = self.t(&format!("目标 {}", format_cell(route.target)));
            let status = if route.approximate {
                self.t("模糊方向")
            } else if short && route.uses_unknown {
                self.t("途经未知")
            } else {
                self.t(&format!("{} 步", route.path.len().saturating_sub(1)))
            };
            ui.horizontal(|ui| {
                let title = if short {
                    target.clone()
                } else {
                    self.t("路线摘要")
                };
                ui.label(RichText::new(title).strong().color(theme.text));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new(status)
                            .strong()
                            .size(if short { 13.0 } else { 16.0 })
                            .color(color),
                    );
                });
            });
            if !short {
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(26.0, 12.0), Sense::hover());
                    paint_navigation_path(
                        ui.painter(),
                        &[r.left_center(), r.right_center()],
                        theme,
                        caution,
                    );
                    ui.label(target);
                });
                if route.uses_unknown {
                    ui.colored_label(theme.route_unknown, self.t("路线经过未探明区域"));
                }
            }
        } else {
            if !short {
                ui.label(RichText::new(self.t("路线摘要")).strong().color(theme.text));
            }
            ui.label(RichText::new(self.t("双击地图或按 Ctrl+Q 输入坐标")).color(theme.muted));
        }
    }

    fn gathering_content(
        &mut self,
        ui: &mut egui::Ui,
        view: &ViewModel,
        theme: &Theme,
        actions: &mut Vec<UiAction>,
    ) {
        ui.horizontal(|ui| {
            ui.heading(self.t("采集资料"));
            if ui.small_button(self.t("返回地图标记")).clicked() {
                actions.push(UiAction::SetGatheringOpen(false));
            }
        });
        ui.horizontal_wrapped(|ui| {
            for skill in view.gathering.available_skills.iter().copied() {
                let label = gathering_skill_label(skill);
                if ui
                    .selectable_label(view.gathering.skill == skill, self.t(label))
                    .clicked()
                {
                    actions.push(UiAction::SetGatheringSkill(skill));
                }
            }
        });
        ui.separator();
        let gathering_hint = self.t("搜索采集物或等级");
        ui.add(
            egui::TextEdit::singleline(&mut self.gathering_filter)
                .hint_text(gathering_hint)
                .desired_width(f32::INFINITY),
        );
        ui.add_space(3.0);
        if let Some(message) = &view.gathering.message {
            ui.label(RichText::new(message).color(theme.route_unknown));
        }
        if !view.gathering_visible {
            ui.label(
                RichText::new(self.t("采集坐标显示已关闭，可在设置中开启。"))
                    .small()
                    .color(theme.muted),
            );
        }

        let filter = normalize_filter_text(&self.gathering_filter);
        let entries: Vec<&GatheringItemView> = view
            .gathering
            .items
            .iter()
            .filter(|item| {
                filter.is_empty()
                    || normalize_filter_text(&item.name).contains(&filter)
                    || item.level.to_string() == filter
                    || normalize_filter_text(&item.level_label) == filter
                    || item
                        .aliases
                        .iter()
                        .any(|alias| normalize_filter_text(alias).contains(&filter))
                    || item.locations.iter().any(|location| {
                        normalize_filter_text(&location.map_name).contains(&filter)
                            || normalize_filter_text(&location.place).contains(&filter)
                            || normalize_filter_text(&location.note).contains(&filter)
                    })
            })
            .collect();
        let has_entries = !entries.is_empty();

        let list_height = (ui.available_height() - 70.0).max(80.0);
        egui::ScrollArea::vertical()
            .max_height(list_height)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let mut previous_level: Option<&str> = None;
                for item in entries {
                    if previous_level != Some(item.level_label.as_str()) {
                        previous_level = Some(item.level_label.as_str());
                        ui.add_space(5.0);
                        ui.label(
                            RichText::new(self.t(&format!("等级 {}", item.level_label)))
                                .strong()
                                .color(theme.muted),
                        );
                    }
                    let current_count = item
                        .locations
                        .iter()
                        .filter(|location| location.is_current_map)
                        .count();
                    let color = Color32::from_rgb(item.color[0], item.color[1], item.color[2]);
                    let symbol = item
                        .name
                        .chars()
                        .find(|value| !value.is_whitespace())
                        .unwrap_or('◆');
                    let selected =
                        view.gathering.selected_item.as_deref() == Some(item.id.as_str());
                    let special = if item.special {
                        format!(" · {}", self.t("特殊任务"))
                    } else {
                        String::new()
                    };
                    let count = if current_count > 0 {
                        format!(" · {}", self.t(&format!("本图 {current_count}")))
                    } else if item.locations.is_empty() {
                        format!(" · {}", self.t("暂无精确位置"))
                    } else {
                        format!(" · {}", self.t(&format!("{} 处", item.locations.len())))
                    };
                    let label =
                        RichText::new(format!("◆ {symbol}  {}{special}  {count}", item.name));
                    let response = ui
                        .add_sized(
                            [ui.available_width(), 30.0],
                            egui::Button::new(label.color(if selected {
                                theme.text
                            } else {
                                color
                            }))
                            .selected(selected),
                        )
                        .on_hover_text(self.t(if item.special {
                            "特殊任务道具；按地点说明查看，不当作普通采集点"
                        } else {
                            "单击展开或收起位置"
                        }));
                    if response.clicked() {
                        actions.push(UiAction::SelectGatheringItem(Some(item.id.clone())));
                    }
                    if selected {
                        self.gathering_locations(ui, item, theme, actions);
                    }
                }
                if view.gathering.items.is_empty() {
                    ui.label(RichText::new(self.t("没有可用的采集资料")).color(theme.muted));
                } else if !has_entries {
                    ui.label(RichText::new(self.t("没有匹配的采集物")).color(theme.muted));
                }
            });
    }

    fn gathering_locations(
        &mut self,
        ui: &mut egui::Ui,
        item: &GatheringItemView,
        theme: &Theme,
        actions: &mut Vec<UiAction>,
    ) {
        ui.indent(format!("gather-{}", item.id), |ui| {
            if !item.aliases.is_empty() {
                ui.label(
                    RichText::new(format!(
                        "  {}：{}",
                        self.t("相关名称"),
                        item.aliases.join("、")
                    ))
                    .small()
                    .color(theme.muted),
                );
            }
            if item.locations.is_empty() {
                ui.label(
                    RichText::new(self.t("这张资料包还没有可核对的位置，暂不绘制地图标记。"))
                        .small()
                        .color(theme.muted),
                );
            }
            for location in &item.locations {
                let current = location.is_current_map;
                let coordinate = match (location.east, location.south) {
                    (Some(east), Some(south)) => format!("({east},{south}) "),
                    _ => String::new(),
                };
                let precision = match location.precision {
                    CoordinatePrecision::Exact => String::new(),
                    CoordinatePrecision::Nearby => self.t("附近 · "),
                    CoordinatePrecision::Area => self.t("范围 · "),
                };
                let current_label = if current {
                    format!("{} · ", self.t("当前地图"))
                } else {
                    String::new()
                };
                let origin = if location.origin == MarkerOrigin::Personal {
                    self.t("我的")
                } else {
                    self.t("内置")
                };
                let text = format!(
                    "{current_label}{} {precision}{coordinate}[{origin}]",
                    location.map_name
                );
                let mut label = RichText::new(text).small();
                if location.can_navigate && current {
                    label = label.color(theme.accent);
                } else if location.precision != CoordinatePrecision::Exact {
                    label = label.color(theme.muted);
                }
                let response = ui
                    .add(egui::Button::new(label).frame(false))
                    .on_hover_text(self.t(if current && location.can_navigate {
                        "双击设为导航目标"
                    } else if location.can_navigate {
                        "当前位置不在这张地图，可双击查看说明"
                    } else {
                        "该资料不能直接导航"
                    }));
                if response.double_clicked() {
                    actions.push(UiAction::NavigateGathering {
                        location_id: location.id.clone(),
                    });
                }
                self.gathering_location_detail(ui, location, theme);
            }
        });
    }

    fn gathering_location_detail(
        &self,
        ui: &mut egui::Ui,
        location: &GatheringLocationView,
        theme: &Theme,
    ) {
        if !location.place.is_empty() && location.place != location.map_name {
            ui.label(
                RichText::new(format!("  {}", location.place))
                    .small()
                    .color(theme.muted),
            );
        }
        if !location.note.is_empty() {
            ui.label(
                RichText::new(format!("  备注：{}", location.note))
                    .small()
                    .color(theme.text.gamma_multiply(0.78)),
            );
        }
    }

    fn compact_map_tools_overlay(
        &mut self,
        ctx: &egui::Context,
        canvas: Rect,
        view: &ViewModel,
        theme: &Theme,
        actions: &mut Vec<UiAction>,
    ) -> (Rect, Option<Rect>) {
        let dock_width = COMPACT_MAP_DOCK_WIDTH.min(canvas.width() - 16.0);
        let show_shortcut = canvas.width() >= COMPACT_MAP_DOCK_WIDTH + 16.0;
        let dock_area = egui::Area::new(Id::new("compact-map-tools"))
            .order(egui::Order::Foreground)
            .default_size(vec2(dock_width, COMPACT_MAP_DOCK_HEIGHT))
            .pivot(Align2::CENTER_BOTTOM)
            .constrain_to(canvas)
            .fixed_pos(canvas.center_bottom() - vec2(0.0, 8.0))
            .show(ctx, |ui| {
                theme.toolbar(ui);
                let dock = egui::Frame::new()
                    .fill(theme.surface)
                    .stroke(Stroke::new(1.0, theme.divider()))
                    .corner_radius(11.0)
                    .shadow(egui::epaint::Shadow {
                        offset: [0, 2],
                        blur: 10,
                        spread: 0,
                        color: Color32::from_black_alpha(38),
                    })
                    .inner_margin(egui::Margin::symmetric(6, 4))
                    .show(ui, |ui| {
                        let narrow = canvas.width() < 382.0;
                        let (pad, gap) = if narrow {
                            (2.0, 1.0)
                        } else if show_shortcut {
                            (7.0, 4.0)
                        } else {
                            (4.0, 3.0)
                        };
                        ui.spacing_mut().item_spacing = vec2(gap, 4.0);
                        ui.spacing_mut().button_padding = vec2(pad, 4.0);
                        ui.horizontal(|ui| {
                            let script = self.script;
                            let text_size = if narrow { 12.0 } else { 13.0 };
                            let toggle = |label: &str, selected: bool| {
                                let color = if selected { theme.accent } else { theme.text };
                                egui::Button::new(
                                    RichText::new(ui_text(label, script))
                                        .size(text_size)
                                        .color(color),
                                )
                                .selected(selected)
                            };
                            let coordinate_label = if show_shortcut {
                                "坐标 Ctrl+Q"
                            } else {
                                "坐标"
                            };
                            if ui
                                .button(RichText::new(self.t(coordinate_label)).size(text_size))
                                .on_hover_text(self.t("按坐标定位并导航（Ctrl+Q）"))
                                .clicked()
                            {
                                self.open_coordinate_popup();
                            }
                            if !narrow {
                                ui.separator();
                            }
                            if ui
                                .add_enabled(view.npc_supported, toggle("NPC", view.npc_visible))
                                .on_hover_text(self.t("显示或隐藏附近 NPC"))
                                .clicked()
                            {
                                self.npc_finder.close();
                                self.trail_panel.close();
                                actions.push(UiAction::SetNpcVisible(!view.npc_visible));
                            }
                            let finder_active = view.npc_finder.target_name().is_some();
                            let finder_enabled =
                                finder_active || (view.npc_supported && view.scene.is_some());
                            if ui
                                .add_enabled(
                                    finder_enabled,
                                    toggle("找NPC", finder_active || self.npc_finder.open),
                                )
                                .on_hover_text(if finder_enabled {
                                    self.t("按名称寻找 NPC，换图后继续寻找")
                                } else {
                                    self.t("开始读取当前地图后可用")
                                })
                                .clicked()
                            {
                                self.trail_panel.close();
                                self.compact_legend_open = false;
                                if self.npc_finder.open {
                                    self.npc_finder.close();
                                } else {
                                    self.npc_finder.open(&view.npc_finder);
                                }
                            }
                            if ui
                                .add(toggle("跟随", view.follow_player))
                                .on_hover_text(self.t("地图自动跟随角色位置"))
                                .clicked()
                            {
                                self.npc_finder.close();
                                self.trail_panel.close();
                                actions.push(UiAction::SetFollow(!view.follow_player));
                            }
                            if ui
                                .add(toggle("视界", view.sight_visible))
                                .on_hover_text(self.t("虚线框标出角色东南西北各 17 格的范围"))
                                .clicked()
                            {
                                self.trail_panel.close();
                                self.npc_finder.close();
                                actions.push(UiAction::SetSightVisible(!view.sight_visible));
                            }
                            let start_trail = !view.trail.recording && view.trail.map_count == 0;
                            let trail_button = ui
                                .add_enabled(
                                    view.scene.is_some() && (!start_trail || view.player.is_some()),
                                    toggle("轨迹", view.trail.recording || self.trail_panel.open),
                                )
                                .on_disabled_hover_text(self.t("读取到角色位置后可用"))
                                .on_hover_text(self.t(if start_trail {
                                    "从当前位置开始记录，跨图保留。再次点击管理轨迹"
                                } else if view.trail.recording {
                                    "正在记录，点击可暂停、隐藏或清空本图轨迹"
                                } else {
                                    "记录已暂停，点击管理轨迹"
                                }));
                            if view.trail.recording {
                                let r = trail_button.rect.shrink(3.0);
                                ui.painter().line_segment(
                                    [r.left_bottom(), r.right_bottom()],
                                    Stroke::new(1.8, theme.trail()),
                                );
                            }
                            if trail_button.clicked() {
                                self.npc_finder.close();
                                self.compact_legend_open = false;
                                if self.trail_panel.open {
                                    self.trail_panel.close();
                                } else if start_trail {
                                    actions.push(UiAction::SetTrailRecording(true));
                                } else {
                                    self.trail_panel.open = true;
                                }
                            }
                            if ui
                                .add(toggle(STAIR_GUIDANCE_LABEL, view.stair_guidance))
                                .on_hover_text(self.t(STAIR_GUIDANCE_HINT))
                                .clicked()
                            {
                                self.npc_finder.close();
                                self.trail_panel.close();
                                actions.push(UiAction::SetStairGuidance(!view.stair_guidance));
                            }
                            if !narrow {
                                ui.separator();
                            }
                            if ui
                                .add(toggle("图例", self.compact_legend_open))
                                .on_hover_text(self.t("查看或隐藏地图图例"))
                                .clicked()
                            {
                                self.npc_finder.close();
                                self.trail_panel.close();
                                self.compact_legend_open = !self.compact_legend_open;
                            }
                        });
                    });
                dock.inner
            });
        let dock_rect = ctx
            .memory(|memory| memory.area_rect(Id::new("compact-map-tools")))
            .unwrap_or(dock_area.response.rect);
        if dock_rect.left() > canvas.left() {
            debug_assert!(
                canvas.contains_rect(dock_rect),
                "compact map tools must stay inside the map: dock={dock_rect:?}, canvas={canvas:?}"
            );
        }

        let mut legend_rect = None;
        if self.compact_legend_open {
            let popup_width = COMPACT_MAP_LEGEND_WIDTH.min(canvas.width() - 16.0);
            let popup_left = (canvas.right() - 8.0 - popup_width).max(canvas.left() + 8.0);
            let popup_top = canvas.top() + 8.0;
            let legend_area = egui::Area::new(Id::new("compact-map-legend"))
                .order(egui::Order::Foreground)
                .fixed_pos(pos2(popup_left, popup_top))
                .show(ctx, |ui| {
                    let popup = egui::Frame::new()
                        .fill(Color32::from_rgba_unmultiplied(
                            theme.panel.r(),
                            theme.panel.g(),
                            theme.panel.b(),
                            210,
                        ))
                        .stroke(Stroke::new(
                            1.0,
                            Color32::from_rgba_unmultiplied(
                                theme.muted.r(),
                                theme.muted.g(),
                                theme.muted.b(),
                                110,
                            ),
                        ))
                        .corner_radius(9.0)
                        .shadow(egui::epaint::Shadow {
                            offset: [0, 2],
                            blur: 8,
                            spread: 0,
                            color: Color32::from_black_alpha(28),
                        })
                        .inner_margin(8.0)
                        .show(ui, |ui| {
                            ui.set_width(popup_width - 16.0);
                            let mut entries = vec![
                                (self.t("可通行"), theme.walkable),
                                (self.t("不可通行"), theme.wall),
                                (self.t("墙体内部"), theme.wall_interior),
                                (self.t("未探索"), theme.unexplored),
                                (self.t("楼梯 / 出口"), theme.selection),
                                (self.t("传送点"), theme.teleport),
                                (self.t("NPC"), theme.npc),
                                (self.t("道具坐标"), theme.clue),
                                (self.t("视界"), theme.sight()),
                                (self.t("轨迹"), theme.trail()),
                            ];
                            if view.ground_items_visible {
                                entries.push((self.t("地面物品"), GROUND_ITEM_COLOR));
                            }
                            if view.sharing.enabled {
                                entries.extend([
                                    (self.t("共享道路"), theme.shared_road()),
                                    (self.t("共享墙体"), theme.shared_wall()),
                                    (self.t("共享出口"), theme.shared_stair()),
                                ]);
                            }
                            ui.columns(3, |columns| {
                                for (index, (label, color)) in entries.into_iter().enumerate() {
                                    compact_legend_row(&mut columns[index % 3], &label, color);
                                }
                            });
                        });
                    popup.inner
                });
            let popup_rect = ctx
                .memory(|memory| memory.area_rect(Id::new("compact-map-legend")))
                .unwrap_or(legend_area.response.rect);
            legend_rect = Some(popup_rect);
            if popup_rect.left() > canvas.left() {
                debug_assert!(
                    canvas.contains_rect(popup_rect),
                    "map legend must stay inside the map: legend={popup_rect:?}, canvas={canvas:?}"
                );
            }
            let pointer = ctx.input(|input| {
                input
                    .pointer
                    .any_click()
                    .then(|| input.pointer.interact_pos())
                    .flatten()
            });
            if pointer.is_some_and(|pointer| {
                !popup_rect.contains(pointer) && !dock_rect.contains(pointer)
            }) {
                self.compact_legend_open = false;
            }
        }
        (dock_rect, legend_rect)
    }

    fn map_heading(
        &mut self,
        ui: &mut egui::Ui,
        view: &ViewModel,
        theme: &Theme,
        actions: &mut Vec<UiAction>,
    ) {
        let narrow = ui.available_width() < 480.0;
        let name = if view.map_name.trim().is_empty() {
            self.t("地图名未识别")
        } else {
            view.map_name.trim().to_owned()
        };
        egui::Frame::new()
            .fill(theme.panel)
            .inner_margin(egui::Margin::symmetric(if narrow { 6 } else { 14 }, 6))
            .show(ui, |ui| {
                theme.toolbar(ui);
                ui.spacing_mut().button_padding = vec2(if narrow { 4.0 } else { 8.0 }, 4.0);
                ui.spacing_mut().item_spacing.x = if narrow { 3.0 } else { 5.0 };
                ui.allocate_ui_with_layout(
                    vec2(ui.available_width(), 26.0),
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| {
                        let center = self.t(if narrow { "居中" } else { "居中角色" });
                        if ui
                            .add_enabled(
                                view.player.is_some(),
                                egui::Button::new(center).fill(theme.surface),
                            )
                            .on_hover_text(self.t("将地图重新居中到角色"))
                            .clicked()
                        {
                            if let Some(player) = view.player {
                                self.center =
                                    pos2(player.east as f32 + 0.5, player.south as f32 + 0.5);
                                self.manual_pan = false;
                            }
                        }
                        let mut zoom = self.zoom;
                        if ui
                            .add_sized([26.0, 26.0], egui::Button::new("+").fill(theme.surface))
                            .on_hover_text(self.t("放大"))
                            .clicked()
                        {
                            zoom *= 1.25;
                        }
                        if ui
                            .add_sized(
                                [54.0, 26.0],
                                egui::Button::new(format!("{:.0}%", self.zoom * 100.0))
                                    .fill(theme.surface),
                            )
                            .on_hover_text(self.t("恢复 100%"))
                            .clicked()
                        {
                            zoom = 1.0;
                        }
                        if ui
                            .add_sized([26.0, 26.0], egui::Button::new("−").fill(theme.surface))
                            .on_hover_text(self.t("缩小"))
                            .clicked()
                        {
                            zoom /= 1.25;
                        }
                        zoom = zoom.clamp(1.0, 16.0);
                        if zoom != self.zoom {
                            self.zoom = zoom;
                            actions.push(UiAction::SetZoom(zoom));
                        }
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            let title = RichText::new(&name)
                                .size(if narrow { 13.0 } else { 16.0 })
                                .strong()
                                .color(theme.text);
                            ui.add(egui::Label::new(title).truncate())
                                .on_hover_text(format!("{} · {name}", self.t("当前地图")));
                        });
                    },
                );
            });
    }

    fn central_map(
        &mut self,
        root_ui: &mut egui::Ui,
        view: &ViewModel,
        theme: &Theme,
        actions: &mut Vec<UiAction>,
        compact: bool,
    ) {
        let ctx = root_ui.ctx().clone();
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(theme.panel))
            .show(root_ui, |ui| {
                if view.scene.is_some() {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    self.map_heading(ui, view, theme, actions);
                }
                let available = ui.available_size();
                let (canvas, response) = ui.allocate_exact_size(
                    available.max(vec2(240.0, 160.0)),
                    Sense::click_and_drag(),
                );
                let painter = ui.painter_at(canvas);
                let Some(scene) = view.scene.as_ref() else {
                    if compact {
                        let (dock_rect, _) = self.compact_map_tools_overlay(
                            &ctx,
                            canvas,
                            view,
                            theme,
                            actions,
                        );
                        let _ = if self.npc_finder.open {
                            show_search_popup(
                                &ctx,
                                canvas,
                                dock_rect,
                                &mut self.npc_finder,
                                &view.npc_finder,
                                view.chinese_script,
                                theme,
                                actions,
                            )
                        } else {
                            show_status_overlay(
                                &ctx,
                                canvas,
                                dock_rect,
                                &view.npc_finder,
                                theme,
                                view.chinese_script,
                                actions,
                            )
                        };
                    }
                    painter.text(
                        canvas.center(),
                        Align2::CENTER_CENTER,
                        match &view.connection {
                            ConnectionStatus::Stopped => {
                                self.t("选择要读取的游戏窗口，再点击“开始读取”")
                            }
                            ConnectionStatus::WaitingForLogin => self.t("等待角色登入…"),
                            ConnectionStatus::Error(message) => message.clone(),
                            ConnectionStatus::Online => self.t("正在读取地图…"),
                        },
                        egui::FontId::proportional(17.0),
                        theme.muted,
                    );
                    if self.hovered_map_marker.take().is_some() {
                        ctx.request_repaint();
                    }
                    return;
                };
                painter.rect_filled(canvas, 0.0, theme.wall_interior);
                let (dock_rect, legend_rect) = if compact {
                    self.compact_map_tools_overlay(&ctx, canvas, view, theme, actions)
                } else {
                    (Rect::NOTHING, None)
                };
                let tool_popup_rect = if self.trail_panel.open {
                    self.trail_panel.show(&ctx, canvas, dock_rect, view, theme, actions)
                } else if self.npc_finder.open {
                    show_search_popup(
                        &ctx,
                        canvas,
                        dock_rect,
                        &mut self.npc_finder,
                        &view.npc_finder,
                        view.chinese_script,
                        theme,
                        actions,
                    )
                } else {
                    show_status_overlay(
                        &ctx,
                        canvas,
                        dock_rect,
                        &view.npc_finder,
                        theme,
                        view.chinese_script,
                        actions,
                    )
                };
                self.ensure_texture(&ctx, scene);
                let nearby_guidance = if view.stair_guidance
                    && !self.trail_panel.open
                    && !view.npc_finder.overlays_map()
                    && !self.npc_finder.open
                {
                    nearby_exit_guidance(view.player, &scene.stairs, &scene.teleports).filter(
                        |guidance| {
                            view.route
                                .as_ref()
                                .is_none_or(|route| route.target == guidance.cell)
                        },
                    )
                } else {
                    None
                };
                let gathering_areas = current_map_gathering_areas(view);
                let gathering_area_text = (!gathering_areas.is_empty()).then(|| {
                    gathering_area_notice_text(&gathering_areas, view.chinese_script)
                });
                let gathering_area_color = gathering_areas
                    .first()
                    .map(|item| item.color)
                    .unwrap_or([90, 132, 168]);
                let gathering_area_width = gathering_area_notice_width(canvas.width());
                let gathering_area_galley = gathering_area_text.as_ref().map(|text| {
                    painter.layout(
                        text.clone(),
                        egui::FontId::proportional(12.5),
                        theme.text,
                        gathering_area_width - 34.0,
                    )
                });
                let gathering_area_rect = gathering_area_galley.as_ref().map(|galley| {
                    Rect::from_min_size(
                        pos2(canvas.left() + 12.0, canvas.top() + 8.0),
                        vec2(gathering_area_width, galley.size().y + 14.0),
                    )
                });
                let guidance_is_route = nearby_guidance.is_some_and(|guidance| {
                    view.route
                        .as_ref()
                        .is_some_and(|route| route.target == guidance.cell)
                });
                let guidance_remaining = if guidance_is_route {
                    view.route
                        .as_ref()
                        .map(|route| route.path.len().saturating_sub(1) as i32)
                        .unwrap_or(0)
                } else {
                    nearby_guidance.map_or(0, |guidance| guidance.distance)
                };
                let guidance_color = if nearby_guidance.is_some_and(|g| view.sharing.stairs.contains(&g.cell)) {
                    theme.shared_stair()
                } else {
                    theme.selection
                };
                let guidance_rect = nearby_guidance.map(|_| {
                    let width = guidance_banner_width(canvas.width());
                    let top = if compact {
                        (canvas.bottom()
                            - 8.0
                            - COMPACT_MAP_DOCK_HEIGHT
                            - 8.0
                            - 40.0)
                            .max(canvas.top() + 8.0)
                    } else {
                        let mut top = canvas.top() + 8.0;
                        if let Some(obstacle) = gathering_area_rect {
                            if canvas.center().x - width * 0.5 < obstacle.right() + 8.0
                                && top < obstacle.bottom() + 8.0
                            {
                                top = obstacle.bottom() + 8.0;
                            }
                        }
                        top
                    };
                    Rect::from_min_size(
                        pos2(canvas.center().x - width * 0.5, top),
                        vec2(width, 40.0),
                    )
                });
                if compact {
                    if let Some(rect) = guidance_rect {
                        let dock_top = canvas.bottom() - 8.0 - COMPACT_MAP_DOCK_HEIGHT;
                        debug_assert!(
                            rect.bottom() <= dock_top - 8.0 + 0.5,
                            "compact guidance must sit above the tools dock: guidance={rect:?}, dock_top={dock_top}"
                        );
                    }
                }
                let pointer_on_guidance = guidance_rect.is_some_and(|rect| {
                    response
                        .hover_pos()
                        .is_some_and(|pointer| rect.contains(pointer))
                });
                let pointer_on_tool_popup = response
                    .hover_pos()
                    .is_some_and(|pointer| tool_popup_rect.contains(pointer));
                let pointer_on_map_chrome = pointer_on_guidance
                    || pointer_on_tool_popup
                    || response
                        .hover_pos()
                        .is_some_and(|pointer| gathering_area_rect.is_some_and(|rect| rect.contains(pointer)))
                    || response.hover_pos().is_some_and(|pointer| {
                        dock_rect.contains(pointer)
                            || legend_rect.is_some_and(|rect| rect.contains(pointer))
                    });
                if pointer_on_guidance && !guidance_is_route {
                    ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                if response.clicked() && pointer_on_guidance && !guidance_is_route {
                    if let Some(guidance) = nearby_guidance {
                        actions.push(UiAction::SelectItem {
                            key: guidance.key(),
                            cell: guidance.cell,
                        });
                    }
                }

                let map_size = vec2(scene.pixels.width as f32, scene.pixels.height as f32);
                let map_center = pos2(map_size.x * 0.5, map_size.y * 0.5);
                // Fit the whole map above the persistent toolbar. Keep the full canvas
                // for clipping so zoomed terrain can still extend behind the controls.
                let mut viewport = canvas;
                if compact {
                    viewport.max.y = dock_rect.top();
                }
                let (base_cw, base_ch) = fit_isometric_cells(map_size, viewport.size());
                let mut cw = base_cw * self.zoom;
                let mut ch = base_ch * self.zoom;
                if response.hovered() && !pointer_on_map_chrome {
                    let wheel_steps = ui.input(|input| {
                        input
                            .events
                            .iter()
                            .filter_map(|event| match event {
                                egui::Event::MouseWheel { unit, delta, .. } => Some(match unit {
                                    egui::MouseWheelUnit::Line => delta.y,
                                    egui::MouseWheelUnit::Point => delta.y / 40.0,
                                    egui::MouseWheelUnit::Page => delta.y * 10.0,
                                }),
                                _ => None,
                            })
                            .sum::<f32>()
                    });
                    if wheel_steps.abs() > f32::EPSILON {
                        let new_zoom = (self.zoom * 1.25_f32.powf(wheel_steps)).clamp(1.0, 16.0);
                        if (new_zoom - self.zoom).abs() > f32::EPSILON {
                            if let Some(cursor) = response.hover_pos() {
                                self.center = center_after_cursor_zoom(
                                    self.center,
                                    viewport.center(),
                                    cursor,
                                    base_cw,
                                    base_ch,
                                    self.zoom,
                                    new_zoom,
                                );
                            }
                            self.zoom = new_zoom;
                            cw = base_cw * new_zoom;
                            ch = base_ch * new_zoom;
                            if new_zoom <= 1.001 {
                                self.center = map_center;
                                self.manual_pan = false;
                            } else {
                                self.manual_pan = true;
                            }
                            actions.push(UiAction::SetZoom(new_zoom));
                        }
                    }
                }
                if let Some(player) = view.player {
                    if self.zoom <= 1.001 {
                        self.center = map_center;
                    } else if view.follow_player && !self.manual_pan {
                        let target = pos2(player.east as f32 + 0.5, player.south as f32 + 0.5);
                        self.center = self.center.lerp(target, 0.36);
                    }
                }
                if response.dragged() && !pointer_on_map_chrome {
                    self.manual_pan = true;
                    let delta = isometric_inverse(response.drag_delta(), cw, ch);
                    self.center -= delta;
                }
                let origin = viewport.center() - isometric_raw(self.center.x, self.center.y, cw, ch);
                let to_screen_world =
                    |east: f32, south: f32| origin + isometric_raw(east, south, cw, ch);
                if let Some((_, texture)) = &self.texture {
                    paint_isometric_map(&painter, texture, map_size, to_screen_world, theme);
                }

                if let Some(hover) = response.hover_pos().filter(|pointer| {
                    !pointer_on_map_chrome
                        && !guidance_rect.is_some_and(|rect| rect.contains(*pointer))
                        && !gathering_area_rect.is_some_and(|rect| rect.contains(*pointer))
                }) {
                    let map_position = isometric_inverse(hover - origin, cw, ch);
                    let east = map_position.x.floor() as i32;
                    let south = map_position.y.floor() as i32;
                    self.hover_cell = (east >= 0
                        && south >= 0
                        && east < scene.pixels.width as i32
                        && south < scene.pixels.height as i32)
                        .then_some(Cell::new(east, south));
                } else {
                    self.hover_cell = None;
                }
                let to_screen = |cell: Cell| {
                    to_screen_world(cell.east as f32 + 0.5, cell.south as f32 + 0.5)
                };
                paint_trail(&painter, &view.trail, to_screen, theme);
                if let Some(player) = view.player.filter(|_| view.sight_visible) {
                    paint_sight(&painter, player, map_size, to_screen_world, theme);
                }
                let marker_centers = overlapping_marker_centers(
                    &scene.gathering,
                    &view.live_annotations,
                    to_screen,
                );
                let mut hover_markers = Vec::with_capacity(
                    scene.stairs.len()
                        + scene.teleports.len()
                        + scene.npcs.len()
                        + scene.ground_items.len()
                        + scene.clues.len()
                        + scene.gathering.len()
                        + view.live_annotations.len(),
                );
                for item in &scene.ground_items {
                    hover_markers.push(HoveredMapMarker {
                        key: item.key.clone(),
                        cell: item.cell,
                        position: to_screen(item.cell),
                        radius: 12.0,
                        priority: 35,
                        tooltip: Some(format!(
                            "{} · {} · {} {}, {} {}",
                            self.t("地面物品"), item.name,
                            self.t("东"), item.cell.east, self.t("南"), item.cell.south
                        )),
                        kind: HoveredMarkerKind::Standard,
                        navigates_on_click: true,
                    });
                }
                for point in &scene.stairs {
                    let name = stair_label(view, point);
                    hover_markers.push(HoveredMapMarker {
                        key: stair_marker_key(point.cell),
                        cell: point.cell,
                        position: to_screen(point.cell),
                        radius: 12.0,
                        priority: 10,
                        tooltip: Some(format!(
                            "{name} · 东 {}, 南 {}",
                            point.cell.east, point.cell.south
                        )),
                        kind: HoveredMarkerKind::Standard,
                        navigates_on_click: true,
                    });
                }
                for teleport in &scene.teleports {
                    hover_markers.push(HoveredMapMarker {
                        key: teleport_marker_key(teleport.anchor),
                        cell: teleport.anchor,
                        position: to_screen_world(teleport.center[0], teleport.center[1]),
                        radius: 13.0,
                        priority: 20,
                        tooltip: Some(teleport_tooltip_text(teleport, self.script)),
                        kind: HoveredMarkerKind::Standard,
                        navigates_on_click: true,
                    });
                }
                if view.npc_visible {
                    for npc in &scene.npcs {
                        hover_markers.push(HoveredMapMarker {
                            key: npc.key.clone(),
                            cell: npc.cell,
                            position: to_screen(npc.cell),
                            radius: 14.0,
                            priority: 30,
                            tooltip: Some(format!(
                                "NPC · {} · 东 {}, 南 {}",
                                npc.name, npc.cell.east, npc.cell.south
                            )),
                            kind: HoveredMarkerKind::Standard,
                            navigates_on_click: true,
                        });
                    }
                }
                for clue in &scene.clues {
                    hover_markers.push(HoveredMapMarker {
                        key: clue.key.clone(),
                        cell: clue.cell,
                        position: to_screen(clue.cell),
                        radius: 13.0,
                        priority: 40,
                        tooltip: Some(format!(
                            "{} · {} · 东 {}, 南 {}",
                            self.t("道具坐标"),
                            clue.name,
                            clue.cell.east,
                            clue.cell.south
                        )),
                        kind: HoveredMarkerKind::Standard,
                        navigates_on_click: true,
                    });
                }
                for (index, point) in scene.gathering.iter().enumerate() {
                    let position = marker_centers.gathering[index];
                    hover_markers.push(HoveredMapMarker {
                        key: point.key.clone(),
                        cell: point.cell,
                        position,
                        radius: 16.0,
                        priority: 25,
                        tooltip: Some(gathering_tooltip_text(point, self.script)),
                        kind: HoveredMarkerKind::Gathering,
                        navigates_on_click: point.precision == CoordinatePrecision::Exact,
                    });
                }
                for (annotation, position) in view
                    .live_annotations
                    .iter()
                    .zip(&marker_centers.annotations)
                {
                    let kind = annotation_kind_label(annotation.kind, self.script);
                    let tooltip = if annotation.note.is_empty() {
                        format!(
                            "{kind} · {}\n方案：{}\n东 {}, 南 {}\n备注：无",
                            annotation.name,
                            annotation.scheme_name,
                            annotation.cell.east,
                            annotation.cell.south
                        )
                    } else {
                        format!(
                            "{kind} · {}\n方案：{}\n东 {}, 南 {}\n备注：{}",
                            annotation.name,
                            annotation.scheme_name,
                            annotation.cell.east,
                            annotation.cell.south,
                            annotation.note
                        )
                    };
                    hover_markers.push(HoveredMapMarker {
                        key: annotation.id.clone(),
                        cell: annotation.cell,
                        position: *position,
                        radius: 18.0,
                        priority: 50,
                        tooltip: Some(tooltip),
                        kind: HoveredMarkerKind::Annotation,
                        navigates_on_click: true,
                    });
                }
                let map_pointer = response
                    .hover_pos()
                    .filter(|_| !pointer_on_map_chrome);
                let hovered_marker = map_pointer
                    .and_then(|pointer| hovered_marker_at(pointer, &hover_markers));
                let hovered_route = hovered_live_route(
                    map_pointer,
                    hovered_marker,
                    &view.live_routes,
                    to_screen,
                );
                let hovered_key = hovered_marker.map(|marker| marker.key.clone());
                if self.hovered_map_marker != hovered_key {
                    self.hovered_map_marker = hovered_key;
                    ctx.request_repaint();
                }
                if let Some(marker) = hovered_marker {
                    ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                    if response.clicked() && !response.double_clicked() {
                        actions.push(marker.click_action());
                    }
                } else if response.double_clicked() && !pointer_on_map_chrome {
                    if let Some(cell) = self.hover_cell {
                        actions.push(UiAction::Navigate(cell));
                    }
                }
                if let Some(route) = view.route.as_ref() {
                    let points: Vec<Pos2> =
                        route.path.iter().map(|cell| to_screen(*cell)).collect();
                    paint_navigation_path(&painter, &points, theme, route.uses_unknown || route.approximate);
                }
                for route in &view.live_routes {
                    if !route.visible {
                        continue;
                    }
                    let points: Vec<Pos2> = route
                        .waypoints
                        .iter()
                        .map(|cell| to_screen(*cell))
                        .collect();
                    paint_saved_route(
                        &painter,
                        &points,
                        route_style_color(route.style, route.accent),
                        route.direction == RouteDirection::Forward,
                        route.style != RouteStyle::Recommended,
                        false,
                    );
                }
                for point in &scene.stairs {
                    let center = to_screen(point.cell);
                    let color = if view.sharing.stairs.contains(&point.cell) {
                        theme.shared_stair()
                    } else {
                        theme.selection
                    };
                    painter.circle_filled(center, 5.0, color);
                    painter.circle_stroke(center, 5.5, Stroke::new(1.5, theme.surface));
                }
                for teleport in &scene.teleports {
                    let center = to_screen_world(teleport.center[0], teleport.center[1]);
                    paint_teleport(&painter, center, theme);
                }
                for (index, point) in scene.gathering.iter().enumerate() {
                    let center = marker_centers.gathering[index];
                    let icon_texture = point.icon_path.as_deref().and_then(|path| {
                        self.gathering_icons
                            .texture(&ctx, path)
                            .map(TextureHandle::id)
                    });
                    paint_gathering_icon(
                        &painter,
                        center,
                        point,
                        view.gathering.selected_item.as_deref() == Some(point.item_id.as_str()),
                        self.blink_epoch.elapsed().as_millis() / 420,
                        icon_texture,
                    );
                }
                for (annotation, center) in view
                    .live_annotations
                    .iter()
                    .zip(&marker_centers.annotations)
                {
                    paint_annotation_marker(
                        &painter,
                        *center,
                        annotation,
                        false,
                    );
                }
                for item in &scene.ground_items {
                    paint_ground_item(&painter, to_screen(item.cell), &item.name, theme);
                }
                if view.npc_visible {
                    for npc in &scene.npcs {
                        let center = to_screen(npc.cell);
                        painter.circle(center, 5.5, theme.npc, Stroke::new(1.6, theme.surface));
                    }
                }
                if let Some((cell, true, _)) = view.npc_finder.found_target() {
                    paint_found_target(
                        &painter,
                        to_screen(cell),
                        self.blink_epoch.elapsed(),
                        theme.selection,
                    );
                }
                for clue in &scene.clues {
                    let center = to_screen(clue.cell);
                    let points = vec![
                        center + vec2(0.0, -7.0),
                        center + vec2(7.0, 0.0),
                        center + vec2(0.0, 7.0),
                        center + vec2(-7.0, 0.0),
                    ];
                    painter.add(Shape::convex_polygon(
                        points,
                        theme.clue,
                        Stroke::new(1.0, Color32::WHITE),
                    ));
                }
                if let Some(selected) = view.selected_cell {
                    let target = to_screen(selected);
                    let radius = (cw * 0.55).clamp(7.5, 15.0);
                    painter.circle_stroke(target, radius, Stroke::new(5.0, theme.surface));
                    painter.circle_stroke(target, radius, Stroke::new(2.8, theme.selection));
                }
                if let Some(player) = view.player {
                    let center = to_screen(player);
                    painter.circle_filled(center, 12.0, theme.route.gamma_multiply(0.22));
                    painter.circle(center, 7.0, theme.route, Stroke::new(2.0, theme.surface));
                    painter.circle_filled(center, 2.3, theme.surface);
                }
                if let (Some(guidance), Some(player)) = (nearby_guidance, view.player) {
                    let from = to_screen(player);
                    let target = to_screen_world(guidance.center.x, guidance.center.y);
                    let delta = target - from;
                    if delta.length_sq() > 4.0 {
                        let direction = delta.normalized();
                        let length = delta.length().clamp(34.0, 72.0);
                        let end = from + direction * length;
                        let perpendicular = vec2(-direction.y, direction.x);
                        for (width, color) in [(7.0, Color32::BLACK), (3.5, guidance_color)] {
                            painter.line_segment([from, end], Stroke::new(width, color));
                            painter.line_segment(
                                [end, end - direction * 11.0 + perpendicular * 6.0],
                                Stroke::new(width, color),
                            );
                            painter.line_segment(
                                [end, end - direction * 11.0 - perpendicular * 6.0],
                                Stroke::new(width, color),
                            );
                        }
                    }
                    let phase = (self.blink_epoch.elapsed().as_secs_f32() % 1.0).min(1.0);
                    let alpha = (210.0 * (1.0 - phase) + 55.0) as u8;
                    let color = Color32::from_rgba_unmultiplied(
                        guidance_color.r(),
                        guidance_color.g(),
                        guidance_color.b(),
                        alpha,
                    );
                    painter.circle_stroke(target, 12.0 + phase * 5.0, Stroke::new(2.5, color));
                }
                if let Some(marker) = hovered_marker {
                    let radius = (marker.radius - 1.0).max(10.0);
                    painter.circle_stroke(
                        marker.position,
                        radius + 2.0,
                        Stroke::new(4.5, Color32::from_black_alpha(105)),
                    );
                    painter.circle_stroke(
                        marker.position,
                        radius,
                        Stroke::new(2.5, theme.accent),
                    );
                }
                if let (Some(galley), Some(rect)) =
                    (&gathering_area_galley, gathering_area_rect)
                {
                    paint_gathering_area_notice(
                        &painter,
                        rect,
                        galley,
                        gathering_area_color,
                        theme,
                    );
                }
                if let (Some(cursor), Some(cell)) = (response.hover_pos(), self.hover_cell) {
                    let route_tooltip = hovered_route
                        .map(|route| saved_route_tooltip_text(route, view.chinese_script));
                    let route_is_hovered = route_tooltip.is_some();
                    let mut raw = hovered_marker
                        .and_then(|marker| marker.tooltip.as_ref())
                        .cloned()
                        .or(route_tooltip)
                        .unwrap_or_else(|| format!("东 {}, 南 {}", cell.east, cell.south));
                    if hovered_marker.is_some_and(|marker| marker.navigates_on_click) {
                        raw.push_str("\n单击导航");
                    }
                    let text = if route_is_hovered {
                        raw
                    } else {
                        ui_text(&raw, view.chinese_script)
                    };
                    let text_color = theme.text;
                    let tooltip_size = if hovered_marker
                        .is_some_and(|marker| marker.kind == HoveredMarkerKind::Annotation)
                    {
                        14.5
                    } else {
                        13.5
                    };
                    let galley = painter.layout(
                        text,
                        egui::FontId::proportional(tooltip_size),
                        text_color,
                        320.0,
                    );
                    let tooltip =
                        hover_tooltip_rect(cursor, galley.size() + vec2(14.0, 8.0), canvas);
                    painter.rect_filled(
                        tooltip.translate(vec2(2.0, 2.0)),
                        5.0,
                        Color32::from_black_alpha(45),
                    );
                    painter.rect_filled(tooltip, 5.0, theme.surface);
                    painter.rect_stroke(
                        tooltip,
                        5.0,
                        Stroke::new(1.0, theme.muted),
                        egui::StrokeKind::Inside,
                    );
                    painter.galley(tooltip.min + vec2(7.0, 4.0), galley, text_color);
                }
                if let (Some(guidance), Some(rect)) = (nearby_guidance, guidance_rect) {
                    painter.rect_filled(
                        rect.translate(vec2(0.0, 2.0)),
                        10.0,
                        Color32::from_black_alpha(55),
                    );
                    painter.rect_filled(rect, 10.0, theme.panel);
                    painter.rect_stroke(
                        rect,
                        10.0,
                        Stroke::new(1.5, guidance_color),
                        egui::StrokeKind::Inside,
                    );
                    let symbol = if guidance.distance == 0 {
                        "✓"
                    } else {
                        guidance.arrow
                    };
                    painter.text(
                        pos2(rect.left() + 26.0, rect.center().y),
                        Align2::CENTER_CENTER,
                        symbol,
                        egui::FontId::proportional(24.0),
                        guidance_color,
                    );
                    let raw_name = guidance
                        .name
                        .map(|name| format!("◆ {name}"))
                        .unwrap_or_else(|| guidance.marker_name().to_owned());
                    let name = self.t(&raw_name);
                    let text = if guidance.distance == 0 {
                        self.t(&format!("{name} · 已到达"))
                    } else if guidance_is_route {
                        self.t(&format!("{name} · 正在导航 · 还差 {guidance_remaining} 步"))
                    } else {
                        self.t(&format!(
                            "{name} · 还差 {} 格 · 点击导航",
                            guidance.distance
                        ))
                    };
                    painter.text(
                        pos2(rect.left() + 50.0, rect.center().y),
                        Align2::LEFT_CENTER,
                        text,
                        egui::FontId::proportional(14.0),
                        theme.text,
                    );
                }
            });
    }

    fn ensure_texture(&mut self, ctx: &egui::Context, scene: &MapScene) {
        if self
            .texture
            .as_ref()
            .is_some_and(|(revision, _)| *revision == scene.revision)
        {
            return;
        }
        let image = egui::ColorImage::from_rgba_unmultiplied(
            [scene.pixels.width, scene.pixels.height],
            &scene.pixels.rgba,
        );
        let texture = ctx.load_texture(
            format!("map-{}-{}", scene.key, scene.revision),
            image,
            TextureOptions::NEAREST,
        );
        self.texture = Some((scene.revision, texture));
    }

    fn bottom_bar(
        &mut self,
        root_ui: &mut egui::Ui,
        view: &ViewModel,
        theme: &Theme,
        actions: &mut Vec<UiAction>,
        compact: bool,
    ) {
        let game_time = current_game_time();
        let game_time_color = game_period_color(game_time.period, theme);
        let game_time_tooltip = self.game_time_tooltip(game_time);
        let root_rect = root_ui.max_rect();
        let bottom_panel = egui::Panel::bottom("bottom-status")
            .exact_size(42.0)
            .frame(
                egui::Frame::new()
                    .fill(theme.surface)
                    .inner_margin(egui::Margin::symmetric(6, 5)),
            )
            .show(root_ui, |ui| {
                if compact {
                    theme.toolbar(ui);
                    let slim = ui.available_width() < 710.0;
                    let tight = ui.available_width() < 600.0 || view.elevation_available;
                    ui.spacing_mut().item_spacing.x = if slim { 4.0 } else { 8.0 };
                    ui.spacing_mut().button_padding.x = if slim { 5.0 } else { 9.0 };
                    ui.horizontal_centered(|ui| {
                        if let Some(error) = &view.status_error {
                            let reserved = if view.route.is_some() { 360.0 } else { 248.0 };
                            let error_width = (ui.available_width() - reserved).max(80.0);
                            ui.add_sized(
                                [error_width, 20.0],
                                egui::Label::new(
                                    RichText::new(error).small().color(theme.route_unknown),
                                )
                                .truncate(),
                            )
                            .on_hover_text(error);
                        } else {
                            if let Some(path) = view.map_path.as_ref().filter(|_| !tight) {
                                let file_name = map_file_name(path).unwrap_or(path.as_str());
                                ui.label(RichText::new(file_name).strong().color(theme.accent))
                                    .on_hover_text(path);
                                ui.separator();
                            }
                            let position = if let Some(player) = view.player {
                                ui.label(self.t(&format!("角色位置 {}", format_cell(player))))
                            } else {
                                ui.label(RichText::new(self.t("角色位置 --")).color(theme.muted))
                            };
                            if let Some(path) = &view.map_path {
                                position.on_hover_text(path);
                            }
                            ui.separator();
                            let clock = if slim || tight {
                                self.t(&format!(
                                    "{} {:02}:{:02}",
                                    game_time.period.label(),
                                    game_time.remaining_seconds / 60,
                                    game_time.remaining_seconds % 60
                                ))
                            } else {
                                self.t(&game_time.display_label())
                            };
                            ui.label(RichText::new(clock).strong().color(game_time_color))
                                .on_hover_text(game_time_tooltip.clone());
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if view.elevation_available && ui.button(self.t("管理员重启")).clicked()
                            {
                                actions.push(UiAction::RelaunchElevated);
                            }
                            if ui.button(self.t("关于")).clicked() {
                                self.modal = Some(Modal::About);
                            }
                            if view.support_author_available
                                && ui.button(self.t("支持作者")).clicked()
                            {
                                self.modal = Some(Modal::Support);
                            }
                            if ui.button(self.t("使用说明")).clicked() {
                                self.modal = Some(Modal::Guide);
                            }
                            if view.route.is_some() && ui.button(self.t("取消导航 Esc")).clicked()
                            {
                                actions.push(UiAction::CancelNavigation);
                            }
                        });
                    });
                    return;
                }
                ui.horizontal(|ui| {
                    if let Some(path) = &view.map_path {
                        let file_name = map_file_name(path).unwrap_or(path.as_str());
                        ui.label(RichText::new(file_name).strong().color(theme.accent))
                            .on_hover_text(path);
                        ui.separator();
                    }
                    if let Some(player) = view.player {
                        ui.label(self.t(&format!("角色位置 {}", format_cell(player))));
                    } else {
                        ui.label(RichText::new(self.t("角色位置 --")).color(theme.muted));
                    }
                    ui.separator();
                    ui.label(
                        RichText::new(self.t(&game_time.display_label()))
                            .strong()
                            .color(game_time_color),
                    )
                    .on_hover_text(game_time_tooltip.clone());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if view.elevation_available && ui.button(self.t("管理员重启")).clicked()
                        {
                            actions.push(UiAction::RelaunchElevated);
                        }
                        if ui.button(self.t("关于")).clicked() {
                            self.modal = Some(Modal::About);
                        }
                        if view.support_author_available && ui.button(self.t("支持作者")).clicked()
                        {
                            self.modal = Some(Modal::Support);
                        }
                        if ui.button(self.t("使用说明")).clicked() {
                            self.modal = Some(Modal::Guide);
                        }
                        if view.route.is_some() && ui.button(self.t("取消导航 Esc")).clicked() {
                            actions.push(UiAction::CancelNavigation);
                        }
                    });
                });
                if let Some(error) = &view.status_error {
                    ui.label(RichText::new(error).small().color(theme.route_unknown));
                }
            });
        debug_assert!(
            bottom_panel.response.rect.top() >= root_rect.top() - 0.5
                && bottom_panel.response.rect.bottom() <= root_rect.bottom() + 0.5,
            "bottom bar must stay inside the root viewport: bar={:?}, root={root_rect:?}",
            bottom_panel.response.rect
        );
    }

    fn modals(&mut self, ctx: &egui::Context, view: &ViewModel, actions: &mut Vec<UiAction>) {
        let Some(modal) = self.modal else {
            return;
        };
        if modal == Modal::Coordinate {
            self.coordinate_popup(ctx, view, actions);
            return;
        }
        if modal == Modal::Support && !view.support_author_available {
            self.modal = None;
            return;
        }
        let mut open = true;
        let title = self.t(match modal {
            Modal::Coordinate => "坐标定位",
            Modal::Guide => "使用说明",
            Modal::About => "关于",
            Modal::Support => "支持作者",
            Modal::Settings => "设置",
        });
        let content_rect = ctx.content_rect();
        let preferred_width: f32 = if matches!(modal, Modal::Guide | Modal::Settings) {
            560.0
        } else {
            430.0
        };
        let modal_width = preferred_width.min((content_rect.width() - 40.0).max(280.0));
        let scroll_height = (content_rect.height() - 104.0).max(140.0);
        let title = if modal == Modal::Settings {
            RichText::new(title).size(22.0).strong()
        } else {
            RichText::new(title)
        };
        egui::Window::new(title)
            .id(Id::new("heimowan-modal"))
            .collapsible(false)
            .resizable(modal == Modal::Guide)
            .default_width(modal_width)
            .min_width(modal_width)
            .max_width(modal_width)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .open(&mut open)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("heimowan-modal-scroll")
                    .max_height(scroll_height)
                    .auto_shrink([false, true])
                    .show(ui, |ui| match modal {
                        Modal::Coordinate => {
                            unreachable!("coordinate uses its dedicated compact popup")
                        }
                        Modal::Guide => self.guide_modal(ui, view),
                        Modal::About => self.about_modal(ui, view),
                        Modal::Support => self.support_modal(ui, view),
                        Modal::Settings => self.settings_modal(ui, view, actions),
                    });
            });
        if !open {
            self.modal = None;
        }
        if ctx.input(|input| input.key_pressed(Key::Escape)) {
            self.modal = None;
        }
    }

    fn coordinate_popup(
        &mut self,
        ctx: &egui::Context,
        view: &ViewModel,
        actions: &mut Vec<UiAction>,
    ) {
        let content_rect = ctx.content_rect();
        let popup_width = 400.0_f32.min((content_rect.width() - 40.0).max(300.0));
        let accent = ctx.style_of(ctx.theme()).visuals.selection.stroke.color;
        let mut close = false;
        let coordinate_hint = self.t("输入坐标或粘贴攻略，如 561,387");
        let supported_formats = self.t("支持 561 387、561,387、561，387 及全角数字");
        egui::Window::new(self.t("坐标定位"))
            .id(Id::new("heimowan-coordinate-popup"))
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .movable(false)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .default_width(popup_width)
            .min_width(popup_width)
            .max_width(popup_width)
            .frame(
                egui::Frame::new()
                    .fill(ctx.style_of(ctx.theme()).visuals.window_fill)
                    .stroke(Stroke::new(1.0, accent.gamma_multiply(0.55)))
                    .corner_radius(12.0)
                    .shadow(egui::epaint::Shadow {
                        offset: [0, 3],
                        blur: 14,
                        spread: 0,
                        color: Color32::from_black_alpha(48),
                    })
                    .inner_margin(14.0),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(self.t("坐标定位")).strong().size(16.0));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if close_icon_button(ui)
                            .on_hover_text(self.t("关闭 Esc"))
                            .clicked()
                        {
                            close = true;
                        }
                    });
                });
                ui.add_space(4.0);
                let submit = ui
                    .horizontal(|ui| {
                        let button_width = 58.0;
                        let input_width =
                            (ui.available_width() - button_width - ui.spacing().item_spacing.x)
                                .max(180.0);
                        let response = ui.add_sized(
                            [input_width, 30.0],
                            egui::TextEdit::singleline(&mut self.coordinate_input)
                                .id_salt("coordinate-input")
                                .return_key(None)
                                .hint_text(coordinate_hint)
                                .vertical_align(egui::Align::Center),
                        );
                        let enter = crate::popup_input_entered(
                            &response,
                            &mut self.coordinate_focus_pending,
                        );
                        response.on_hover_text(supported_formats);
                        ui.add_sized(
                            [button_width, 30.0],
                            egui::Button::new(
                                RichText::new(self.t("前往")).strong().color(Color32::WHITE),
                            )
                            .fill(accent),
                        )
                        .clicked()
                            || enter
                    })
                    .inner;
                if let Some(error) = &self.coordinate_error {
                    ui.add_space(4.0);
                    ui.colored_label(ui.visuals().error_fg_color, self.t(error));
                }
                if submit {
                    self.confirm_coordinate(view, actions);
                }
            });
        if close {
            self.modal = None;
        }
    }

    fn confirm_coordinate(&mut self, view: &ViewModel, actions: &mut Vec<UiAction>) {
        let Some(cell) = parse_coordinate(&self.coordinate_input) else {
            self.coordinate_error = Some("请输入两个非负数".to_owned());
            return;
        };
        if let Some(scene) = view.scene.as_ref() {
            if cell.east >= scene.pixels.width as i32 || cell.south >= scene.pixels.height as i32 {
                self.coordinate_error = Some("请输入地图范围内的坐标".to_owned());
                return;
            }
        }
        if self.zoom > 1.001 {
            self.center = pos2(cell.east as f32 + 0.5, cell.south as f32 + 0.5);
            self.manual_pan = true;
        }
        actions.push(UiAction::Navigate(cell));
        self.modal = None;
        self.coordinate_error = None;
    }

    fn guide_modal(&mut self, ui: &mut egui::Ui, view: &ViewModel) {
        ui.horizontal_wrapped(|ui| {
            for (index, (title, _)) in GUIDE_SECTIONS.iter().enumerate() {
                if ui
                    .selectable_label(self.guide_section == index, self.t(title))
                    .clicked()
                {
                    self.guide_section = index;
                }
            }
        });
        ui.separator();
        let (title, text) = GUIDE_SECTIONS
            .get(self.guide_section)
            .copied()
            .unwrap_or(GUIDE_SECTIONS[0]);
        ui.add_space(6.0);
        ui.label(self.t(text));
        if title == "采集资料" {
            self.gathering_source_notes(ui, &view.gathering.sources);
        }
    }

    fn gathering_source_notes(&self, ui: &mut egui::Ui, sources: &[GatheringSourceView]) {
        ui.add_space(10.0);
        ui.separator();
        ui.label(RichText::new(self.t("采集资料主要来源")).strong());
        if sources.is_empty() {
            ui.hyperlink_to(
                self.t("BlueCG 论坛 · 采集指南帖"),
                GATHERING_SOURCE_FORUM_URL,
            );
            ui.hyperlink_to(
                self.t("水蓝魔力 WIKI · 狩猎调查"),
                GATHERING_SOURCE_WIKI_URL,
            );
            ui.label(
                RichText::new(self.t(
                    "同站的采矿、伐木、纺织调查页用于补充遗漏内容；冲突处以运行中的游戏客户端实测结果为准。",
                ))
                .small(),
            );
        } else {
            let mut seen_urls = Vec::new();
            for source in sources {
                if seen_urls.contains(&source.url.as_str()) {
                    continue;
                }
                seen_urls.push(source.url.as_str());
                let response = ui.hyperlink_to(self.t(&source.title), &source.url);
                if !source.attribution.is_empty() {
                    response.on_hover_text(self.t(&source.attribution));
                }
            }
            ui.label(
                RichText::new(
                    self.t(
                        "采集坐标适用于水蓝魔力（BlueCG）。若资料与游戏中的位置不符，请以游戏内实际位置为准。",
                    ),
                )
                .small(),
            );
        }
    }

    fn contact_info(&self, ui: &mut egui::Ui) {
        ui.label(RichText::new(self.t("联系方式")).strong());
        ui.add(egui::Label::new(self.t(&format!("QQ：{CONTACT_QQ}"))).selectable(true));
        ui.add(egui::Label::new(self.t(&format!("微信：{CONTACT_WECHAT}"))).selectable(true));
    }

    fn about_modal(&mut self, ui: &mut egui::Ui, view: &ViewModel) {
        ui.heading(self.t(&view.product_name));
        ui.label(format!("{} v{}", self.t("版本"), env!("CARGO_PKG_VERSION")));
        ui.label(self.t("免费、只读的本地地图助手"));
        ui.separator();
        ui.label(self.t(
            "提供只读实时地图、地图库与地图包、采集资料、任务攻略、标记方案与路线、离线寻路和明文分享。",
        ));
        ui.label(self.t("许可证：MIT"));
        ui.label(
            self.t(
                "联机迷宫探索默认开启。进入迷宫后会在后台共享地形、楼梯和跳转点，并发送角色名统计贡献。可在设置中关闭。",
            ),
        );
        ui.label(self.t("只读声明：不写进程内存、不注入 DLL、不创建远程线程、不自动操作。"));
        ui.separator();
        self.contact_info(ui);
        self.gathering_source_notes(ui, &view.gathering.sources);
    }

    fn support_modal(&mut self, ui: &mut egui::Ui, view: &ViewModel) {
        ui.heading(self.t("支持作者"));
        ui.label(self.t(&format!(
            "如果{}对你有帮助，可以在游戏里用道具支持我。",
            view.product_name
        )));
        ui.add_space(8.0);
        egui::Frame::group(ui.style())
            .inner_margin(16.0)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(RichText::new(self.t("游戏内支持方式")).strong());
                ui.add_space(6.0);
                ui.label(
                    RichText::new(self.t("摆摊内容：世界地图"))
                        .size(18.0)
                        .strong(),
                );
                ui.label(RichText::new(self.t("价格：1 G")).size(18.0).strong());
                ui.label(self.t("角色名：黑魔丸"));
                ui.label(self.t("摆摊线路：不固定"));
            });
        ui.add_space(8.0);
        ui.label(
            self.t(
                "看到我的摊位后，花 1 G 买下世界地图即可支持。摊位会更换线路，不保证固定出现在某一条线。",
            ),
        );
        ui.label(
            self.t(
                "所有功能始终免费，支持完全自愿，不会解锁额外功能或优先更新；请不要相信任何代收或转账。",
            ),
        );
        ui.add_space(8.0);
        ui.separator();
        self.contact_info(ui);
    }

    fn settings_modal(&mut self, ui: &mut egui::Ui, view: &ViewModel, actions: &mut Vec<UiAction>) {
        ui.scope(|ui| {
            // Keep the denser map and other dialogs at their original sizes.
            let style = ui.style_mut();
            for (kind, font) in &mut style.text_styles {
                let minimum = match kind {
                    egui::TextStyle::Small => 16.0,
                    egui::TextStyle::Heading => 21.0,
                    _ => 18.0,
                };
                font.size = font.size.max(minimum);
            }
            style.spacing.interact_size.y = style.spacing.interact_size.y.max(30.0);
            style.spacing.item_spacing.y = 6.0;
            self.settings_contents(ui, view, actions);
        });
    }

    fn settings_contents(
        &mut self,
        ui: &mut egui::Ui,
        view: &ViewModel,
        actions: &mut Vec<UiAction>,
    ) {
        self.online.show(ui, view, actions);
        let client = view.active_client;
        let directory_label = format!("{} 游戏目录", client.display_name());
        ui.label(RichText::new(self.t(&directory_label)).size(20.0).strong());
        let directory_hint = format!(
            "请点击右侧按钮选择包含 {} 的文件夹",
            client.directory_executable()
        );
        let directory_hint = self.t(&directory_hint);
        // Follow a game that starts while settings are open, but keep unfinished edits.
        let mut directory = self
            .settings_dir_draft
            .as_ref()
            .or(view.cg_dir.as_ref())
            .cloned()
            .unwrap_or_default();
        let mut changed = false;
        ui.horizontal(|ui| {
            let button_width = 136.0;
            let edit_width =
                (ui.available_width() - button_width - ui.spacing().item_spacing.x).max(72.0);
            let directory_response = ui.add(
                egui::TextEdit::singleline(&mut directory)
                    .hint_text(directory_hint)
                    .desired_width(edit_width),
            );
            changed = directory_response.changed();
            if ui
                .add_sized(
                    [button_width, ui.spacing().interact_size.y],
                    egui::Button::new(self.t("选择文件夹…")),
                )
                .clicked()
            {
                let dialog_title = format!("选择 {} 游戏目录", client.display_name());
                let mut dialog = rfd::FileDialog::new().set_title(self.t(&dialog_title));
                let current = std::path::PathBuf::from(directory.trim());
                if current.is_dir() {
                    dialog = dialog.set_directory(current);
                }
                if let Some(path) = dialog.pick_folder() {
                    directory = path.display().to_string();
                    changed = true;
                }
            }
        });
        let valid = is_valid_game_directory(directory.trim(), client);
        if changed {
            self.settings_dir_draft = Some(directory.clone());
            if valid {
                actions.push(UiAction::SetGameDirectory {
                    client,
                    directory: directory.trim().to_owned(),
                });
            }
        }
        let requirement = match client {
            ClientKind::BlueCg => "助手会从运行中的 bluecg.exe 自动识别游戏目录。多开时以所选窗口为准。未识别时，可手动选择包含 bluecg.exe 和 map 文件夹的目录。".to_owned(),
            _ => format!("请选择包含 {} 和 map 文件夹的游戏根目录。", client.directory_executable()),
        };
        ui.label(RichText::new(self.t(&requirement)).small());
        if directory.trim().is_empty() {
            ui.label(
                RichText::new(self.t("尚未设置游戏目录。"))
                    .small()
                    .color(ui.visuals().text_color()),
            );
        } else if valid {
            ui.label(
                RichText::new(self.t("目录有效，已立即应用并自动保存。"))
                    .small()
                    .color(ui.visuals().widgets.inactive.fg_stroke.color),
            );
        } else {
            let incomplete = format!(
                "目录尚不完整：需要包含 {} 和 map 文件夹。路径有效后会自动应用并保存；在此之前保留上次已保存的目录。",
                client.directory_executable()
            );
            ui.colored_label(
                ui.visuals().error_fg_color,
                RichText::new(self.t(&incomplete)).small(),
            );
        }
        ui.label(
            RichText::new(self.t(
                "所有数据都保存在程序所在目录；程序目录不可写时不会改存到 APPDATA，请将程序放在可写文件夹中。",
            ))
            .small(),
        );
        ui.add_space(10.0);
        let mut simplify = view.chinese_script == ChineseScript::Simplified;
        if ui
            .checkbox(&mut simplify, self.t("界面与游戏文字使用简体"))
            .changed()
        {
            actions.push(UiAction::SetChineseScript(if simplify {
                ChineseScript::Simplified
            } else {
                ChineseScript::Traditional
            }));
        }
        ui.label(
            RichText::new(self.t(
                "切换后立即生效并记住手动选择；未手动选择时，简体中文系统自动使用简体，其余系统默认繁体。",
            ))
            .small(),
        );
        ui.add_space(8.0);
        let mut npc_finder_sound = view.npc_finder.sound_enabled;
        if ui
            .checkbox(&mut npc_finder_sound, self.t("找到 NPC 时播放提示音"))
            .changed()
        {
            actions.push(UiAction::SetNpcFinderSound(npc_finder_sound));
        }
        ui.label(
            RichText::new(
                self.t("关闭后仍会显示锁定提醒、地图光圈，并在程序位于后台时请求任务栏注意。"),
            )
            .small(),
        );
        ui.add_space(8.0);
        if view.ground_items_supported {
            let mut visible = view.ground_items_visible;
            if ui.checkbox(&mut visible, self.t("显示地面物品")).changed() {
                actions.push(UiAction::SetGroundItemsVisible(visible));
            }
            ui.label(
                RichText::new(
                    self.t("在地图和右侧“道具”列表显示附近的宝箱和掉落物，点击即可导航。"),
                )
                .small(),
            );
            ui.add_space(8.0);
        }
        if !view.gathering.available_skills.is_empty() {
            let mut gathering_visible = view.gathering_visible;
            if ui
                .checkbox(&mut gathering_visible, self.t("显示采集坐标"))
                .changed()
            {
                actions.push(UiAction::SetGatheringVisible(gathering_visible));
            }
            ui.label(
                RichText::new(self.t(
                    "总开关打开后，主地图同时显示下面已勾选分类的全部采集点；右侧选中的物品只用于聚焦和闪烁。",
                ))
                    .small(),
            );
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(self.t("主地图显示分类：")).small());
                for skill in view.gathering.available_skills.iter().copied() {
                    let label = gathering_skill_label(skill);
                    let mut visible = view.gathering_visibility.is_visible(skill);
                    if ui
                        .add_enabled(
                            gathering_visible,
                            egui::Checkbox::new(&mut visible, self.t(label)),
                        )
                        .changed()
                    {
                        actions.push(UiAction::SetGatheringSkillVisible(skill, visible));
                    }
                }
            });
        }
        ui.add_space(8.0);
        ui.separator();
        ui.label(
            RichText::new(self.t("主地图显示玩家标注"))
                .size(20.0)
                .strong(),
        );
        for (kind, label) in [
            (AnnotationKind::Npc, "NPC 标注"),
            (AnnotationKind::Gathering, "采集标注"),
            (AnnotationKind::LevelOneMonster, "怪物 / 战斗标注"),
            (AnnotationKind::SpecialEvent, "特殊事件标注"),
            (AnnotationKind::Location, "地点 / 入口标注"),
        ] {
            let mut visible = view.annotation_visibility.is_visible(kind);
            if ui.checkbox(&mut visible, self.t(label)).changed() {
                actions.push(UiAction::SetAnnotationVisible(kind, visible));
            }
        }
        ui.label(
            RichText::new(
                self.t(
                    "只控制主地图中五类标记是否叠加；地图库和主地图都只绘制当前地图已启用的方案与可见路线。",
                ),
            )
            .small(),
        );
        ui.add_space(8.0);
        ui.separator();
        ui.label(RichText::new(self.t("软件更新")).size(20.0).strong());
        ui.add_enabled_ui(!view.update_busy, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(self.t("更新源"));
                for (source, label) in [
                    (UpdateSource::Auto, "自动选择"),
                    (UpdateSource::Gitee, "Gitee"),
                    (UpdateSource::GitHub, "GitHub"),
                ] {
                    if ui
                        .selectable_label(view.update_source == source, self.t(label))
                        .clicked()
                        && view.update_source != source
                    {
                        actions.push(UiAction::SetUpdateSource(source));
                    }
                }
            });
        });
        if !view.update_route_text.is_empty() {
            ui.label(
                RichText::new(view.update_route_text.as_str())
                    .small()
                    .color(ui.visuals().text_color()),
            );
        }
        ui.label(view.update_status.as_str());
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(!view.update_busy, egui::Button::new(self.t("检查更新")))
                .clicked()
            {
                actions.push(UiAction::CheckForUpdates);
            }
            if view.update_can_install && ui.button(self.t("下载并更新")).clicked() {
                actions.push(UiAction::InstallUpdate);
            }
        });
        ui.label(
            RichText::new(
                self.t("更新只替换程序，不会删除设置、标记方案、任务攻略或本机地图资料。"),
            )
            .small(),
        );
        ui.add_space(4.0);
        ui.separator();
        ui.label(
            RichText::new(self.t("设置自动保存，重新启动后会沿用当前选择。"))
                .small()
                .color(ui.visuals().text_color()),
        );
    }
}

fn legend_row(ui: &mut egui::Ui, label: &str, color: Color32) {
    ui.horizontal(|ui| {
        legend_swatch(ui, 14.0, color);
        ui.label(label);
    });
}

fn compact_legend_row(ui: &mut egui::Ui, label: &str, color: Color32) {
    ui.spacing_mut().item_spacing = vec2(4.0, 2.0);
    ui.horizontal(|ui| {
        legend_swatch(ui, 10.0, color);
        ui.label(RichText::new(label).small());
    });
}

fn theme_toggle_button(
    ui: &mut egui::Ui,
    theme: &Theme,
    dark_mode: bool,
    label: &str,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(34.0, 28.0), Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
    let background = if response.is_pointer_button_down_on() {
        theme.surface.blend(theme.accent.gamma_multiply(0.28))
    } else if response.hovered() {
        theme.surface.blend(theme.accent.gamma_multiply(0.18))
    } else {
        theme.surface
    };
    let painter = ui.painter();
    painter.rect_filled(rect, 6.0, background);
    if response.has_focus() {
        painter.rect_stroke(
            rect,
            6.0,
            Stroke::new(1.5, theme.accent),
            egui::StrokeKind::Inside,
        );
    }
    let center = rect.center();
    let icon_color = if dark_mode {
        Color32::from_rgb(255, 207, 102)
    } else {
        Color32::from_rgb(225, 143, 25)
    };
    if dark_mode {
        // Shift the background-colored cutout to turn the disc into a crescent moon.
        let moon_center = center + vec2(-1.0, 0.0);
        painter.circle_filled(moon_center, 7.2, icon_color);
        painter.circle_filled(moon_center + vec2(4.2, -2.3), 6.2, background);
    } else {
        painter.circle_filled(center, 3.5, icon_color);
        for ray in 0..8 {
            let angle = ray as f32 * std::f32::consts::TAU / 8.0;
            let direction = vec2(angle.cos(), angle.sin());
            painter.line_segment(
                [center + direction * 5.3, center + direction * 7.8],
                Stroke::new(1.8, icon_color),
            );
        }
    }
    response
}

pub(crate) fn paint_dropdown_arrow(ui: &egui::Ui, rect: Rect, enabled: bool, theme: &Theme) {
    let color = if enabled {
        theme.muted
    } else {
        theme.muted.gamma_multiply(0.45)
    };
    let center = pos2(rect.right() - 15.0, rect.center().y);
    let stroke = Stroke::new(1.7, color);
    let painter = ui.painter();
    painter.line_segment([center + vec2(-4.0, -2.0), center + vec2(0.0, 2.0)], stroke);
    painter.line_segment([center + vec2(0.0, 2.0), center + vec2(4.0, -2.0)], stroke);
}

fn close_icon_button(ui: &mut egui::Ui) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::click());
    let visuals = ui.visuals();
    let background = if response.is_pointer_button_down_on() {
        visuals.widgets.active.bg_fill
    } else if response.hovered() {
        visuals.widgets.hovered.bg_fill
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect_filled(rect, 5.0, background);
    let center = rect.center();
    let color = if response.hovered() {
        visuals.widgets.hovered.fg_stroke.color
    } else {
        visuals.widgets.inactive.fg_stroke.color
    };
    let stroke = Stroke::new(1.6, color);
    ui.painter()
        .line_segment([center + vec2(-4.0, -4.0), center + vec2(4.0, 4.0)], stroke);
    ui.painter()
        .line_segment([center + vec2(4.0, -4.0), center + vec2(-4.0, 4.0)], stroke);
    response
}

fn kind_rank(kind: RightKind) -> u8 {
    match kind {
        RightKind::Stair => 0,
        RightKind::Npc => 1,
        RightKind::Teleport => 2,
        RightKind::GroundItem | RightKind::Clue => 3,
        RightKind::Annotation(_) => 4,
    }
}

fn sort_right_entries(entries: &mut [RightEntry], player: Option<Cell>) {
    entries.sort_by(|left, right| {
        let distance_order = player
            .map(|player| {
                let left_distance = distance_squared(player, left.cell);
                let right_distance = distance_squared(player, right.cell);
                left_distance.cmp(&right_distance)
            })
            .unwrap_or(std::cmp::Ordering::Equal);
        distance_order
            .then_with(|| kind_rank(left.kind).cmp(&kind_rank(right.kind)))
            .then_with(|| left.cell.east.cmp(&right.cell.east))
            .then_with(|| left.cell.south.cmp(&right.cell.south))
            .then_with(|| left.label.cmp(&right.label))
    });
}

fn distance_squared(player: Cell, cell: Cell) -> i64 {
    let east = i64::from(cell.east) - i64::from(player.east);
    let south = i64::from(cell.south) - i64::from(player.south);
    east * east + south * south
}

fn chebyshev_distance(player: Cell, cell: Cell) -> i32 {
    (cell.east - player.east)
        .abs()
        .max((cell.south - player.south).abs())
}

fn marker_rank(kind: MarkerKind) -> u8 {
    match kind {
        MarkerKind::TeleportStone => 0,
        MarkerKind::CaveEntrance => 1,
        MarkerKind::StairUp => 2,
        MarkerKind::StairDown => 3,
        MarkerKind::StairJump => 4,
        MarkerKind::StairUnknown => 5,
        MarkerKind::Teleport => 6,
    }
}

fn nearby_exit_guidance<'a>(
    player: Option<Cell>,
    stairs: &[StairPoint],
    teleports: &'a [TeleportGroup],
) -> Option<NearbyGuidance<'a>> {
    let player = player?;
    let mut best_stair: Option<(i32, i64, u8, i32, i32, MarkerKind)> = None;
    for point in stairs {
        let distance = chebyshev_distance(player, point.cell);
        if distance > NEARBY_STAIR_RADIUS {
            continue;
        }
        let candidate = (
            distance,
            distance_squared(player, point.cell),
            marker_rank(point.kind),
            point.cell.east,
            point.cell.south,
            point.kind,
        );
        if best_stair.is_none_or(|best| {
            (
                candidate.0,
                candidate.1,
                candidate.2,
                candidate.3,
                candidate.4,
            ) < (best.0, best.1, best.2, best.3, best.4)
        }) {
            best_stair = Some(candidate);
        }
    }
    if let Some((distance, _, _, east, south, kind)) = best_stair {
        let cell = Cell::new(east, south);
        return Some(NearbyGuidance {
            cell,
            center: pos2(cell.east as f32 + 0.5, cell.south as f32 + 0.5),
            kind: GuidanceKind::Stair(kind),
            distance,
            arrow: direction_arrow(player, cell),
            name: None,
        });
    }

    let mut best_teleport: Option<TeleportGuidanceCandidate<'a>> = None;
    for teleport in teleports {
        let nearest = teleport
            .cells
            .iter()
            .copied()
            .min_by_key(|cell| {
                (
                    chebyshev_distance(player, *cell),
                    distance_squared(player, *cell),
                    cell.east,
                    cell.south,
                )
            })
            .unwrap_or(teleport.anchor);
        let distance = chebyshev_distance(player, nearest);
        if distance > NEARBY_TELEPORT_RADIUS {
            continue;
        }
        let candidate = (
            distance,
            distance_squared(player, nearest),
            teleport.anchor.east,
            teleport.anchor.south,
            nearest,
            teleport.center,
            teleport.name.as_deref(),
        );
        if best_teleport.is_none_or(|best| {
            (candidate.0, candidate.1, candidate.2, candidate.3) < (best.0, best.1, best.2, best.3)
        }) {
            best_teleport = Some(candidate);
        }
    }
    best_teleport.map(|(distance, _, east, south, nearest, center, name)| {
        let cell = Cell::new(east, south);
        NearbyGuidance {
            cell,
            center: pos2(center[0], center[1]),
            kind: GuidanceKind::Teleport,
            distance,
            arrow: direction_arrow(player, nearest),
            name,
        }
    })
}

fn normalize_filter_text(text: &str) -> String {
    text.chars()
        .filter(|ch| !ch.is_whitespace() && !matches!(ch, ',' | '，' | '(' | ')' | '（' | '）'))
        .flat_map(char::to_lowercase)
        .collect()
}

fn matches_right_filter(entry: &RightEntry, filter: &str) -> bool {
    let filter = normalize_filter_text(filter);
    filter.is_empty()
        || normalize_filter_text(&format!("{} {}", entry.label, format_cell(entry.cell)))
            .contains(&filter)
        || normalize_filter_text(&entry.note).contains(&filter)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ListButtonColors {
    fill: Color32,
    border: Option<Color32>,
    text: Color32,
}

fn list_button_colors(
    theme: &Theme,
    accent: Color32,
    selected: bool,
    hovered: bool,
) -> ListButtonColors {
    ListButtonColors {
        fill: if hovered {
            theme.accent.gamma_multiply(0.16)
        } else {
            theme.surface
        },
        border: if selected {
            Some(theme.selection)
        } else if hovered {
            Some(theme.accent.gamma_multiply(0.55))
        } else {
            None
        },
        text: accent,
    }
}

pub(crate) fn styled_list_button(
    ui: &mut egui::Ui,
    label: &str,
    accent: Color32,
    height: f32,
    selected: bool,
    map_highlighted: bool,
    theme: &Theme,
) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
    let colors = list_button_colors(
        theme,
        accent,
        selected,
        response.hovered() || map_highlighted,
    );
    let painter = ui.painter();
    painter.rect_filled(rect, 6.0, colors.fill);
    if let Some(border) = colors.border {
        painter.rect_stroke(
            rect,
            6.0,
            Stroke::new(if selected { 2.0 } else { 1.0 }, border),
            egui::StrokeKind::Inside,
        );
    }
    painter.text(
        pos2(rect.left() + 12.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        egui::FontId::proportional(14.0),
        colors.text,
    );
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response
}

fn marker_row_text(entry: &RightEntry, accent: Color32, theme: &Theme) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    let format = |size, color| egui::TextFormat::simple(egui::FontId::proportional(size), color);
    // Keep the location on a separate line even when the name fills the whole drawer.
    let (glyph, name) = entry.label.split_once(' ').unwrap_or(("", &entry.label));
    if !glyph.is_empty() {
        job.append(glyph, 0.0, format(13.5, accent));
        job.append(" ", 0.0, format(13.5, theme.text));
    }
    job.append(name, 0.0, format(13.5, theme.text));
    job.append("\n", 0.0, format(12.5, theme.muted));
    job.append(
        &format_cell(entry.cell),
        if glyph.is_empty() { 0.0 } else { 14.0 },
        format(12.5, theme.muted),
    );
    job
}

fn item_button(
    ui: &mut egui::Ui,
    view: &ViewModel,
    entry: &RightEntry,
    accent: Color32,
    theme: &Theme,
    map_highlighted: bool,
    actions: &mut Vec<UiAction>,
) {
    let selected = view.selected_key.as_deref() == Some(entry.key.as_str());
    let width = ui.available_width();
    let mut job = marker_row_text(entry, accent, theme);
    job.wrap.max_width = (width - 52.0).max(76.0);
    let text = ui.painter().layout_job(job);
    let (rect, response) =
        ui.allocate_exact_size(vec2(width, text.size().y + 10.0), Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Button, true, selected, text.text())
    });
    if ui.is_rect_visible(rect) {
        let colors = list_button_colors(
            theme,
            accent,
            selected,
            response.hovered() || map_highlighted,
        );
        let painter = ui.painter();
        let fill = if selected {
            theme.surface.blend(theme.selection.gamma_multiply(0.08))
        } else if response.hovered() || map_highlighted {
            colors.fill
        } else {
            theme.panel
        };
        painter.rect_filled(rect, 8.0, fill);
        let border = if response.has_focus() {
            Some(theme.accent)
        } else {
            colors.border
        };
        if let Some(color) = border {
            painter.rect_stroke(rect, 8.0, Stroke::new(1.5, color), egui::StrokeKind::Inside);
        }
        painter.galley(rect.min + vec2(10.0, 5.0), text, theme.text);
        if let Some(player) = view.player {
            let arrow = if player == entry.cell {
                "●"
            } else {
                direction_arrow(player, entry.cell)
            };
            let center = rect.right_center() - vec2(20.0, 0.0);
            painter.circle_filled(center, 12.0, theme.surface);
            painter.text(
                center,
                Align2::CENTER_CENTER,
                arrow,
                egui::FontId::proportional(16.0),
                accent,
            );
        }
    }
    if map_highlighted {
        ui.scroll_to_rect(response.rect, Some(egui::Align::Center));
    }
    if response.clicked() {
        actions.push(UiAction::SelectItem {
            key: entry.key.clone(),
            cell: entry.cell,
        });
    }
}

fn stair_label(view: &ViewModel, point: &StairPoint) -> String {
    let label = ui_text(marker_name(point.kind), view.chinese_script);
    if view.sharing.stairs.contains(&point.cell) {
        format!("{label} · {}", ui_text("共享", view.chinese_script))
    } else {
        label
    }
}

fn marker_name(kind: MarkerKind) -> &'static str {
    match kind {
        MarkerKind::StairUp => "↑ 上楼",
        MarkerKind::StairDown => "↓ 下楼",
        MarkerKind::StairJump => "⇄ 跳转点",
        MarkerKind::StairUnknown => "◆ 楼梯",
        MarkerKind::CaveEntrance => "◆ 洞口",
        MarkerKind::TeleportStone => "◆ 传送石",
        MarkerKind::Teleport => "◆ 传送点",
    }
}

pub(crate) fn paint_gathering_icon(
    painter: &egui::Painter,
    center: Pos2,
    point: &GatheringPointView,
    selected: bool,
    blink_half_seconds: u128,
    texture: Option<egui::TextureId>,
) {
    let nearby = point.precision != CoordinatePrecision::Exact;
    let alpha = if nearby { 175 } else { 255 };
    let fill =
        Color32::from_rgba_unmultiplied(point.color[0], point.color[1], point.color[2], alpha);
    if nearby {
        painter.circle_stroke(center, 11.5, Stroke::new(1.5, fill));
    }
    let rect = Rect::from_center_size(center, vec2(21.0, 21.0));
    painter.rect_filled(
        rect.translate(vec2(0.0, 1.5)),
        6.0,
        Color32::from_black_alpha(75),
    );
    painter.rect_filled(rect, 5.0, fill);
    if let Some(texture) = texture {
        painter.rect_filled(rect.shrink(1.0), 4.0, Color32::from_white_alpha(205));
        painter.image(
            texture,
            rect.shrink(1.0),
            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    }
    let blink = selected && blink_half_seconds.is_multiple_of(2);
    painter.rect_stroke(
        rect,
        5.0,
        Stroke::new(
            if selected { 2.0 } else { 1.2 },
            if blink {
                Color32::from_rgb(255, 226, 92)
            } else {
                Color32::WHITE
            },
        ),
        egui::StrokeKind::Inside,
    );
    if texture.is_none() {
        let luminance = 0.299 * f32::from(point.color[0])
            + 0.587 * f32::from(point.color[1])
            + 0.114 * f32::from(point.color[2]);
        let text_color = if luminance > 155.0 {
            Color32::from_rgb(26, 32, 40)
        } else {
            Color32::WHITE
        };
        let glyph = point
            .name
            .chars()
            .find(|value| !value.is_whitespace())
            .unwrap_or('◆');
        painter.text(
            center,
            Align2::CENTER_CENTER,
            glyph,
            egui::FontId::proportional(13.0),
            text_color,
        );
    }
}

fn stair_marker_key(cell: Cell) -> String {
    format!("stair:{}:{}", cell.east, cell.south)
}

fn teleport_marker_key(cell: Cell) -> String {
    format!("teleport:{}:{}", cell.east, cell.south)
}

fn format_cell(cell: Cell) -> String {
    format!("({}, {})", cell.east, cell.south)
}

fn hovered_marker_at(pointer: Pos2, markers: &[HoveredMapMarker]) -> Option<&HoveredMapMarker> {
    markers
        .iter()
        .filter(|marker| marker.position.distance(pointer) <= marker.radius)
        .min_by(|left, right| {
            let left_distance = left.position.distance(pointer) / left.radius;
            let right_distance = right.position.distance(pointer) / right.radius;
            left_distance
                .total_cmp(&right_distance)
                .then_with(|| right.priority.cmp(&left.priority))
        })
}

fn hovered_live_route<'a>(
    pointer: Option<Pos2>,
    hovered_marker: Option<&HoveredMapMarker>,
    routes: &'a [MapRouteView],
    to_screen: impl Fn(Cell) -> Pos2,
) -> Option<&'a MapRouteView> {
    if hovered_marker.is_some() {
        return None;
    }
    pointer.and_then(|pointer| hovered_saved_route(routes, pointer, to_screen))
}

fn is_valid_game_directory(directory: &str, client: ClientKind) -> bool {
    let path = std::path::Path::new(directory.trim());
    !directory.trim().is_empty() && client.matches_directory(path)
}

fn is_compact_layout(_width: f32) -> bool {
    true
}

fn compact_drawer_width(width: f32) -> f32 {
    (width * 0.36).clamp(COMPACT_DRAWER_MIN_WIDTH, COMPACT_DRAWER_MAX_WIDTH)
}

fn guidance_banner_width(canvas_width: f32) -> f32 {
    (canvas_width - 16.0).clamp(80.0, 460.0)
}

fn window_picker_layout(
    window_count: usize,
    max_rows: usize,
    max_columns: usize,
) -> (usize, usize) {
    let count = window_count.max(1);
    let columns = count.div_ceil(max_rows.max(1)).clamp(1, max_columns.max(1));
    let rows = count.div_ceil(columns);
    (columns, rows)
}

pub(crate) fn fit_isometric_cells(map_size: Vec2, canvas_size: Vec2) -> (f32, f32) {
    let available_width = (canvas_size.x - 16.0).max(1.0);
    let available_height = (canvas_size.y - 16.0).max(1.0);
    let diagonal = (map_size.x + map_size.y).max(1.0);
    let cw = (available_width / diagonal)
        .min(available_height * 2.0 / diagonal)
        .max(0.01);
    (cw, cw / 2.0)
}

pub(crate) fn isometric_raw(east: f32, south: f32, cw: f32, ch: f32) -> Vec2 {
    vec2((east + south) * cw, (south - east) * ch)
}

pub(crate) fn paint_isometric_map(
    painter: &egui::Painter,
    texture: &TextureHandle,
    map_size: Vec2,
    to_screen: impl Fn(f32, f32) -> Pos2,
    theme: &Theme,
) {
    // Clockwise outer grid corners, including the full unexplored area.
    let uvs = [
        pos2(0.0, 0.0),
        pos2(1.0, 0.0),
        pos2(1.0, 1.0),
        pos2(0.0, 1.0),
    ];
    let corners = uvs.map(|uv| to_screen(uv.x * map_size.x, uv.y * map_size.y));
    let mut mesh = egui::Mesh::with_texture(texture.id());
    for (pos, uv) in corners.into_iter().zip(uvs) {
        mesh.vertices.push(egui::epaint::Vertex {
            pos,
            uv,
            color: Color32::WHITE,
        });
    }
    mesh.indices.extend_from_slice(&[0, 1, 2, 0, 2, 3]);
    painter.add(Shape::mesh(mesh));
    painter.add(Shape::closed_line(
        corners.to_vec(),
        egui::epaint::PathStroke::new(1.5, theme.map_border()).outside(),
    ));
}

pub(crate) fn isometric_inverse(position: Vec2, cw: f32, ch: f32) -> Vec2 {
    let diagonal = position.x / cw;
    let vertical = position.y / ch;
    vec2((diagonal - vertical) * 0.5, (diagonal + vertical) * 0.5)
}

pub(crate) fn center_after_cursor_zoom(
    center: Pos2,
    canvas_center: Pos2,
    cursor: Pos2,
    base_cw: f32,
    base_ch: f32,
    old_zoom: f32,
    new_zoom: f32,
) -> Pos2 {
    let unit_offset = isometric_inverse(cursor - canvas_center, base_cw, base_ch);
    let zoom_offset = 1.0 / old_zoom - 1.0 / new_zoom;
    center + unit_offset * zoom_offset
}

pub(crate) fn hover_tooltip_rect(cursor: Pos2, size: Vec2, canvas: Rect) -> Rect {
    let mut min = cursor + vec2(14.0, 18.0);
    let initial = Rect::from_min_size(min, size);
    if initial.right() > canvas.right() - 4.0 {
        min.x = cursor.x - size.x - 10.0;
    }
    if initial.bottom() > canvas.bottom() - 4.0 {
        min.y = cursor.y - size.y - 10.0;
    }
    let max_x = (canvas.right() - size.x - 4.0).max(canvas.left() + 4.0);
    let max_y = (canvas.bottom() - size.y - 4.0).max(canvas.top() + 4.0);
    min.x = min.x.clamp(canvas.left() + 4.0, max_x);
    min.y = min.y.clamp(canvas.top() + 4.0, max_y);
    Rect::from_min_size(min, size)
}

const GROUND_ITEM_COLOR: Color32 = Color32::from_rgb(255, 191, 54);

fn paint_ground_item(painter: &egui::Painter, center: Pos2, name: &str, theme: &Theme) {
    let chest = name.ends_with("宝箱") || name.ends_with("寶箱");
    let size = if chest {
        vec2(14.0, 11.0)
    } else {
        Vec2::splat(9.0)
    };
    let frame = Rect::from_center_size(center, size);
    let edge = Color32::from_rgb(91, 49, 9);
    painter.rect_filled(frame.expand(1.0), 3.0, theme.surface);
    painter.rect(
        frame,
        2.0,
        GROUND_ITEM_COLOR,
        Stroke::new(1.5, edge),
        egui::StrokeKind::Inside,
    );
    if chest {
        painter.hline(frame.x_range(), center.y - 1.0, Stroke::new(1.3, edge));
        painter.rect_filled(Rect::from_center_size(center, vec2(3.0, 4.0)), 0.5, edge);
    }
}

fn paint_layers(painter: &egui::Painter, center: Pos2, theme: &Theme) {
    let at = |x, y| center + vec2(x, y);
    for y in [5.0, 1.0] {
        painter.add(Shape::line(
            vec![at(-10.0, y), at(0.0, y + 5.0), at(10.0, y)],
            Stroke::new(1.8, theme.accent),
        ));
    }
    painter.add(Shape::convex_polygon(
        vec![
            at(0.0, -10.0),
            at(11.0, -4.5),
            at(0.0, 1.0),
            at(-11.0, -4.5),
        ],
        theme.accent,
        Stroke::NONE,
    ));
}

pub(crate) fn paint_navigation_path(
    painter: &egui::Painter,
    points: &[Pos2],
    theme: &Theme,
    uncertain: bool,
) {
    if points.len() < 2 {
        return;
    }
    let color = if uncertain {
        theme.route_unknown
    } else {
        theme.route
    };
    let outline = theme.surface.gamma_multiply(0.94);
    for stroke in [Stroke::new(5.5, outline), Stroke::new(3.0, color)] {
        if uncertain {
            painter.extend(Shape::dashed_line(points, stroke, 9.0, 6.0));
        } else {
            painter.add(Shape::line(points.to_vec(), stroke));
        }
    }
    if !uncertain {
        // Space turn markers in screen pixels so zooming out never makes a chain of beads.
        let mut last = points[0];
        let end = points[points.len() - 1];
        for segment in points.windows(3) {
            let p = segment[1];
            if last.distance(p) < 32.0 || end.distance(p) < 16.0 || !painter.clip_rect().contains(p)
            {
                continue;
            }
            let before = (p - segment[0]).normalized();
            let after = (segment[2] - p).normalized();
            if before.dot(after) < 0.95 {
                painter.circle(p, 2.7, theme.surface, Stroke::new(1.6, color));
                last = p;
            }
        }
    }
}

pub(crate) fn paint_teleport(painter: &egui::Painter, center: Pos2, theme: &Theme) {
    let d = 7.0;
    painter.add(Shape::convex_polygon(
        vec![
            center - vec2(0.0, d),
            center + vec2(d, 0.0),
            center + vec2(0.0, d),
            center - vec2(d, 0.0),
        ],
        theme.teleport,
        Stroke::new(1.5, theme.surface),
    ));
    painter.circle_filled(center, 1.8, theme.surface);
}

fn current_map_gathering_areas(view: &ViewModel) -> Vec<&GatheringAreaView> {
    if !view.gathering_visible {
        return Vec::new();
    }
    view.gathering_areas.iter().collect()
}

fn gathering_area_notice_text(items: &[&GatheringAreaView], script: ChineseScript) -> String {
    let entries = items
        .iter()
        .map(|item| format!("{} {}", item.name, item.level_label))
        .collect::<Vec<_>>()
        .join("、");
    format!("{}：{entries}", ui_text("本图范围采集", script))
}

fn gathering_area_notice_width(canvas_width: f32) -> f32 {
    (canvas_width * 0.46)
        .clamp(190.0, 300.0)
        .min((canvas_width - 24.0).max(120.0))
}

fn paint_gathering_area_notice(
    painter: &egui::Painter,
    rect: Rect,
    galley: &Arc<egui::Galley>,
    color: [u8; 3],
    theme: &Theme,
) {
    let accent = Color32::from_rgb(color[0], color[1], color[2]);
    painter.rect_filled(
        rect.translate(vec2(0.0, 2.0)),
        8.0,
        Color32::from_black_alpha(45),
    );
    painter.rect_filled(
        rect,
        8.0,
        Color32::from_rgba_unmultiplied(theme.panel.r(), theme.panel.g(), theme.panel.b(), 232),
    );
    painter.rect_stroke(
        rect,
        8.0,
        Stroke::new(1.0, accent.gamma_multiply(0.72)),
        egui::StrokeKind::Inside,
    );
    painter.circle_filled(pos2(rect.left() + 14.0, rect.center().y), 3.8, accent);
    painter.galley(
        pos2(rect.left() + 24.0, rect.top() + 7.0),
        Arc::clone(galley),
        theme.text,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view_model::{GatheringView, RouteView, WindowChoice};
    use cg_guide::GatheringSkill;

    fn input_frame(
        ctx: &egui::Context,
        mapper: &mut MapperUi,
        events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(640.0, 500.0))),
            events,
            ..Default::default()
        };
        let view = ViewModel::default();
        ctx.run_ui(input, |ui| {
            let _ = mapper.show(ui, &view);
        })
    }

    fn press_key(key: Key, modifiers: egui::Modifiers) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }
    }

    #[test]
    fn npc_finder_button_names_the_target_and_offers_explicit_stop() {
        let mut view = ViewModel {
            chinese_script: ChineseScript::Simplified,
            ..Default::default()
        };
        assert!(rendered_text(&view).iter().any(|text| text == "找NPC"));
        view.npc_finder.state = crate::view_model::NpcFinderViewState::Searching {
            target_name: "医师".into(),
            paused: false,
        };
        let mut mapper = MapperUi::default();
        mapper.npc_finder.open(&view.npc_finder);
        let text = rendered_text_with_mapper(&view, &mut mapper);
        assert!(text.iter().any(|text| text == "停止寻找"));
        assert!(text.iter().any(|text| text == "完整匹配"));
        assert!(text.iter().any(|text| text == "持续寻找"));
        mapper.npc_finder.confirming = true;
        assert!(rendered_text_with_mapper(&view, &mut mapper)
            .iter()
            .any(|text| text.contains("名称包含")));
        view.npc_finder.exact = true;
        mapper.npc_finder.open(&view.npc_finder);
        mapper.npc_finder.confirming = true;
        assert!(rendered_text_with_mapper(&view, &mut mapper)
            .iter()
            .any(|text| text.contains("名称完全一致")));
    }

    #[test]
    fn npc_finder_fits_compact_window_with_chinese_fonts() {
        let ctx = egui::Context::default();
        MapperUi::install_fonts(&ctx);
        let mut view = marker_test_view(vec![]);
        view.npc_supported = true;
        view.chinese_script = ChineseScript::Simplified;
        let mut mapper = MapperUi::default();
        mapper.npc_finder.open(&view.npc_finder);
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(
                Pos2::ZERO,
                vec2(MIN_WINDOW_SIZE[0], MIN_WINDOW_SIZE[1]),
            )),
            ..Default::default()
        };
        let mut text = Vec::new();
        for _ in 0..3 {
            let output = ctx.run_ui(input.clone(), |ui| {
                let _ = mapper.show(ui, &view);
            });
            for clipped in &output.shapes {
                collect_shape_text(&clipped.shape, &mut text);
            }
        }
        assert!(text.iter().any(|t| t == "持续寻找"));
    }

    #[test]
    fn npc_finder_continuous_search_can_be_selected_and_resumed_in_a_small_window() {
        for script in [ChineseScript::Simplified, ChineseScript::Traditional] {
            let ctx = egui::Context::default();
            MapperUi::install_fonts(&ctx);
            let mut view = marker_test_view(vec![]);
            view.chinese_script = script;
            view.npc_supported = true;
            view.npc_finder.available_names = (1..=5).map(|n| format!("见习医师第{n}号")).collect();
            let mut mapper = MapperUi::default();
            mapper.npc_finder.open(&view.npc_finder);
            mapper.npc_finder.input = "医师".into();
            let canvas = Rect::from_min_size(pos2(8., 152.), vec2(240., 160.));
            let dock = Rect::from_min_size(pos2(12., 276.), vec2(232., 32.));
            let frame = |mapper: &mut MapperUi, view: &ViewModel, events| {
                let mut actions = Vec::new();
                let mut popup = Rect::NOTHING;
                let output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(520., 360.))),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        popup = show_search_popup(
                            ui.ctx(),
                            canvas,
                            dock,
                            &mut mapper.npc_finder,
                            &view.npc_finder,
                            script,
                            &Theme::light(),
                            &mut actions,
                        );
                    },
                );
                (output, actions, popup)
            };
            let press = |mapper: &mut MapperUi, view: &ViewModel, label| {
                frame(mapper, view, vec![]);
                frame(mapper, view, vec![]);
                let (output, _, popup) = frame(mapper, view, vec![]);
                assert!(canvas.contains_rect(popup), "{label}: {popup:?}");
                frame(mapper, view, click(&output, &ui_text(label, script))).1
            };
            // Check the default distance rules fit before switching modes.
            press(&mut mapper, &view, "继续");
            press(&mut mapper, &view, "返回修改");
            press(&mut mapper, &view, "持续寻找");
            press(&mut mapper, &view, "继续");
            press(&mut mapper, &view, "返回修改");
            press(&mut mapper, &view, "继续");
            let actions = press(&mut mapper, &view, "开始寻找");
            assert!(matches!(
                actions.as_slice(),
                [UiAction::StartNpcFinder { name, exact: false, continuous: true }] if name == "医师"
            ));

            view.npc_finder.continuous = true;
            view.npc_finder.exact = true;
            view.npc_finder.state = crate::view_model::NpcFinderViewState::Searching {
                target_name: "医师".into(),
                paused: false,
            };
            assert!(rendered_text(&view)
                .iter()
                .any(|s| s.contains(&ui_text("持续寻找", script))));
            mapper.npc_finder.open(&view.npc_finder);
            press(&mut mapper, &view, "继续");
            let summary = rendered_text_with_mapper(&view, &mut mapper).join(" ");
            for rule in ["持续寻找", "不重复提醒", "连续 3 次", "按原条件"] {
                assert!(summary.contains(&ui_text(rule, script)), "{summary}");
            }
            let actions = press(&mut mapper, &view, "开始寻找");
            assert!(matches!(
                actions.as_slice(),
                [UiAction::StartNpcFinder { name, exact: true, continuous: true }] if name == "医师"
            ));
        }
    }

    #[test]
    fn npc_input_keeps_ime_composition_across_repaints_and_resumes_after_back() {
        let ctx = egui::Context::default();
        let mut mapper = MapperUi::default();
        mapper.npc_finder.open(&Default::default());
        for _ in 0..3 {
            input_frame(&ctx, &mut mapper, vec![]);
        }
        let preedit = egui::Event::Ime(egui::ImeEvent::Preedit {
            text: "yi".into(),
            active_range_chars: None,
        });
        let output = input_frame(&ctx, &mut mapper, vec![preedit]);
        assert_eq!(mapper.npc_finder.input, "yi");
        assert!(
            !output
                .platform_output
                .ime
                .unwrap()
                .should_interrupt_composition
        );
        for _ in 0..3 {
            let output = input_frame(&ctx, &mut mapper, vec![]);
            assert!(
                !output
                    .platform_output
                    .ime
                    .unwrap()
                    .should_interrupt_composition
            );
        }
        input_frame(
            &ctx,
            &mut mapper,
            vec![egui::Event::Ime(egui::ImeEvent::Commit("医".into()))],
        );
        input_frame(&ctx, &mut mapper, vec![egui::Event::Text("师".into())]);
        assert_eq!(mapper.npc_finder.input, "医师");
        input_frame(
            &ctx,
            &mut mapper,
            vec![press_key(Key::Enter, egui::Modifiers::NONE)],
        );
        assert!(mapper.npc_finder.confirming);
        input_frame(&ctx, &mut mapper, vec![]);
        input_frame(
            &ctx,
            &mut mapper,
            vec![press_key(Key::Escape, egui::Modifiers::NONE)],
        );
        input_frame(&ctx, &mut mapper, vec![egui::Event::Text("A".into())]);
        assert_eq!(mapper.npc_finder.input, "医师A");
    }

    #[test]
    fn npc_input_does_not_submit_when_enter_commits_an_ime_candidate() {
        let ctx = egui::Context::default();
        let mut mapper = MapperUi::default();
        mapper.npc_finder.open(&Default::default());
        for _ in 0..3 {
            input_frame(&ctx, &mut mapper, vec![]);
        }
        input_frame(
            &ctx,
            &mut mapper,
            vec![
                egui::Event::Ime(egui::ImeEvent::Commit("医师".into())),
                press_key(Key::Enter, egui::Modifiers::NONE),
            ],
        );
        assert_eq!(mapper.npc_finder.input, "医师");
        assert!(!mapper.npc_finder.confirming);
    }

    #[test]
    fn coordinate_input_keeps_ime_composition_and_accepts_paste() {
        let ctx = egui::Context::default();
        let mut mapper = MapperUi::default();
        input_frame(
            &ctx,
            &mut mapper,
            vec![press_key(Key::Q, egui::Modifiers::CTRL)],
        );
        for _ in 0..3 {
            input_frame(&ctx, &mut mapper, vec![]);
        }
        let output = input_frame(
            &ctx,
            &mut mapper,
            vec![egui::Event::Paste("１２，３４".into())],
        );
        assert_eq!(mapper.coordinate_input, "１２，３４");
        assert!(
            !output
                .platform_output
                .ime
                .unwrap()
                .should_interrupt_composition
        );
        input_frame(
            &ctx,
            &mut mapper,
            vec![press_key(Key::Enter, egui::Modifiers::NONE)],
        );
        assert!(mapper.modal.is_none());
    }

    fn collect_shape_text(shape: &Shape, output: &mut Vec<String>) {
        match shape {
            Shape::Text(text) => output.push(text.galley.text().to_owned()),
            Shape::Vec(shapes) => {
                for shape in shapes {
                    collect_shape_text(shape, output);
                }
            }
            _ => {}
        }
    }

    fn rendered_text_with_mapper(view: &ViewModel, mapper: &mut MapperUi) -> Vec<String> {
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1100.0, 800.0))),
            ..Default::default()
        };
        let mut text = Vec::new();
        for _ in 0..3 {
            let output = ctx.run_ui(input.clone(), |ui| {
                let _ = mapper.show(ui, view);
            });
            for clipped in &output.shapes {
                collect_shape_text(&clipped.shape, &mut text);
            }
        }
        text
    }

    fn rendered_text(view: &ViewModel) -> Vec<String> {
        rendered_text_with_mapper(view, &mut MapperUi::default())
    }

    fn gathering_view(skills: Vec<GatheringSkill>) -> ViewModel {
        ViewModel {
            chinese_script: ChineseScript::Simplified,
            gathering_visible: true,
            gathering: GatheringView {
                open: true,
                available_skills: skills,
                ..Default::default()
            },
            ..Default::default()
        }
    }

    #[test]
    fn navigation_path_only_dashes_uncertain_routes() {
        let ctx = egui::Context::default();
        let theme = Theme::light();
        for uncertain in [false, true] {
            let points = [pos2(10.0, 10.0), pos2(120.0, 10.0)];
            let out = ctx.run_ui(egui::RawInput::default(), |ui| {
                paint_navigation_path(ui.painter(), &points, &theme, uncertain);
            });
            let mut segments = 0;
            let mut paths = 0;
            for shape in out.shapes {
                match shape.shape {
                    Shape::LineSegment { stroke, .. } if stroke.color == theme.route_unknown => {
                        segments += 1
                    }
                    Shape::Path(path) if path.points == points => paths += 1,
                    _ => {}
                }
            }
            if uncertain {
                assert!(segments > 1 && paths == 0);
            } else {
                assert_eq!((segments, paths), (0, 2));
            }
        }
    }

    #[test]
    fn long_marker_names_wrap_above_the_coordinates_in_a_small_drawer() {
        let ctx = egui::Context::default();
        MapperUi::install_fonts(&ctx);
        let theme = Theme::light();
        let entry = test_entry(RightKind::Teleport, "◆ 黑暗医师的巢穴地下三楼", 123, 456);
        let _ = ctx.run_ui(Default::default(), |ui| {
            let mut job = marker_row_text(&entry, theme.teleport, &theme);
            job.wrap.max_width = COMPACT_DRAWER_MIN_WIDTH - 20.0 - 52.0;
            let galley = ui.painter().layout_job(job);
            assert!(galley.text().ends_with("\n(123, 456)"));
            assert!(galley.size().x <= COMPACT_DRAWER_MIN_WIDTH - 20.0 - 52.0);
            assert!(!galley.elided);
        });
    }

    #[test]
    fn long_map_name_stays_in_the_heading_at_minimum_width() {
        let ctx = egui::Context::default();
        let mut mapper = MapperUi::default();
        let mut view = marker_test_view(vec![]);
        view.map_name = "黑暗医师的巢穴地下二楼".repeat(5);
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(320.0, 240.0))),
            ..Default::default()
        };
        let _ = ctx.run_ui(input, |ui| {
            mapper.map_heading(ui, &view, &Theme::light(), &mut Vec::new());
            assert!(ui.min_rect().right() <= 320.0);
            assert!(ui.min_rect().height() <= 42.0);
        });
    }

    #[test]
    fn every_window_width_uses_the_compact_layout() {
        for width in [520.0, DEFAULT_WINDOW_SIZE[0], 900.0, 1040.0, 1440.0, 2560.0] {
            assert!(
                is_compact_layout(width),
                "width {width} must keep the compact layout"
            );
        }

        let drawer = compact_drawer_width(DEFAULT_WINDOW_SIZE[0]);
        let map_width = DEFAULT_WINDOW_SIZE[0] - drawer;
        assert!((200.0..=256.0).contains(&drawer));
        assert!(map_width >= 384.0);
        assert_eq!(compact_drawer_width(520.0), COMPACT_DRAWER_MIN_WIDTH);
        assert_eq!(compact_drawer_width(1000.0), COMPACT_DRAWER_MAX_WIDTH);
    }

    #[test]
    fn main_gathering_tabs_render_the_profile_skill_subset() {
        let bluecg = rendered_text(&gathering_view(vec![
            GatheringSkill::Mining,
            GatheringSkill::Hunting,
            GatheringSkill::Logging,
            GatheringSkill::Cutting,
        ]));
        for label in ["挖掘", "狩猎", "伐木", "剪取"] {
            assert!(
                bluecg.iter().any(|text| text == label),
                "BlueCG tab missing: {label}"
            );
        }

        let classic = rendered_text(&gathering_view(vec![
            GatheringSkill::Mining,
            GatheringSkill::Hunting,
            GatheringSkill::Logging,
        ]));
        for label in ["挖掘", "狩猎", "伐木"] {
            assert!(
                classic.iter().any(|text| text == label),
                "classic tab missing: {label}"
            );
        }
        assert!(!classic.iter().any(|text| text == "剪取"));
    }

    #[test]
    fn support_author_is_capability_gated_and_contacts_are_shared() {
        let enabled = rendered_text(&ViewModel {
            chinese_script: ChineseScript::Simplified,
            support_author_available: true,
            ..Default::default()
        });
        assert!(enabled.iter().any(|text| text == "支持作者"));

        let disabled = rendered_text(&ViewModel {
            chinese_script: ChineseScript::Simplified,
            support_author_available: false,
            ..Default::default()
        });
        assert!(!disabled.iter().any(|text| text == "支持作者"));

        for support_author_available in [true, false] {
            let view = ViewModel {
                chinese_script: ChineseScript::Simplified,
                support_author_available,
                ..Default::default()
            };
            let mut mapper = MapperUi {
                modal: Some(Modal::About),
                ..Default::default()
            };
            let about = rendered_text_with_mapper(&view, &mut mapper);
            assert!(
                about.iter().any(|text| text == "QQ：119985151"),
                "{about:#?}"
            );
            assert!(
                about.iter().any(|text| text == "微信：heitong2008"),
                "{about:#?}"
            );
        }

        let mut blocked_support = MapperUi {
            modal: Some(Modal::Support),
            ..Default::default()
        };
        let classic = rendered_text_with_mapper(
            &ViewModel {
                chinese_script: ChineseScript::Simplified,
                support_author_available: false,
                ..Default::default()
            },
            &mut blocked_support,
        );
        assert!(!classic.iter().any(|text| text == "支持作者"));
        assert!(blocked_support.modal.is_none());
    }

    #[test]
    fn in_app_guide_covers_current_major_workflows() {
        let guide = GUIDE_SECTIONS
            .iter()
            .map(|(title, body)| format!("{title}\n{body}"))
            .collect::<Vec<_>>()
            .join("\n");
        for topic in [
            "地图包",
            "方案 → 地图 → 标记 / 路线",
            "UTF-8 JSON",
            "采集资料",
            "主要来源",
            "BlueCG 论坛",
            "狩猎调查",
            "Wiki",
            "多分支",
            "跨图传送",
            "task_library",
            "SHA-256",
            "APPDATA",
        ] {
            assert!(guide.contains(topic), "in-app guide is missing {topic}");
        }
        assert!(GATHERING_SOURCE_FORUM_URL.contains("bluecg.net/forum.php"));
        assert!(GATHERING_SOURCE_FORUM_URL.contains("tid=238653"));
        assert!(GATHERING_SOURCE_WIKI_URL.contains("wiki.biligame.com/bluecg/"));
    }

    #[test]
    fn online_status_and_stair_origin_follow_the_live_view() {
        let mut view = marker_test_view(vec![]);
        let point = StairPoint {
            cell: Cell::new(2, 3),
            kind: MarkerKind::StairDown,
        };
        let local = stair_label(&view, &point);
        assert!(!local.contains("共享"));
        view.sharing.enabled = true;
        assert!(rendered_text(&view).iter().any(|s| s == "本机图"));
        view.sharing.connected = true;
        Arc::make_mut(&mut view.sharing.stairs).insert(point.cell);
        assert_eq!(stair_label(&view, &point), format!("{local} · 共享"));
        let jump = StairPoint {
            cell: point.cell,
            kind: MarkerKind::StairJump,
        };
        assert_eq!(stair_label(&view, &jump), "⇄ 跳转点 · 共享");
        assert!(rendered_text(&view).iter().any(|s| s == "已联机"));
        let mut mapper = MapperUi {
            modal: Some(Modal::Settings),
            ..Default::default()
        };
        assert!(rendered_text_with_mapper(&view, &mut mapper)
            .iter()
            .any(|s| s.contains("联机迷宫探索")));
    }

    #[test]
    fn settings_follow_detected_game_directory_without_overwriting_a_draft() {
        let mut mapper = MapperUi {
            modal: Some(Modal::Settings),
            ..Default::default()
        };
        let mut view = ViewModel {
            chinese_script: ChineseScript::Simplified,
            ..Default::default()
        };
        let text = rendered_text_with_mapper(&view, &mut mapper);
        assert!(text.iter().any(|line| line.contains("自动识别游戏目录")));
        let detected = r"X:\BlueCG".to_owned();
        view.cg_dir = Some(detected.clone());
        assert!(rendered_text_with_mapper(&view, &mut mapper).contains(&detected));
        let draft = r"X:\输入中".to_owned();
        mapper.settings_dir_draft = Some(draft.clone());
        view.cg_dir = Some(r"X:\BlueCG2".to_owned());
        assert!(rendered_text_with_mapper(&view, &mut mapper).contains(&draft));
    }

    #[test]
    fn settings_text_is_readable_and_local_to_the_panel() {
        fn inspect(shape: &Shape, observed: &mut Vec<(String, f32)>) {
            match shape {
                Shape::Text(text) => {
                    for section in &text.galley.job.sections {
                        observed.push((text.galley.text().to_owned(), section.format.font_id.size));
                    }
                }
                Shape::Vec(shapes) => {
                    for child in shapes {
                        inspect(child, observed);
                    }
                }
                _ => {}
            }
        }
        let ctx = egui::Context::default();
        ctx.memory_mut(|m| m.set_everything_is_visible(true));
        let mut view = marker_test_view(vec![]);
        view.sharing.enabled = true;
        view.ground_items_supported = true;
        let mut mapper = MapperUi::default();
        for (width, script, enabled) in [
            (280., ChineseScript::Simplified, false),
            (310., ChineseScript::Simplified, true),
            (560., ChineseScript::Traditional, true),
            (560., ChineseScript::Simplified, false),
        ] {
            mapper.script = script;
            view.chinese_script = script;
            view.sharing.enabled = enabled;
            let output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 4200.0))),
                    ..Default::default()
                },
                |ui| {
                    let original = ui.style().text_styles.clone();
                    mapper.settings_modal(ui, &view, &mut Vec::new());
                    assert_eq!(ui.style().text_styles, original);
                    assert!(
                        ui.min_rect().width() <= width + 1.0,
                        "width {width} actual {:?}",
                        ui.min_rect()
                    );
                },
            );
            let mut observed = vec![];
            for clipped in &output.shapes {
                inspect(&clipped.shape, &mut observed);
            }
            for (label, min) in [
                ("联机迷宫探索", 19.),
                (
                    if enabled {
                        "关闭共享"
                    } else {
                        "开启共享"
                    },
                    18.,
                ),
                ("检查更新", 18.),
                ("找到 NPC 时播放提示音", 18.),
                ("显示地面物品", 18.),
                ("更新只替换程序", 16.),
            ] {
                assert!(
                    observed
                        .iter()
                        .any(|(text, size)| text.contains(&ui_text(label, script)) && *size >= min),
                    "missing or small {label}"
                );
            }
            assert!(
                observed.iter().all(|(_, size)| *size >= 16.),
                "tiny settings text: {:?}",
                observed
                    .iter()
                    .filter(|(_, s)| *s < 16.)
                    .collect::<Vec<_>>()
            );
        }
    }

    fn click(output: &egui::FullOutput, label: &str) -> Vec<egui::Event> {
        let pos = output
            .shapes
            .iter()
            .find_map(|item| match &item.shape {
                Shape::Text(text) if text.galley.text() == label => {
                    Some(text.pos + text.galley.size() * 0.5)
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing {label}"));
        let mut events = vec![egui::Event::PointerMoved(pos)];
        for pressed in [true, false] {
            events.push(egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
        }
        events
    }
    #[test]
    fn online_panel_hides_the_sync_address_and_allows_realm_input() {
        let ctx = egui::Context::default();
        ctx.memory_mut(|memory| memory.set_everything_is_visible(true));
        let mut panel = crate::online_panel::OnlinePanel::default();
        let mut view = marker_test_view(vec![]);
        let mut frame = |view: &ViewModel, events| {
            let mut actions = Vec::new();
            let output = ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| panel.show(ui, view, &mut actions),
            );
            (output, actions)
        };
        for script in [ChineseScript::Simplified, ChineseScript::Traditional] {
            view.chinese_script = script;
            for enabled in [false, true] {
                view.sharing.enabled = enabled;
                let (output, _) = frame(&view, vec![]);
                let mut text = Vec::new();
                for item in &output.shapes {
                    collect_shape_text(&item.shape, &mut text);
                }
                assert!(
                    text.iter().all(|s| {
                        !s.contains("://")
                            && !s.contains("/v1/maze/sync")
                            && !s.contains(&ui_text("服务地址", script))
                    }),
                    "{text:?}"
                );
                assert!(text.contains(&ui_text("区服与共享说明", script)));
                assert!(text.contains(&ui_text("共享道路", script)));
            }
        }

        view.chinese_script = ChineseScript::Simplified;
        view.sharing.enabled = false;
        let (output, _) = frame(&view, vec![]);
        frame(&view, click(&output, "未识别时可补填完整线路，如 露比 I"));
        let (output, _) = frame(&view, vec![egui::Event::Paste("露比 II".into())]);
        let (_, actions) = frame(&view, click(&output, "开启共享"));
        assert!(matches!(
            actions.as_slice(),
            [UiAction::SetSharing(Some(config))] if config.fallback_line == "露比 II"
        ));
        view.sharing.enabled = true;
        let (output, _) = frame(&view, vec![]);
        let (_, actions) = frame(&view, click(&output, "关闭共享"));
        assert!(matches!(actions.as_slice(), [UiAction::SetSharing(None)]));
    }

    #[test]
    fn online_panel_displays_the_detected_realm_and_tracks_changes() {
        let ctx = egui::Context::default();
        ctx.memory_mut(|memory| memory.set_everything_is_visible(true));
        let mut mapper = MapperUi::default();
        let mut view = marker_test_view(vec![]);
        for (client, server, line) in [
            (cg_core::ClientKind::BlueCg, "露比", "I"),
            (cg_core::ClientKind::BlueCg, "狮子", "II"),
            (cg_core::ClientKind::MainlandClassic3000, "露比", "I"),
        ] {
            view.active_client = client;
            view.sharing.server = server.into();
            view.sharing.line = line.into();
            let output = ctx.run_ui(egui::RawInput::default(), |ui| {
                mapper.settings_modal(ui, &view, &mut Vec::new());
            });
            let mut text = Vec::new();
            for clipped in &output.shapes {
                collect_shape_text(&clipped.shape, &mut text);
            }
            assert!(
                text.contains(&format!("区服 {server} · 线路 {line}")),
                "{text:?}"
            );
            assert_eq!(
                text.iter().any(|s| s == "全线共享"),
                client == cg_core::ClientKind::BlueCg
            );
            assert!(text.iter().any(|s| s.contains("开启共享")));
            assert!(!text
                .iter()
                .any(|s| s.contains("房间") || s.contains("邀请码")));
            assert!(!text
                .iter()
                .any(|s| s.contains("填写相同区服") || s.contains("可补填")));
        }
    }

    fn update_frame(
        ctx: &egui::Context,
        mapper: &mut MapperUi,
        view: &ViewModel,
        events: Vec<egui::Event>,
    ) -> (egui::FullOutput, Vec<UiAction>) {
        let mut actions = Vec::new();
        let output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, MIN_WINDOW_SIZE.into())),
                events,
                ..Default::default()
            },
            |ui| actions.extend(mapper.show(ui, view)),
        );
        (output, actions)
    }

    #[test]
    fn startup_update_prompt_handles_both_choices_and_escape_in_the_smallest_window() {
        for script in [ChineseScript::Simplified, ChineseScript::Traditional] {
            for choice in ["是，立即更新", "否，稍后更新", "Esc"] {
                let ctx = egui::Context::default();
                MapperUi::install_fonts(&ctx);
                let mut mapper = MapperUi::default();
                let mut view = ViewModel {
                    chinese_script: script,
                    selected_cell: Some(Cell::new(8, 9)),
                    update_can_install: true,
                    startup_update: Some("v0.2.30 + 资料包 r34".to_owned()),
                    ..Default::default()
                };
                let mut frame =
                    |view: &ViewModel, events| update_frame(&ctx, &mut mapper, view, events);
                for _ in 0..2 {
                    assert!(frame(&view, vec![]).1.is_empty());
                }
                let (output, _) = frame(&view, vec![]);
                let events = if choice == "Esc" {
                    vec![press_key(Key::Escape, egui::Modifiers::NONE)]
                } else {
                    click(&output, &ui_text(choice, script))
                };
                let (_, actions) = frame(&view, events);
                if choice == "是，立即更新" {
                    assert!(matches!(actions.as_slice(), [UiAction::InstallUpdate]));
                } else {
                    assert!(matches!(
                        actions.as_slice(),
                        [UiAction::DismissUpdatePrompt]
                    ));
                    view.startup_update = None;
                    frame(&view, vec![]);
                    let (output, actions) = frame(&view, vec![]);
                    assert!(actions.is_empty());
                    let mut text = Vec::new();
                    for clipped in &output.shapes {
                        collect_shape_text(&clipped.shape, &mut text);
                    }
                    assert!(text
                        .iter()
                        .any(|s| s.contains(&ui_text("设置 → 软件更新", script))));
                    assert!(!text.contains(&ui_text("是，立即更新", script)));
                }
            }
        }
    }

    #[test]
    fn manual_update_buttons_remain_available_without_a_startup_prompt() {
        let ctx = egui::Context::default();
        let mut mapper = MapperUi {
            modal: Some(Modal::Settings),
            ..Default::default()
        };
        let view = ViewModel {
            chinese_script: ChineseScript::Simplified,
            update_can_install: true,
            ..Default::default()
        };
        let mut frame = |events| update_frame(&ctx, &mut mapper, &view, events);
        frame(vec![]);
        frame(vec![]);
        frame(vec![
            egui::Event::PointerMoved(pos2(260., 180.)),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Page,
                delta: vec2(0., -12.),
                phase: egui::TouchPhase::Move,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        for _ in 0..4 {
            frame(vec![]);
        }
        let (output, _) = frame(vec![]);
        assert!(matches!(
            frame(click(&output, "检查更新")).1.as_slice(),
            [UiAction::CheckForUpdates]
        ));
        assert!(matches!(
            frame(click(&output, "下载并更新")).1.as_slice(),
            [UiAction::InstallUpdate]
        ));
    }

    #[test]
    fn download_shows_one_progress_bar_with_settings_open() {
        // Regression for the updater crash: an infinite-width progress bar inside
        // this ScrollArea corrupted egui 0.35 hit-test rects after the pointer moved.
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            // Show the full settings panel, including the update section behind the overlay.
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(934.0, 1600.0))),
            events: vec![egui::Event::PointerMoved(pos2(260.0, 60.0))],
            ..Default::default()
        };
        let view = ViewModel {
            chinese_script: ChineseScript::Simplified,
            update_status: "正在下载更新…".to_owned(),
            update_progress: Some(0.5),
            update_progress_text: Some("4 MiB / 8 MiB · 50%".to_owned()),
            update_busy: true,
            ..ViewModel::default()
        };
        let mut mapper = MapperUi {
            modal: Some(Modal::Settings),
            ..MapperUi::default()
        };
        for _ in 0..3 {
            let _ = ctx.run_ui(input.clone(), |ui| {
                let _ = mapper.show(ui, &view);
            });
        }
        // Render without scroll clipping so a duplicate below the fold is counted too.
        let output = ctx.run_ui(input, |ui| {
            mapper.settings_modal(ui, &view, &mut Vec::new());
            mapper.update_overlay(ui.ctx(), &view);
        });
        let mut text = Vec::new();
        for clipped in &output.shapes {
            collect_shape_text(&clipped.shape, &mut text);
        }
        assert!(text.iter().any(|s| s == "检查更新"), "{text:?}");
        assert!(text.iter().any(|s| s.contains("请保持窗口打开")));
        assert_eq!(
            text.iter().filter(|s| s.contains("4 MiB / 8 MiB")).count(),
            1
        );
    }

    #[test]
    fn window_selector_keeps_its_field_name_and_explains_locked_state() {
        let mapper = MapperUi::default();
        let mut view = ViewModel {
            windows: vec![WindowChoice {
                process_id: 42,
                display: "露比 I · 小黑-A".to_owned(),
                native_title: "BlueCG [露比 I] 小黑-A".to_owned(),
                client: ClientKind::BlueCg,
            }],
            selected_process_id: Some(42),
            ..ViewModel::default()
        };

        let selected = mapper.selected_window_text(&view);
        let normal = mapper.window_selector_text(&view, &selected);
        assert_eq!(selected, "露比 I · 小黑-A");
        assert!(normal.contains(&mapper.t("游戏窗口")));
        assert!(normal.contains(&selected));
        assert!(normal.ends_with("    "));
        assert!(!normal.contains('▾'));

        view.detection_running = true;
        let locked = mapper.window_selector_text(&view, &selected);
        assert!(locked.contains(&mapper.t("游戏窗口")));
        assert!(locked.contains(&mapper.t("停止后可切换")));
        assert!(!locked.ends_with("    "));
        assert!(mapper
            .window_selector_hover(&view, &selected)
            .contains(&mapper.t("停止读取后可切换")));

        view.detection_running = false;
        view.windows.clear();
        view.selected_process_id = None;
        assert_eq!(mapper.selected_window_text(&view), mapper.t("未发现游戏"));
        assert!(mapper
            .window_selector_hover(&view, &mapper.selected_window_text(&view))
            .contains(&mapper.t("重新查找")));
    }

    #[test]
    fn exploration_tools_fit_and_manage_the_current_trail_at_minimum_width() {
        for (script, dark) in [
            (ChineseScript::Simplified, false),
            (ChineseScript::Traditional, true),
        ] {
            let ctx = egui::Context::default();
            MapperUi::install_fonts(&ctx);
            let mut mapper = MapperUi::default();
            let mut view = marker_test_view(vec![]);
            view.chinese_script = script;
            view.dark_mode = dark;
            let press = |mapper: &mut MapperUi, view: &ViewModel, label: &str| {
                update_frame(&ctx, mapper, view, vec![]);
                update_frame(&ctx, mapper, view, vec![]);
                let (output, _) = update_frame(&ctx, mapper, view, vec![]);
                let dock = ctx
                    .memory(|m| m.area_rect(Id::new("compact-map-tools")))
                    .unwrap();
                assert!(dock.right() <= 320.0 && dock.left() >= 0.0, "{dock:?}");
                if mapper.trail_panel.open {
                    let panel = ctx
                        .memory(|m| m.area_rect(Id::new("walk-trail-panel")))
                        .unwrap();
                    assert!(
                        panel.left() >= 0.0
                            && panel.right() <= 320.0
                            && panel.bottom() < dock.top(),
                        "{panel:?}, {dock:?}"
                    );
                }
                update_frame(&ctx, mapper, view, click(&output, &ui_text(label, script))).1
            };
            assert!(matches!(
                press(&mut mapper, &view, "视界").as_slice(),
                [UiAction::SetSightVisible(true)]
            ));
            view.sight_visible = true;
            assert!(matches!(
                press(&mut mapper, &view, "轨迹").as_slice(),
                [UiAction::SetTrailRecording(true)]
            ));
            view.trail.recording = true;
            view.trail.steps = 42;
            view.trail.map_count = 2;
            press(&mut mapper, &view, "轨迹");
            assert!(mapper.trail_panel.open);
            assert!(matches!(
                press(&mut mapper, &view, "暂停记录").as_slice(),
                [UiAction::SetTrailRecording(false)]
            ));
            view.trail.recording = false;
            assert!(matches!(
                press(&mut mapper, &view, "继续记录").as_slice(),
                [UiAction::SetTrailRecording(true)]
            ));
            view.trail.recording = true;
            assert!(matches!(
                press(&mut mapper, &view, "显示轨迹").as_slice(),
                [UiAction::SetTrailVisible(false)]
            ));
            assert!(press(&mut mapper, &view, "清空本图").is_empty());
            assert!(press(&mut mapper, &view, "取消").is_empty());
            assert!(press(&mut mapper, &view, "清空本图").is_empty());
            assert!(matches!(
                press(&mut mapper, &view, "确认清空").as_slice(),
                [UiAction::ClearCurrentTrail]
            ));
            assert!(!mapper.trail_panel.open);
            press(&mut mapper, &view, "图例");
            assert!(mapper.compact_legend_open);
        }
    }

    #[test]
    fn stair_guidance_toggle_is_visible_and_clickable_at_minimum_width() {
        for script in [ChineseScript::Simplified, ChineseScript::Traditional] {
            let ctx = egui::Context::default();
            MapperUi::install_fonts(&ctx);
            let mut mapper = MapperUi::default();
            let mut view = marker_test_view(vec![]);
            view.chinese_script = script;
            view.dark_mode = true;
            for enabled in [true, false] {
                view.stair_guidance = enabled;
                for _ in 0..2 {
                    update_frame(&ctx, &mut mapper, &view, vec![]);
                }
                let (output, _) = update_frame(&ctx, &mut mapper, &view, vec![]);
                let dock = ctx
                    .memory(|m| m.area_rect(Id::new("compact-map-tools")))
                    .unwrap();
                assert!(
                    dock.left() >= 0.0
                        && dock.right() <= MIN_WINDOW_SIZE[0] - COMPACT_DRAWER_MIN_WIDTH
                );
                let events = click(&output, &ui_text("楼梯指引", script));
                let (_, actions) = update_frame(&ctx, &mut mapper, &view, events);
                assert!(actions
                    .iter()
                    .any(|a| matches!(a, UiAction::SetStairGuidance(on) if *on != enabled)));
            }
        }
    }

    #[test]
    fn compact_panels_stay_anchored_after_repeated_layout_frames() {
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(
                Pos2::ZERO,
                vec2(MIN_WINDOW_SIZE[0], MIN_WINDOW_SIZE[1]),
            )),
            ..Default::default()
        };
        let mut view = ViewModel::default();
        let mut mapper = MapperUi::default();

        for _ in 0..4 {
            let _ = ctx.run_ui(input.clone(), |ui| {
                let _ = mapper.show(ui, &view);
            });
        }
        mapper.modal = Some(Modal::Coordinate);
        for _ in 0..2 {
            let _ = ctx.run_ui(input.clone(), |ui| {
                let _ = mapper.show(ui, &view);
            });
        }
        mapper.modal = None;
        mapper.compact_legend_open = true;
        for _ in 0..4 {
            let _ = ctx.run_ui(input.clone(), |ui| {
                let _ = mapper.show(ui, &view);
            });
        }
        mapper.compact_legend_open = false;
        view.status_error = Some("连接失败：请检查游戏窗口权限".to_owned());
        for _ in 0..4 {
            let _ = ctx.run_ui(input.clone(), |ui| {
                let _ = mapper.show(ui, &view);
            });
        }

        let wide_input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1200.0, 760.0))),
            ..Default::default()
        };
        view.status_error = None;
        for _ in 0..4 {
            let _ = ctx.run_ui(wide_input.clone(), |ui| {
                let _ = mapper.show(ui, &view);
            });
        }

        let map = cg_map::MapData {
            width: 8,
            height: 8,
            ground: vec![0; 64],
            objects: vec![0; 64],
            flags: vec![0; 64],
        };
        let route = RouteView {
            path: vec![Cell::new(1, 1), Cell::new(4, 4), Cell::new(5, 5)],
            target: Cell::new(5, 5),
            uses_unknown: false,
            approximate: false,
        };
        view.scene = Some(Arc::new(MapScene {
            revision: 1,
            key: "map/0/test.dat".to_owned(),
            pixels: Arc::new(cg_map::MapPixels {
                width: 8,
                height: 8,
                rgba: vec![220; 8 * 8 * 4],
            }),
            terrain: Arc::new(cg_map::TerrainMap::classify(
                &map,
                &cg_map::GraphicCatalog::new(),
            )),
            stairs: (0..20)
                .map(|index| StairPoint {
                    cell: Cell::new(index % 8, index / 8),
                    kind: MarkerKind::StairUp,
                })
                .collect(),
            teleports: vec![teleport_group(&[Cell::new(2, 2)])],
            npcs: vec![],
            ground_items: vec![],
            clues: vec![],
            gathering: vec![],
        }));
        view.player = Some(Cell::new(1, 1));
        view.route = Some(route);
        view.map_name = "测试地图".to_owned();
        view.connection = ConnectionStatus::Online;
        view.stair_guidance = true;
        mapper.compact_legend_open = false;
        for _ in 0..4 {
            let _ = ctx.run_ui(input.clone(), |ui| {
                let _ = mapper.show(ui, &view);
            });
        }
        mapper.compact_legend_open = true;
        for _ in 0..4 {
            let _ = ctx.run_ui(input.clone(), |ui| {
                let _ = mapper.show(ui, &view);
            });
        }
        mapper.compact_legend_open = false;

        view.windows = (1..=8)
            .map(|index| WindowChoice {
                process_id: index,
                display: format!("露比 {index} · 测试角色{index}"),
                native_title: format!("BlueCG [露比 {index}] 测试角色{index}"),
                client: ClientKind::BlueCg,
            })
            .collect();
        view.selected_process_id = Some(2);
        mapper.window_picker_open = true;
        mapper.window_picker_anchor = Some(Rect::from_min_size(pos2(8.0, 52.0), vec2(250.0, 30.0)));
        for _ in 0..3 {
            let _ = ctx.run_ui(input.clone(), |ui| {
                let _ = mapper.show(ui, &view);
            });
        }
        mapper.window_picker_open = false;
        view.windows.clear();
        mapper.window_picker_open = true;
        for _ in 0..3 {
            let _ = ctx.run_ui(input.clone(), |ui| {
                let _ = mapper.show(ui, &view);
            });
        }
        mapper.window_picker_open = false;

        view.npc_supported = true;
        view.npc_finder.available_names = vec!["仓库管理员".to_owned(), "医师".to_owned()];
        view.npc_finder.state = crate::view_model::NpcFinderViewState::Searching {
            target_name: "仓库管理员".into(),
            paused: false,
        };
        for _ in 0..2 {
            let _ = ctx.run_ui(input.clone(), |ui| {
                let _ = mapper.show(ui, &view);
            });
        }
        mapper.npc_finder.open(&view.npc_finder);
        for _ in 0..2 {
            let _ = ctx.run_ui(input.clone(), |ui| {
                let _ = mapper.show(ui, &view);
            });
        }
        mapper.npc_finder.confirming = true;
        for _ in 0..2 {
            let _ = ctx.run_ui(input.clone(), |ui| {
                let _ = mapper.show(ui, &view);
            });
        }
        mapper.npc_finder.close();
        view.npc_finder.state = crate::view_model::NpcFinderViewState::Found {
            target_name: "仓库管理员".into(),
            matched_name: "倉庫管理員".into(),
            cell: Cell::new(4, 4),
            matching_count: 2,
            in_sight: true,
            map_available: true,
            map_paused: false,
            navigating: true,
            remaining_steps: Some(6),
            direction: Some("↗"),
        };
        for _ in 0..2 {
            let _ = ctx.run_ui(input.clone(), |ui| {
                let _ = mapper.show(ui, &view);
            });
        }
        view.npc_finder.state = crate::view_model::NpcFinderViewState::Acknowledged {
            target_name: "仓库管理员".into(),
        };
        for _ in 0..2 {
            let _ = ctx.run_ui(input.clone(), |ui| {
                let _ = mapper.show(ui, &view);
            });
        }
    }

    #[test]
    fn guidance_banner_never_wider_than_a_narrow_map_canvas() {
        assert_eq!(guidance_banner_width(816.0), 460.0);
        assert_eq!(guidance_banner_width(400.0), 384.0);
        assert_eq!(guidance_banner_width(240.0), 224.0);
        assert!(guidance_banner_width(240.0) < 240.0);
    }

    #[test]
    fn area_only_gatherings_are_visible_as_notices_without_point_markers() {
        let mut view = ViewModel {
            gathering_visible: true,
            chinese_script: ChineseScript::Simplified,
            gathering_areas: vec![GatheringAreaView {
                item_id: "hunting:tomato".to_owned(),
                name: "蕃茄".to_owned(),
                level_label: "1A".to_owned(),
                color: [224, 74, 70],
            }],
            ..ViewModel::default()
        };

        let areas = current_map_gathering_areas(&view);
        assert_eq!(
            areas
                .iter()
                .map(|item| item.name.as_str())
                .collect::<Vec<_>>(),
            ["蕃茄"]
        );
        assert_eq!(
            gathering_area_notice_text(&areas, view.chinese_script),
            "本图范围采集：蕃茄 1A"
        );

        // Selecting an unrelated item focuses that item but no longer hides
        // range records from the other enabled gathering categories.
        view.gathering.selected_item = Some("hunting:egg".to_owned());
        assert_eq!(current_map_gathering_areas(&view).len(), 1);
        view.gathering_visible = false;
        assert!(current_map_gathering_areas(&view).is_empty());
        view.gathering_visible = true;
        view.gathering_areas.clear();
        assert!(current_map_gathering_areas(&view).is_empty());
    }

    #[test]
    fn game_window_picker_uses_columns_to_show_every_window() {
        assert_eq!(window_picker_layout(3, 20, 4), (1, 3));
        assert_eq!(window_picker_layout(25, 20, 4), (2, 13));
        assert_eq!(window_picker_layout(100, 20, 4), (4, 25));
    }

    #[test]
    fn isometric_fit_shows_the_entire_map_at_one_hundred_percent() {
        let (cw, ch) = fit_isometric_cells(vec2(100.0, 50.0), vec2(816.0, 616.0));
        let diagonal = 150.0;

        assert!((cw * diagonal - 800.0).abs() < 0.001);
        assert!((ch - cw / 2.0).abs() < 0.001);
        assert!((ch * diagonal - 400.0).abs() < 0.001);
        assert!(cw * diagonal <= 800.0);
        assert!(ch * diagonal <= 600.0);
    }

    #[test]
    fn full_map_border_fits_above_the_tools_in_both_window_sizes() {
        for (size, script) in [
            (MIN_WINDOW_SIZE, ChineseScript::Traditional),
            (DEFAULT_WINDOW_SIZE, ChineseScript::Simplified),
        ] {
            let ctx = egui::Context::default();
            let mut view = marker_test_view(vec![]);
            view.chinese_script = script;
            view.map_name = "测试用的非常长的迷宫地图名称".repeat(4);
            let mut mapper = MapperUi::default();
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size.into())),
                ..Default::default()
            };
            let mut frame = || {
                ctx.run_ui(input.clone(), |ui| {
                    mapper.show(ui, &view);
                })
            };
            frame();
            let output = frame();
            let dock = ctx
                .memory(|m| m.area_rect(Id::new("compact-map-tools")))
                .unwrap();
            let (clip, border) = output
                .shapes
                .iter()
                .find_map(|item| match &item.shape {
                    Shape::Path(path)
                        if path.closed && path.stroke.kind == egui::StrokeKind::Outside =>
                    {
                        Some((item.clip_rect, path))
                    }
                    _ => None,
                })
                .expect("live map border");
            let bounds = Rect::from_points(&border.points).expand(border.stroke.width);
            assert!(
                clip.contains_rect(bounds),
                "clip={clip:?}, bounds={bounds:?}"
            );
            assert!(
                bounds.bottom() < dock.top(),
                "bounds={bounds:?}, dock={dock:?}"
            );
        }
    }

    #[test]
    fn isometric_projection_and_hover_inverse_agree() {
        let (cw, ch) = fit_isometric_cells(vec2(100.0, 50.0), vec2(816.0, 616.0));
        let raw = isometric_raw(37.25, 18.5, cw, ch);

        let mapped_back = isometric_inverse(raw, cw, ch);

        assert!((mapped_back.x - 37.25).abs() < 0.001);
        assert!((mapped_back.y - 18.5).abs() < 0.001);
    }

    #[test]
    fn zooming_around_the_cursor_keeps_the_same_map_position_under_it() {
        let center = pos2(50.0, 40.0);
        let canvas_center = pos2(400.0, 300.0);
        let cursor = pos2(560.0, 340.0);
        let (base_cw, base_ch) = fit_isometric_cells(vec2(100.0, 50.0), vec2(816.0, 616.0));
        let old_zoom = 1.0;
        let new_zoom = 1.25;
        let world_before = center
            + isometric_inverse(
                cursor - canvas_center,
                base_cw * old_zoom,
                base_ch * old_zoom,
            );

        let next_center = center_after_cursor_zoom(
            center,
            canvas_center,
            cursor,
            base_cw,
            base_ch,
            old_zoom,
            new_zoom,
        );
        let world_after = next_center
            + isometric_inverse(
                cursor - canvas_center,
                base_cw * new_zoom,
                base_ch * new_zoom,
            );

        assert!((world_before.x - world_after.x).abs() < 0.0001);
        assert!((world_before.y - world_after.y).abs() < 0.0001);
    }

    #[test]
    fn hover_coordinate_tooltip_is_placed_next_to_the_cursor() {
        let canvas = Rect::from_min_size(pos2(100.0, 50.0), vec2(300.0, 200.0));
        let cursor = pos2(180.0, 120.0);

        let tooltip = hover_tooltip_rect(cursor, vec2(100.0, 26.0), canvas);

        assert_eq!(tooltip.min, pos2(194.0, 138.0));
    }

    #[test]
    fn hover_coordinate_tooltip_flips_at_the_right_and_bottom_edges() {
        let canvas = Rect::from_min_size(pos2(100.0, 50.0), vec2(300.0, 200.0));
        let cursor = pos2(390.0, 240.0);

        let tooltip = hover_tooltip_rect(cursor, vec2(100.0, 26.0), canvas);

        assert_eq!(tooltip.min, pos2(280.0, 204.0));
        assert!(tooltip.right() <= canvas.right() - 4.0);
        assert!(tooltip.bottom() <= canvas.bottom() - 4.0);
    }

    #[test]
    fn aggregated_right_entries_are_sorted_nearest_first() {
        let mut entries = vec![
            test_entry(RightKind::Clue, "远处宝箱", 10, 10),
            test_entry(RightKind::Npc, "附近士兵", 2, 1),
            test_entry(RightKind::Teleport, "传送点", 1, 1),
        ];

        sort_right_entries(&mut entries, Some(Cell::new(1, 1)));

        assert_eq!(
            entries
                .iter()
                .map(|entry| entry.label.as_str())
                .collect::<Vec<_>>(),
            ["传送点", "附近士兵", "远处宝箱"]
        );
    }

    fn marker_test_view(teleports: Vec<TeleportGroup>) -> ViewModel {
        let map = cg_map::MapData {
            width: 8,
            height: 8,
            ground: vec![0; 64],
            objects: vec![0; 64],
            flags: vec![0; 64],
        };
        let mut view = ViewModel {
            chinese_script: ChineseScript::Simplified,
            connection: ConnectionStatus::Online,
            map_name: "测试地图".to_owned(),
            player: Some(Cell::new(1, 1)),
            stair_guidance: true,
            scene: Some(Arc::new(MapScene {
                revision: 1,
                key: "map/0/test.dat".to_owned(),
                pixels: Arc::new(cg_map::MapPixels {
                    width: 8,
                    height: 8,
                    rgba: vec![220; 8 * 8 * 4],
                }),
                terrain: Arc::new(cg_map::TerrainMap::classify(
                    &map,
                    &cg_map::GraphicCatalog::new(),
                )),
                stairs: Vec::new(),
                teleports,
                npcs: Vec::new(),
                ground_items: Vec::new(),
                clues: Vec::new(),
                gathering: Vec::new(),
            })),
            ..ViewModel::default()
        };
        view.map_path = Some(r"map\0\1000.dat".to_owned());
        view
    }

    #[test]
    fn enabling_follow_resumes_pan_for_a_stationary_player_without_breaking_manual_views() {
        let ctx = egui::Context::default();
        let mut view = marker_test_view(vec![]);
        view.zoom = 2.0;
        view.follow_player = true;
        let mut mapper = MapperUi::default();
        let frame = |mapper: &mut MapperUi, view: &ViewModel| {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, DEFAULT_WINDOW_SIZE.into())),
                ..Default::default()
            };
            let _ = ctx.run_ui(input, |ui| {
                mapper.show(ui, view);
            });
        };
        frame(&mut mapper, &view);
        let panned = pos2(6.5, 6.5);
        mapper.center = panned;
        mapper.manual_pan = true;
        frame(&mut mapper, &view);
        assert_eq!(mapper.center, panned);
        view.follow_player = false;
        frame(&mut mapper, &view);
        assert_eq!(mapper.center, panned);
        view.follow_player = true;
        frame(&mut mapper, &view);
        assert!(!mapper.manual_pan);
        assert!(mapper.center.distance(pos2(1.5, 1.5)) < panned.distance(pos2(1.5, 1.5)));

        mapper.coordinate_input = "5,6".into();
        mapper.confirm_coordinate(&view, &mut Vec::new());
        frame(&mut mapper, &view);
        assert_eq!(mapper.center, pos2(5.5, 6.5));
        view.player = Some(Cell::new(2, 2));
        frame(&mut mapper, &view);
        assert!(!mapper.manual_pan);
        assert!(mapper.center.x < 5.5);
        mapper.zoom = 1.0;
        frame(&mut mapper, &view);
        assert_eq!(mapper.center, pos2(4.0, 4.0));
    }

    #[test]
    fn ground_items_appear_in_all_and_items_not_in_npc_results() {
        let mut view = marker_test_view(vec![]);
        view.ground_items_visible = true;
        let scene = Arc::make_mut(view.scene.as_mut().unwrap());
        scene.ground_items = vec![crate::view_model::NamedPoint {
            name: "白色宝箱".into(),
            key: "ground-item:2:3:白色寶箱".into(),
            cell: Cell::new(2, 3),
        }];
        let mut mapper = MapperUi {
            show_right: true,
            ..Default::default()
        };
        mapper.synchronize_scene(&view);
        for tab in [RightTab::All, RightTab::Clues] {
            mapper.right_tab = tab;
            let text = rendered_text_with_mapper(&view, &mut mapper).join(" ");
            assert!(text.contains("■ 白色宝箱") && text.contains("(2, 3)"));
            assert!(text.contains("道具 1") && text.contains("NPC 0"));
        }
        mapper.right_filter = "宝箱".into();
        let text = rendered_text_with_mapper(&view, &mut mapper).join(" ");
        assert!(text.contains("■ 白色宝箱"));
        mapper.right_filter.clear();
        mapper.right_tab = RightTab::Npcs;
        let text = rendered_text_with_mapper(&view, &mut mapper).join(" ");
        assert!(!text.contains("白色宝箱"));
    }

    #[test]
    fn ground_item_checkbox_is_independent_of_the_npc_toggle() {
        let ctx = egui::Context::default();
        let mut view = marker_test_view(vec![]);
        view.ground_items_supported = true;
        let mut mapper = MapperUi {
            script: ChineseScript::Simplified,
            ..Default::default()
        };
        for enabled in [false, true] {
            view.ground_items_visible = enabled;
            let mut frame = |events| {
                let mut actions = Vec::new();
                let input = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(520., 4200.))),
                    events,
                    ..Default::default()
                };
                let output = ctx.run_ui(input, |ui| {
                    mapper.settings_modal(ui, &view, &mut actions);
                });
                (output, actions)
            };
            frame(vec![]);
            let output = frame(vec![]).0;
            let actions = frame(click(&output, "显示地面物品")).1;
            assert!(
                matches!(actions.as_slice(), [UiAction::SetGroundItemsVisible(value)] if *value != enabled)
            );
        }
    }

    #[test]
    fn npc_drawer_replaces_coordinates_without_player_motion_or_map_reload() {
        let mut view = marker_test_view(vec![]);
        view.npc_visible = true;
        let mut mapper = MapperUi {
            show_right: true,
            ..Default::default()
        };
        let ctx = egui::Context::default();
        mapper.synchronize_scene(&view);
        for (east, tab) in [(2, RightTab::Npcs), (3, RightTab::Npcs), (4, RightTab::All)] {
            mapper.right_tab = tab;
            Arc::make_mut(view.scene.as_mut().unwrap()).npcs =
                vec![crate::view_model::NamedPoint {
                    name: "冰企鹅".into(),
                    key: format!("npc:{east}:2"),
                    cell: Cell::new(east, 2),
                }];
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(640.0, 500.0))),
                ..Default::default()
            };
            let output = ctx.run_ui(input, |ui| {
                let _ = mapper.show(ui, &view);
            });
            let mut text = Vec::new();
            for clipped in &output.shapes {
                collect_shape_text(&clipped.shape, &mut text);
            }
            let rows: Vec<_> = text.iter().filter(|s| s.contains("● 冰企鹅")).collect();
            assert_eq!(rows.len(), 1, "{text:?}");
            assert!(rows[0].contains(&format!("({east}, 2)")), "{rows:?}");
        }
    }

    #[test]
    fn named_teleport_uses_destination_name_in_list_and_guidance() {
        let mut named = teleport_group(&[Cell::new(2, 2)]);
        named.name = Some("芙蕾雅".to_owned());
        let unnamed = teleport_group(&[Cell::new(6, 6)]);
        let view = marker_test_view(vec![named, unnamed]);

        let mut mapper = MapperUi::default();
        let text = rendered_text_with_mapper(&view, &mut mapper).join("\n");

        assert!(text.contains("◆ 芙蕾雅"), "named portal missing: {text}");
        assert!(
            text.contains("◆ 传送点"),
            "unnamed fallback missing: {text}"
        );
        let guidance =
            nearby_exit_guidance(view.player, &[], &view.scene.as_ref().unwrap().teleports)
                .expect("nearest named portal guidance");
        assert_eq!(guidance.name, Some("芙蕾雅"));
    }

    #[test]
    fn right_search_normalizes_coordinate_spaces_and_commas() {
        let mut entry = test_entry(RightKind::Npc, "士兵毕安札", 493, 605);
        entry.note = "需要携带解毒药".into();

        assert!(matches_right_filter(&entry, "493, 605"));
        assert!(matches_right_filter(&entry, "493605"));
        assert!(matches_right_filter(&entry, "毕安札"));
        assert!(matches_right_filter(&entry, "解毒药"));
        assert!(!matches_right_filter(&entry, "582617"));
    }

    #[test]
    fn selected_list_items_keep_type_color_and_only_add_a_border() {
        let theme = Theme::light();
        let accent = Color32::from_rgb(30, 120, 210);
        let normal = list_button_colors(&theme, accent, false, false);
        let selected = list_button_colors(&theme, accent, true, false);
        let map_highlighted = list_button_colors(&theme, accent, false, true);
        assert_eq!(normal.text, accent);
        assert_eq!(selected.text, accent);
        assert_eq!(selected.border, Some(theme.selection));
        assert_eq!(normal.border, None);
        assert_ne!(map_highlighted.fill, normal.fill);
        assert_eq!(
            map_highlighted.border,
            Some(theme.accent.gamma_multiply(0.55))
        );
    }

    #[test]
    fn map_hover_prefers_overlapping_npc_over_stair_and_respects_hit_radius() {
        let markers = [
            HoveredMapMarker {
                key: "stair:10:10".to_owned(),
                cell: Cell::new(10, 10),
                position: pos2(100.0, 100.0),
                radius: 12.0,
                priority: 10,
                tooltip: None,
                kind: HoveredMarkerKind::Standard,
                navigates_on_click: true,
            },
            HoveredMapMarker {
                key: "npc:10:10".to_owned(),
                cell: Cell::new(10, 10),
                position: pos2(100.0, 100.0),
                radius: 14.0,
                priority: 30,
                tooltip: None,
                kind: HoveredMarkerKind::Standard,
                navigates_on_click: true,
            },
        ];

        assert_eq!(
            hovered_marker_at(pos2(102.0, 100.0), &markers).map(|marker| marker.key.as_str()),
            Some("npc:10:10")
        );
        assert!(hovered_marker_at(pos2(130.0, 100.0), &markers).is_none());
    }

    #[test]
    fn main_map_hover_finds_visible_routes_but_keeps_markers_on_top() {
        let routes = vec![MapRouteView {
            id: "route".to_owned(),
            scheme_id: "scheme".to_owned(),
            scheme_name: "任务".to_owned(),
            name: "沿墙路线".to_owned(),
            note: "终点在宝箱旁".to_owned(),
            waypoints: vec![Cell::new(0, 0), Cell::new(4, 4)],
            direction: RouteDirection::None,
            style: RouteStyle::Recommended,
            visible: true,
            accent: [47, 143, 112],
            editing: false,
        }];
        let to_screen = |cell: Cell| pos2(cell.east as f32 * 10.0, cell.south as f32 * 10.0);
        let marker = HoveredMapMarker {
            key: "npc".to_owned(),
            cell: Cell::new(2, 2),
            position: pos2(20.0, 20.0),
            radius: 14.0,
            priority: 30,
            tooltip: Some("NPC".to_owned()),
            kind: HoveredMarkerKind::Standard,
            navigates_on_click: true,
        };

        assert_eq!(
            hovered_live_route(Some(pos2(20.0, 23.0)), None, &routes, to_screen)
                .map(|route| route.id.as_str()),
            Some("route")
        );
        assert!(
            hovered_live_route(Some(pos2(20.0, 23.0)), Some(&marker), &routes, to_screen).is_none()
        );
        assert!(hovered_live_route(Some(pos2(20.0, 3.0)), None, &routes, to_screen).is_none());
        assert!(hovered_live_route(None, None, &routes, to_screen).is_none());
        assert_eq!(
            saved_route_tooltip_text(&routes[0], ChineseScript::Simplified),
            "路线 · 沿墙路线\n方案：任务\n路径点：2 个路径点\n备注：终点在宝箱旁"
        );
        let mut without_note = routes[0].clone();
        without_note.note.clear();
        assert_eq!(
            saved_route_tooltip_text(&without_note, ChineseScript::Simplified),
            "路线 · 沿墙路线\n方案：任务\n路径点：2 个路径点\n备注：无"
        );
        assert_eq!(
            saved_route_tooltip_text(&routes[0], ChineseScript::Traditional),
            "路線 · 沿墙路线\n方案：任务\n路徑點：2 個路徑點\n備註：终点在宝箱旁"
        );
    }

    #[test]
    fn map_hover_click_routes_gatherings_and_user_annotations_to_navigation() {
        let gathering = HoveredMapMarker {
            key: "mining:gold:location".to_owned(),
            cell: Cell::new(10, 12),
            position: pos2(100.0, 120.0),
            radius: 16.0,
            priority: 25,
            tooltip: Some("采集物".to_owned()),
            kind: HoveredMarkerKind::Gathering,
            navigates_on_click: true,
        };
        assert!(matches!(
            gathering.click_action(),
            UiAction::NavigateGathering { location_id } if location_id == "mining:gold:location"
        ));

        let annotation = HoveredMapMarker {
            key: "annotation:task-npc".to_owned(),
            cell: Cell::new(20, 21),
            position: pos2(200.0, 210.0),
            radius: 18.0,
            priority: 50,
            tooltip: Some("NPC 标注".to_owned()),
            kind: HoveredMarkerKind::Annotation,
            navigates_on_click: true,
        };
        assert!(matches!(
            annotation.click_action(),
            UiAction::NavigateMarker { key, cell }
                if key == "annotation:task-npc" && cell == Cell::new(20, 21)
        ));
    }

    #[test]
    fn game_clock_uses_the_world_anchored_period_boundaries() {
        let at_utc8 = |hour: u64, minute: u64, second: u64| {
            let local_seconds = hour * 3600 + minute * 60 + second;
            game_time_at_unix((local_seconds + 86_400 - 8 * 3600) % 86_400)
        };

        let cases = [
            (0, 0, 0, GamePeriod::Dawn, 120, GamePeriod::Day, 2),
            (0, 1, 59, GamePeriod::Dawn, 1, GamePeriod::Day, 2),
            (0, 2, 0, GamePeriod::Day, 2700, GamePeriod::Dusk, 47),
            (0, 46, 59, GamePeriod::Day, 1, GamePeriod::Dusk, 47),
            (0, 47, 0, GamePeriod::Dusk, 900, GamePeriod::Night, 62),
            (1, 1, 59, GamePeriod::Dusk, 1, GamePeriod::Night, 62),
            (1, 2, 0, GamePeriod::Night, 2700, GamePeriod::Dawn, 107),
            (1, 46, 59, GamePeriod::Night, 1, GamePeriod::Dawn, 107),
            (1, 47, 0, GamePeriod::Dawn, 900, GamePeriod::Day, 122),
            (1, 59, 59, GamePeriod::Dawn, 121, GamePeriod::Day, 122),
            (2, 0, 0, GamePeriod::Dawn, 120, GamePeriod::Day, 122),
            (23, 47, 0, GamePeriod::Dawn, 900, GamePeriod::Day, 2),
        ];

        for (hour, minute, second, period, remaining, next, transition) in cases {
            let info = at_utc8(hour, minute, second);
            assert_eq!(
                (
                    info.period,
                    info.remaining_seconds,
                    info.next_period,
                    info.next_transition_minute
                ),
                (period, remaining, next, transition),
                "UTC+8 {hour:02}:{minute:02}:{second:02}"
            );
        }
    }

    #[test]
    fn game_clock_labels_show_remaining_duration_and_next_change() {
        let local_seconds = 18 * 3600 + 52 * 60 + 28;
        let info = game_time_at_unix((local_seconds + 86_400 - 8 * 3600) % 86_400);

        assert_eq!(info.period, GamePeriod::Dusk);
        assert_eq!(info.next_period, GamePeriod::Night);
        assert_eq!(info.next_transition_label(), "19:02");
        assert_eq!(info.display_label(), "黄昏 · 剩余 9分32秒");
        let whole_minute = game_time_at_unix(((18 * 60 + 52) - 8 * 60) * 60);
        assert_eq!(whole_minute.display_label(), "黄昏 · 剩余 10分0秒");
    }

    #[test]
    fn nearby_guidance_prefers_the_nearest_stair_over_teleports() {
        let player = Cell::new(10, 10);
        let stairs = [
            StairPoint {
                cell: Cell::new(10, 15),
                kind: MarkerKind::StairDown,
            },
            StairPoint {
                cell: Cell::new(13, 11),
                kind: MarkerKind::StairUp,
            },
            StairPoint {
                cell: Cell::new(25, 25),
                kind: MarkerKind::StairUnknown,
            },
        ];
        let teleports = [teleport_group(&[Cell::new(11, 10)])];

        let guidance = nearby_exit_guidance(Some(player), &stairs, &teleports).unwrap();

        assert_eq!(Cell::new(13, 11), guidance.cell);
        assert_eq!(GuidanceKind::Stair(MarkerKind::StairUp), guidance.kind);
        assert_eq!(3, guidance.distance);
        assert_eq!("↗", guidance.arrow);
        assert_eq!("stair:13:11", guidance.key());
    }

    #[test]
    fn nearby_guidance_falls_back_to_a_close_teleport_then_hides() {
        let player = Cell::new(10, 10);
        let far_stair = [StairPoint {
            cell: Cell::new(19, 10),
            kind: MarkerKind::StairUp,
        }];
        let mut named_teleport = teleport_group(&[Cell::new(10, 15), Cell::new(11, 15)]);
        named_teleport.name = Some("芙蕾雅".to_owned());
        let teleports = [named_teleport];

        let guidance = nearby_exit_guidance(Some(player), &far_stair, &teleports).unwrap();
        assert_eq!(Cell::new(10, 15), guidance.cell);
        assert_eq!(GuidanceKind::Teleport, guidance.kind);
        assert_eq!(5, guidance.distance);
        assert_eq!("↘", guidance.arrow);
        assert_eq!(Cell::new(10, 15), guidance.cell);
        assert_eq!(pos2(11.0, 15.5), guidance.center);
        assert_eq!(Some("芙蕾雅"), guidance.name);
        assert_eq!("teleport:10:15", guidance.key());

        let far_teleports = [teleport_group(&[Cell::new(10, 30)])];
        assert!(nearby_exit_guidance(Some(player), &far_stair, &far_teleports).is_none());
        assert!(nearby_exit_guidance(None, &far_stair, &teleports).is_none());
    }

    #[test]
    fn standing_on_a_cave_entrance_gets_the_arrival_highlight() {
        let player = Cell::new(116, 64);
        let entrances = [StairPoint {
            cell: player,
            kind: MarkerKind::CaveEntrance,
        }];

        let guidance = nearby_exit_guidance(Some(player), &entrances, &[]).unwrap();

        assert_eq!(player, guidance.cell);
        assert_eq!(GuidanceKind::Stair(MarkerKind::CaveEntrance), guidance.kind);
        assert_eq!(0, guidance.distance);
        assert_eq!("stair:116:64", guidance.key());
    }

    fn teleport_group(cells: &[Cell]) -> TeleportGroup {
        let center_east =
            cells.iter().map(|cell| cell.east as f32 + 0.5).sum::<f32>() / cells.len() as f32;
        let center_south = cells
            .iter()
            .map(|cell| cell.south as f32 + 0.5)
            .sum::<f32>()
            / cells.len() as f32;
        let anchor = cells
            .iter()
            .copied()
            .min_by(|left, right| {
                let distance = |cell: &Cell| {
                    (cell.east as f32 + 0.5 - center_east).powi(2)
                        + (cell.south as f32 + 0.5 - center_south).powi(2)
                };
                distance(left)
                    .total_cmp(&distance(right))
                    .then_with(|| left.south.cmp(&right.south))
                    .then_with(|| left.east.cmp(&right.east))
            })
            .unwrap();
        TeleportGroup {
            anchor,
            cells: cells.to_vec(),
            center: [center_east, center_south],
            name: None,
            destination_maps: Vec::new(),
        }
    }

    fn test_entry(kind: RightKind, label: &str, east: i32, south: i32) -> RightEntry {
        RightEntry {
            kind,
            key: format!("{kind:?}:{east}:{south}"),
            label: label.to_owned(),
            cell: Cell::new(east, south),
            note: String::new(),
        }
    }
}
