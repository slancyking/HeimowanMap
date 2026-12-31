#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod china_ip;
mod content;
mod controller;
mod game_text;
mod local_maps;
mod map_package;
mod map_source;
mod maze;
mod npc_finder;
mod online;
mod runtime_log;
mod system_locale;
mod tasks;
mod trail;
mod update;
mod wiki_fetch;

use cg_ui::app::{DEFAULT_WINDOW_SIZE, MIN_WINDOW_SIZE};
use controller::AppController;
use eframe::egui::{self, pos2, ViewportBuilder, ViewportCommand, WindowLevel};
use eframe::{App, Renderer};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

const APP_ICON_PNG: &[u8] = include_bytes!("../../../assets/app-icon.png");

struct DesktopApp {
    controller: AppController,
    presentation: cg_ui::app::MapperUi,
    npc_finder_notifier: NpcFinderNotifier,
    pending_update_ack: Option<(std::path::PathBuf, String)>,
    applied_window_level: Option<bool>,
    applied_title: Option<String>,
    first_logic_logged: bool,
    first_ui_logged: bool,
    exit_logged: bool,
}

impl DesktopApp {
    fn new(
        mut controller: AppController,
        pending_update_ack: Option<(std::path::PathBuf, String)>,
    ) -> Self {
        log::info!(target: "heimowan_map::startup", "[界面] 创建界面状态");
        let presentation = cg_ui::app::MapperUi::default();
        log::info!(target: "heimowan_map::startup", "[界面] 界面状态已创建");
        controller.check_for_updates_at_startup();
        let npc_finder_notifier =
            NpcFinderNotifier::starting_at(controller.npc_finder_notification_serial());
        Self {
            controller,
            presentation,
            npc_finder_notifier,
            pending_update_ack,
            applied_window_level: None,
            applied_title: None,
            first_logic_logged: false,
            first_ui_logged: false,
            exit_logged: false,
        }
    }

    fn notify_npc_finder(&mut self, ctx: &egui::Context) {
        let serial = self.controller.npc_finder_notification_serial();
        let sound_enabled = self.controller.npc_finder_sound_enabled();
        self.npc_finder_notifier.synchronize(
            serial,
            sound_enabled,
            || {
                let focused = ctx.input(|input| input.viewport().focused == Some(true));
                if !focused {
                    ctx.send_viewport_cmd(ViewportCommand::RequestUserAttention(
                        egui::UserAttentionType::Informational,
                    ));
                }
            },
            notify_npc_found,
        );
    }
}

impl App for DesktopApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if !self.first_logic_logged {
            self.first_logic_logged = true;
            log::info!(target: "heimowan_map::startup", "[运行] 已进入首个逻辑帧");
        }
        self.controller.poll_if_due();
        self.notify_npc_finder(ctx);
        if self.controller.exit_requested() {
            if !self.exit_logged {
                self.exit_logged = true;
                log::info!(target: "heimowan_map::startup", "[退出] 更新流程请求关闭窗口");
            }
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return;
        }
        ctx.request_repaint_after(self.controller.repaint_delay());
        let top_most = self.controller.top_most();
        if self.applied_window_level != Some(top_most) {
            ctx.send_viewport_cmd(ViewportCommand::WindowLevel(if top_most {
                WindowLevel::AlwaysOnTop
            } else {
                WindowLevel::Normal
            }));
            self.applied_window_level = Some(top_most);
        }
        let title = self.controller.window_title();
        if self.applied_title.as_deref() != Some(title.as_str()) {
            ctx.send_viewport_cmd(ViewportCommand::Title(title.clone()));
            self.applied_title = Some(title);
        }
        let viewport = ctx.input(|input| input.viewport().clone());
        if viewport.minimized != Some(true) && viewport.maximized != Some(true) {
            if let (Some(outer), Some(inner)) = (viewport.outer_rect, viewport.inner_rect) {
                let width = inner.width().round();
                let height = inner.height().round();
                if width >= 320.0 && height >= 240.0 {
                    self.controller
                        .set_window_bounds(cg_settings::WindowBounds {
                            x: outer.min.x.round() as i32,
                            y: outer.min.y.round() as i32,
                            width: width as u32,
                            height: height as u32,
                        });
                }
            }
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        if !self.first_ui_logged {
            self.first_ui_logged = true;
            log::info!(target: "heimowan_map::startup", "[运行] 已进入首个界面绘制帧");
        }
        let view = self.controller.view_model();
        let actions = self.presentation.show(ui, &view);
        for action in actions {
            self.controller.apply(action);
        }
        if let Some((path, nonce)) = self.pending_update_ack.take() {
            update::write_update_ack(&path, &nonce);
        }
        self.controller.poll_if_due();
        ui.ctx()
            .request_repaint_after(self.controller.repaint_delay());
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        log::info!(target: "heimowan_map::startup", "[退出] 窗口正在关闭，保存设置");
        self.controller.flush_settings();
        log::info!(target: "heimowan_map::startup", "[退出] 设置已保存，界面生命周期结束");
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DesktopRenderer {
    Wgpu,
    WgpuWarp,
    Glow,
}

impl DesktopRenderer {
    fn name(self) -> &'static str {
        match self {
            Self::Wgpu => "WGPU/Direct3D 12（自动选择适配器）",
            Self::WgpuWarp => "WGPU/Direct3D 12（WARP 软件渲染）",
            Self::Glow => "Glow/OpenGL",
        }
    }

    fn eframe_renderer(self) -> Renderer {
        match self {
            Self::Wgpu | Self::WgpuWarp => Renderer::Wgpu,
            Self::Glow => Renderer::Glow,
        }
    }
}

fn main() -> eframe::Result {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    if let Some(index) = arguments
        .iter()
        .position(|argument| argument == "--print-build-profile")
    {
        let profile = cg_game::client::build_profile_id();
        if let Some(path) = arguments.get(index + 1) {
            let _ = std::fs::write(path, format!("{profile}\n"));
        } else {
            println!("{profile}");
        }
        return Ok(());
    }
    if let Some(index) = arguments
        .iter()
        .position(|argument| argument == "--apply-update")
    {
        let _ = runtime_log::init();
        let Some(path) = arguments.get(index + 1) else {
            std::process::exit(2);
        };
        match update::run_update_helper(std::path::Path::new(path)) {
            Ok(()) => std::process::exit(0),
            Err(error) => {
                log::error!(target: "heimowan_map::update", "[更新] 更新助手失败：{error}");
                std::process::exit(1);
            }
        }
    }
    let pending_update_ack = arguments
        .iter()
        .position(|argument| argument == "--update-ack")
        .and_then(|index| {
            Some((
                std::path::PathBuf::from(arguments.get(index + 1)?),
                arguments.get(index + 2)?.clone(),
            ))
        });
    let sync_log = runtime_log::init().and_then(online::diagnostics::start);
    if sync_log.is_none() {
        log::warn!("maze-sync.log unavailable");
    }
    log::info!(target: "heimowan_map::startup", "[启动] 进入 main");
    log::info!(
        target: "heimowan_map::startup",
        "[启动] 编译客户端档案：{}",
        cg_game::client::build_profile_id()
    );
    update::log_last_update_result();
    if pending_update_ack.is_none() {
        log::info!(target: "heimowan_map::startup", "[启动] 清理上次更新临时文件：开始");
        update::cleanup_update_backup();
        log::info!(target: "heimowan_map::startup", "[启动] 清理上次更新临时文件：结束");
    } else {
        log::info!(
            target: "heimowan_map::startup",
            "[启动] 本次为更新后的健康确认启动，保留更新备份直到确认完成"
        );
    }

    let renderers = preferred_renderers();
    log::info!(
        target: "heimowan_map::startup",
        "[渲染] 本次启动顺序：{}",
        renderers
            .iter()
            .map(|renderer| renderer.name())
            .collect::<Vec<_>>()
            .join(" → ")
    );

    let mut last_error = None;
    for (index, renderer) in renderers.iter().copied().enumerate() {
        if index > 0 {
            log::warn!(
                target: "heimowan_map::startup",
                "[渲染] {} 未能创建界面，开始回退到 {}",
                renderers[index - 1].name(),
                renderer.name()
            );
        }
        let DesktopRunOutcome {
            result,
            initialized,
        } = run_desktop(renderer, pending_update_ack.clone());
        match result {
            Ok(()) => return Ok(()),
            Err(error) => {
                log::error!(
                    target: "heimowan_map::startup",
                    "[错误] {} {}：{error}",
                    renderer.name(),
                    if initialized {
                        "运行中断"
                    } else {
                        "初始化失败"
                    }
                );
                last_error = Some((renderer, error, initialized));
                // 已经创建过窗口后的运行错误属于本次会话，不自动换渲染器重开窗口。
                if initialized {
                    break;
                }
            }
        }
    }

    Err(last_error
        .map(|(_, error, _)| error)
        .unwrap_or_else(|| panic!("at least one desktop renderer must be configured")))
}

struct DesktopRunOutcome {
    result: eframe::Result,
    initialized: bool,
}

fn preferred_renderers() -> Vec<DesktopRenderer> {
    let mut renderers = if cfg!(windows) {
        vec![
            DesktopRenderer::Wgpu,
            DesktopRenderer::WgpuWarp,
            DesktopRenderer::Glow,
        ]
    } else {
        vec![
            DesktopRenderer::Glow,
            DesktopRenderer::Wgpu,
            DesktopRenderer::WgpuWarp,
        ]
    };
    if std::env::var("HEIMOWAN_WGPU_SOFTWARE")
        .ok()
        .is_some_and(|value| {
            matches!(
                value.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "cpu" | "warp"
            )
        })
    {
        renderers = vec![
            DesktopRenderer::WgpuWarp,
            DesktopRenderer::Wgpu,
            DesktopRenderer::Glow,
        ];
    }
    if let Ok(preference) = std::env::var("HEIMOWAN_RENDERER") {
        match preference.trim().to_ascii_lowercase().as_str() {
            "wgpu" | "dx12" | "direct3d" => {
                renderers = vec![
                    DesktopRenderer::Wgpu,
                    DesktopRenderer::WgpuWarp,
                    DesktopRenderer::Glow,
                ];
            }
            "glow" | "opengl" => {
                renderers = vec![
                    DesktopRenderer::Glow,
                    DesktopRenderer::Wgpu,
                    DesktopRenderer::WgpuWarp,
                ];
            }
            "" => {}
            other => {
                log::warn!(
                    target: "heimowan_map::render",
                    "[渲染] 忽略未知的 HEIMOWAN_RENDERER={other}，使用默认顺序"
                );
            }
        }
    }
    renderers
}

fn run_desktop(
    renderer: DesktopRenderer,
    pending_update_ack: Option<(std::path::PathBuf, String)>,
) -> DesktopRunOutcome {
    log::info!(target: "heimowan_map::startup", "[启动] 初始化应用控制器：开始");
    let controller = AppController::new();
    log::info!(target: "heimowan_map::startup", "[启动] 初始化应用控制器：完成");
    let saved_bounds = controller.window_bounds();
    let initial_title = controller.window_title();
    let mut viewport = ViewportBuilder::default()
        .with_title(initial_title.clone())
        .with_min_inner_size(MIN_WINDOW_SIZE);
    log::info!(
        target: "heimowan_map::startup",
        "[启动] 解码内嵌窗口图标，标题={initial_title}"
    );
    let icon = eframe::icon_data::from_png_bytes(APP_ICON_PNG)
        .expect("the embedded application icon must be a valid PNG");
    viewport = viewport.with_icon(icon);
    if let Some(bounds) = saved_bounds {
        viewport = viewport
            .with_inner_size([bounds.width as f32, bounds.height as f32])
            .with_position(pos2(bounds.x as f32, bounds.y as f32));
    } else {
        viewport = viewport.with_inner_size(DEFAULT_WINDOW_SIZE);
    }
    log::info!(
        target: "heimowan_map::startup",
        "[界面] 窗口参数：{:?}",
        saved_bounds
    );
    let mut options = eframe::NativeOptions {
        viewport,
        renderer: renderer.eframe_renderer(),
        ..Default::default()
    };
    if matches!(renderer, DesktopRenderer::Wgpu | DesktopRenderer::WgpuWarp) {
        options.wgpu_options = wgpu_configuration(renderer == DesktopRenderer::WgpuWarp);
    }
    let initialized = Arc::new(AtomicBool::new(false));
    let initialized_in_callback = Arc::clone(&initialized);
    log::info!(
        target: "heimowan_map::startup",
        "[界面] 创建原生窗口并初始化 {}：开始",
        renderer.name()
    );
    let result = eframe::run_native(
        &initial_title,
        options,
        Box::new(move |creation| {
            initialized_in_callback.store(true, Ordering::Release);
            log::info!(
                target: "heimowan_map::startup",
                "[界面] {} 的 eframe 创建回调已进入",
                renderer.name()
            );
            log::info!(
                target: "heimowan_map::startup",
                "[界面] 安装界面字体：开始"
            );
            cg_ui::app::MapperUi::install_fonts(&creation.egui_ctx);
            log::info!(
                target: "heimowan_map::startup",
                "[界面] 安装界面字体：完成"
            );
            Ok(Box::new(DesktopApp::new(controller, pending_update_ack)))
        }),
    );
    match &result {
        Ok(()) => {
            log::info!(target: "heimowan_map::startup", "[退出] eframe 主循环正常返回");
        }
        Err(error) => {
            log::error!(
                target: "heimowan_map::startup",
                "[错误] {} {}：{error}",
                renderer.name(),
                if initialized.load(Ordering::Acquire) {
                    "主循环失败"
                } else {
                    "初始化失败"
                }
            );
        }
    }
    DesktopRunOutcome {
        result,
        initialized: initialized.load(Ordering::Acquire),
    }
}

#[derive(Default)]
struct NpcFinderNotifier {
    applied_serial: u64,
}

impl NpcFinderNotifier {
    fn starting_at(serial: u64) -> Self {
        Self {
            applied_serial: serial,
        }
    }

    fn synchronize(
        &mut self,
        serial: u64,
        sound_enabled: bool,
        mut request_attention: impl FnMut(),
        mut play_sound: impl FnMut(),
    ) -> bool {
        if serial <= self.applied_serial {
            return false;
        }
        self.applied_serial = serial;
        request_attention();
        if sound_enabled {
            play_sound();
        }
        true
    }
}

fn notify_npc_found() {
    #[cfg(windows)]
    unsafe {
        windows_sys::Win32::System::Diagnostics::Debug::MessageBeep(
            windows_sys::Win32::UI::WindowsAndMessaging::MB_ICONASTERISK,
        );
    }
}

fn wgpu_configuration(software_only: bool) -> eframe::WgpuConfiguration {
    use eframe::egui_wgpu::{adapter_info_summary, WgpuConfiguration, WgpuSetup};
    use eframe::wgpu::{Backends, DeviceType};

    let mut configuration =
        WgpuConfiguration::default().with_surface_config(eframe::SurfaceConfig::LOW_LATENCY);
    if let WgpuSetup::CreateNew(ref mut setup) = configuration.wgpu_setup {
        // Windows 虚拟机通常没有可用的硬件 Direct3D 12 设备，但 Windows 自带
        // Microsoft Basic Render Driver（WARP）。明确使用 DX12，避免落到同一台
        // 虚拟机里同样不完整的 OpenGL/Vulkan 实现。
        setup.instance_descriptor.backends = Backends::DX12;
        setup.native_adapter_selector = Some(Arc::new(move |adapters, surface| {
            let mut candidates = Vec::new();
            for (index, adapter) in adapters.iter().enumerate() {
                let info = adapter.get_info();
                let compatible =
                    surface.is_none_or(|surface| adapter.is_surface_supported(surface));
                log::info!(
                    target: "heimowan_map::render",
                    "[渲染] DX12 适配器[{index}]：{}；支持当前窗口={compatible}",
                    adapter_info_summary(&info)
                );
                if compatible && (!software_only || info.device_type == DeviceType::Cpu) {
                    candidates.push((index, adapter, info.device_type));
                }
            }

            let rank = |device_type: DeviceType| -> u8 {
                match device_type {
                    DeviceType::DiscreteGpu => 0,
                    DeviceType::IntegratedGpu => 1,
                    DeviceType::VirtualGpu => 2,
                    DeviceType::Cpu => 3,
                    DeviceType::Other => 4,
                }
            };
            candidates
                .into_iter()
                .min_by_key(|(index, _, device_type)| (rank(*device_type), *index))
                .map(|(_, adapter, _)| adapter.clone())
                .ok_or_else(|| {
                    if software_only {
                        "没有发现可用的 Direct3D 12 WARP 软件适配器".to_owned()
                    } else if adapters.is_empty() {
                        "没有发现可用的 Direct3D 12 适配器（包括 WARP）".to_owned()
                    } else {
                        format!(
                            "发现 {} 个 Direct3D 12 适配器，但都不支持当前窗口显示",
                            adapters.len()
                        )
                    }
                })
        }));
    }
    configuration
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notifier_emits_attention_once_and_respects_sound_preference() {
        let mut notifier = NpcFinderNotifier::starting_at(0);
        let mut attention = 0;
        let mut sounds = 0;

        assert!(notifier.synchronize(1, true, || attention += 1, || sounds += 1));
        assert!(!notifier.synchronize(1, true, || attention += 1, || sounds += 1));
        assert_eq!((attention, sounds), (1, 1));

        assert!(notifier.synchronize(2, false, || attention += 1, || sounds += 1));
        assert_eq!((attention, sounds), (2, 1));
    }
}
