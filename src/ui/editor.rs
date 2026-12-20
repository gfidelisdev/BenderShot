use crate::config::ToolbarPosition;
use crate::export::Exporter;
use crate::model::{AnnotationItem, FontFamily, ObfuscateKind, Scene, TextBackground, ToolMode};
use crate::rasterize::{apply_obfuscation, apply_smudge_step, rasterize_scene};
use crate::ui::theme::{apply_adwaita_theme, AdwaitaThemeMode};
use eframe::egui::{self, Color32, Frame, Margin, Pos2, Rect, Rounding, Stroke, Vec2};
use image::RgbaImage;
use std::sync::mpsc::Sender;

#[derive(Clone)]
pub(crate) struct EditorStateSnapshot {
    base_image: RgbaImage,
    items: Vec<AnnotationItem>,
    next_badge_number: u32,
    selected_item_index: Option<usize>,
}

struct InlineTextState {
    pos: [f32; 2],
    text: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ArrowHandle {
    Start,
    End,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum BezierHandle {
    Start,
    Control,
    End,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum CropHandle {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
    Inside,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum DragMode {
    None,
    TranslateItem,
    ResizeArrow { item_index: usize, handle: ArrowHandle },
    ResizeBezier { item_index: usize, handle: BezierHandle },
    MovePolygonVertex { item_index: usize, vertex_index: usize },
    AdjustCrop { handle: CropHandle },
    MovePerspectiveCorner { corner_index: usize },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShortcutTarget {
    Screenshot,
    ActiveWindow,
    Region,
    ScreenRecord,
}

pub struct EditorTab {
    pub id: u64,
    pub title: String,
    pub timestamp_str: String,
    pub mode: crate::capture::CaptureMode,
    pub base_image: RgbaImage,
    pub(crate) undo_stack: Vec<EditorStateSnapshot>,
    pub(crate) redo_stack: Vec<EditorStateSnapshot>,
    pub texture: Option<egui::TextureHandle>,
    pub scene: Scene,
    pub selected_item_index: Option<usize>,
    pub crop_selection: Option<Rect>,
    pub perspective_corners: Option<[[f32; 2]; 4]>,
    pub zoom_scale: f32,
    pub pan_offset: Vec2,
    pub auto_fit: bool,
    pub video_source_path: Option<std::path::PathBuf>,
    pub video_duration_ms: u64,
    pub current_time_ms: u64,
    pub is_playing: bool,
    pub last_playback_tick: Option<std::time::Instant>,
    pub frame_cache_dir: Option<std::path::PathBuf>,
    pub last_cached_idx: u64,
}

impl EditorTab {
    pub fn new(
        id: u64,
        base_image: RgbaImage,
        mode: crate::capture::CaptureMode,
        timestamp_str: String,
        video_source_path: Option<std::path::PathBuf>,
        video_duration_ms: u64,
    ) -> Self {
        let title = format!("📷 {}", timestamp_str);
        Self {
            id,
            title,
            timestamp_str,
            mode,
            base_image,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            texture: None,
            scene: Scene::new(),
            selected_item_index: None,
            crop_selection: None,
            perspective_corners: None,
            zoom_scale: 1.0,
            pan_offset: Vec2::ZERO,
            auto_fit: true,
            video_source_path,
            video_duration_ms,
            current_time_ms: 0,
            is_playing: false,
            last_playback_tick: None,
            frame_cache_dir: None,
            last_cached_idx: 0,
        }
    }

    pub fn is_dirty(&self) -> bool {
        !self.scene.items.is_empty() || !self.undo_stack.is_empty()
    }
}

pub struct EditorApp {
    pub base_image: RgbaImage,
    undo_stack: Vec<EditorStateSnapshot>,
    redo_stack: Vec<EditorStateSnapshot>,
    texture: Option<egui::TextureHandle>,
    pub scene: Scene,
    pub current_tool: ToolMode,
    current_color: [u8; 4],
    stroke_width: f32,
    drag_start: Option<Pos2>,
    drag_current: Option<Pos2>,
    drag_mode: DragMode,
    crop_selection: Option<Rect>,
    perspective_corners: Option<[[f32; 2]; 4]>,
    active_inline_text: Option<InlineTextState>,
    show_loupe: bool,
    show_layers_panel: bool,
    show_settings_modal: bool,
    recording_shortcut_target: Option<ShortcutTarget>,
    candidate_shortcut: String,
    candidate_window_shortcut: String,
    candidate_region_shortcut: String,
    candidate_record_shortcut: String,
    shortcut_conflict: Option<String>,
    window_shortcut_conflict: Option<String>,
    region_shortcut_conflict: Option<String>,
    record_shortcut_conflict: Option<String>,
    pub selected_item_index: Option<usize>,
    theme_mode: AdwaitaThemeMode,
    selected_font_family: FontFamily,
    selected_text_bg: TextBackground,
    smudge_carried_color: Option<[f32; 4]>,
    color_erase_tolerance: f32,
    freehand_points: Vec<[f32; 2]>,
    video_source_path: Option<std::path::PathBuf>,
    video_duration_ms: u64,
    current_time_ms: u64,
    is_playing: bool,
    last_playback_tick: Option<std::time::Instant>,
    frame_cache_dir: Option<std::path::PathBuf>,
    last_cached_idx: u64,
    status_message: Option<(String, std::time::Instant)>,
    pin_sender: Option<Sender<RgbaImage>>,
    freehand_smoothing: bool,
    freehand_smooth_intensity: u32,
    polygon_sides: u32,
    polygon_is_freeform: bool,
    polygon_freeform_points: Vec<[f32; 2]>,
    bezier_is_arrow: bool,
    pub zoom_scale: f32,
    pub pan_offset: Vec2,
    pub auto_fit: bool,
    pub toolbar_position: crate::config::ToolbarPosition,
    pub toolbar_expanded: bool,
    pub last_viewport_rect: Rect,
    available_update_tag: Option<String>,
    update_check_rx: Option<std::sync::mpsc::Receiver<Option<String>>>,
    // Tabs state
    pub tabs: Vec<EditorTab>,
    pub active_tab_index: usize,
    next_tab_id: u64,
    ipc_rx: Option<std::sync::mpsc::Receiver<crate::ipc::NewCapturePayload>>,
    _ipc_guard: Option<crate::ipc::IpcServerGuard>,
}

impl EditorApp {
    pub fn new(
        base_image: RgbaImage,
        pin_sender: Option<Sender<RgbaImage>>,
        mode: crate::capture::CaptureMode,
    ) -> Self {
        Self::with_ipc(base_image, pin_sender, mode, None, None)
    }

    pub fn with_ipc(
        base_image: RgbaImage,
        pin_sender: Option<Sender<RgbaImage>>,
        mode: crate::capture::CaptureMode,
        ipc_rx: Option<std::sync::mpsc::Receiver<crate::ipc::NewCapturePayload>>,
        ipc_guard: Option<crate::ipc::IpcServerGuard>,
    ) -> Self {
        let is_empty = base_image.width() == 0 || base_image.height() == 0;
        let (current_tool, status_message) = if is_empty {
            (
                ToolMode::Select,
                Some((
                    "📂 Editor pronto. Abra ou arraste uma imagem para começar.".into(),
                    std::time::Instant::now(),
                )),
            )
        } else {
            match mode {
                crate::capture::CaptureMode::Region => (
                    ToolMode::Crop,
                    Some((
                        "📸 Modo Trecho: clique e arraste para selecionar a parte da tela que deseja capturar".into(),
                        std::time::Instant::now(),
                    )),
                ),
                crate::capture::CaptureMode::Window => (
                    ToolMode::Arrow,
                    Some((
                        "🪟 Janela ativa capturada".into(),
                        std::time::Instant::now(),
                    )),
                ),
                crate::capture::CaptureMode::Fullscreen => (
                    ToolMode::Arrow,
                    Some((
                        "🖥️ Tela cheia capturada".into(),
                        std::time::Instant::now(),
                    )),
                ),
            }
        };

        let now_str = chrono::Local::now().format("%H:%M:%S").to_string();
        let initial_tab = EditorTab::new(1, RgbaImage::new(0, 0), mode, now_str, None, 0);

        Self {
            base_image,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            texture: None,
            scene: Scene::new(),
            current_tool,
            current_color: [224, 27, 36, 255], // Adwaita Red
            stroke_width: 4.0,
            drag_start: None,
            drag_current: None,
            drag_mode: DragMode::None,
            crop_selection: None,
            perspective_corners: None,
            active_inline_text: None,
            show_loupe: true,
            show_layers_panel: false,
            show_settings_modal: false,
            recording_shortcut_target: None,
            candidate_shortcut: crate::shortcuts::ShortcutManager::get_current_binding(),
            candidate_window_shortcut: crate::shortcuts::ShortcutManager::get_current_window_binding(),
            candidate_region_shortcut: crate::shortcuts::ShortcutManager::get_current_region_binding(),
            candidate_record_shortcut: crate::shortcuts::ShortcutManager::get_current_record_binding(),
            shortcut_conflict: None,
            window_shortcut_conflict: None,
            region_shortcut_conflict: None,
            record_shortcut_conflict: None,
            selected_item_index: None,
            theme_mode: AdwaitaThemeMode::Dark,
            selected_font_family: FontFamily::Sans,
            selected_text_bg: TextBackground::Halo,
            smudge_carried_color: None,
            color_erase_tolerance: 15.0,
            freehand_points: Vec::new(),
            video_source_path: None,
            video_duration_ms: 0,
            current_time_ms: 0,
            is_playing: false,
            last_playback_tick: None,
            frame_cache_dir: None,
            last_cached_idx: 0,
            status_message,
            pin_sender,
            freehand_smoothing: true,
            freehand_smooth_intensity: 2,
            polygon_sides: 4,
            polygon_is_freeform: false,
            polygon_freeform_points: Vec::new(),
            bezier_is_arrow: false,
            zoom_scale: 1.0,
            pan_offset: Vec2::ZERO,
            auto_fit: true,
            toolbar_position: {
                let cfg = crate::config::AppConfig::load();
                cfg.toolbar_position
            },
            toolbar_expanded: {
                let cfg = crate::config::AppConfig::load();
                cfg.toolbar_expanded
            },
            last_viewport_rect: Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0)),
            available_update_tag: {
                let cfg = crate::config::AppConfig::load();
                let current_ver = crate::config::AppConfig::get_effective_version();
                cfg.latest_known_tag
                    .filter(|tag| crate::updater::is_newer_version(&current_ver, tag))
            },
            update_check_rx: {
                let cfg = crate::config::AppConfig::load();
                if cfg.auto_check_updates {
                    let now = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_secs())
                        .unwrap_or(0);
                    // Check if last check was more than 4 hours ago
                    if now.saturating_sub(cfg.last_update_check_epoch) > 4 * 3600 {
                        let (tx, rx) = std::sync::mpsc::channel();
                        std::thread::spawn(move || {
                            let tag = crate::updater::check_for_updates().ok().flatten().map(|r| r.tag_name);
                            let _ = tx.send(tag);
                        });
                        Some(rx)
                    } else {
                        None
                    }
                } else {
                    None
                }
            },
            tabs: vec![initial_tab],
            active_tab_index: 0,
            next_tab_id: 2,
            ipc_rx,
            _ipc_guard: ipc_guard,
        }
    }

    pub fn save_active_tab_state(&mut self) {
        if let Some(tab) = self.tabs.get_mut(self.active_tab_index) {
            tab.base_image = std::mem::take(&mut self.base_image);
            tab.undo_stack = std::mem::take(&mut self.undo_stack);
            tab.redo_stack = std::mem::take(&mut self.redo_stack);
            tab.texture = self.texture.take();
            tab.scene = std::mem::take(&mut self.scene);
            tab.selected_item_index = self.selected_item_index;
            tab.crop_selection = self.crop_selection;
            tab.perspective_corners = self.perspective_corners;
            tab.zoom_scale = self.zoom_scale;
            tab.pan_offset = self.pan_offset;
            tab.auto_fit = self.auto_fit;
            tab.video_source_path = self.video_source_path.take();
            tab.video_duration_ms = self.video_duration_ms;
            tab.current_time_ms = self.current_time_ms;
            tab.is_playing = self.is_playing;
            tab.last_playback_tick = self.last_playback_tick;
            tab.frame_cache_dir = self.frame_cache_dir.take();
            tab.last_cached_idx = self.last_cached_idx;
        }
    }

    pub fn load_active_tab_state(&mut self) {
        if let Some(tab) = self.tabs.get_mut(self.active_tab_index) {
            self.base_image = std::mem::take(&mut tab.base_image);
            self.undo_stack = std::mem::take(&mut tab.undo_stack);
            self.redo_stack = std::mem::take(&mut tab.redo_stack);
            self.texture = tab.texture.take();
            self.scene = std::mem::take(&mut tab.scene);
            self.selected_item_index = tab.selected_item_index;
            self.crop_selection = tab.crop_selection;
            self.perspective_corners = tab.perspective_corners;
            self.zoom_scale = tab.zoom_scale;
            self.pan_offset = tab.pan_offset;
            self.auto_fit = tab.auto_fit;
            self.video_source_path = tab.video_source_path.take();
            self.video_duration_ms = tab.video_duration_ms;
            self.current_time_ms = tab.current_time_ms;
            self.is_playing = tab.is_playing;
            self.last_playback_tick = tab.last_playback_tick;
            self.frame_cache_dir = tab.frame_cache_dir.take();
            self.last_cached_idx = tab.last_cached_idx;
        }
    }

    pub fn switch_tab(&mut self, new_idx: usize) {
        if new_idx >= self.tabs.len() || new_idx == self.active_tab_index {
            return;
        }
        self.commit_inline_text();
        self.drag_start = None;
        self.drag_current = None;
        self.freehand_points.clear();

        self.save_active_tab_state();
        self.active_tab_index = new_idx;
        self.load_active_tab_state();
    }

    pub fn close_tab(&mut self, idx: usize, ctx: &egui::Context) {
        if idx >= self.tabs.len() {
            return;
        }
        self.commit_inline_text();
        self.drag_start = None;
        self.drag_current = None;
        self.freehand_points.clear();

        if idx == self.active_tab_index {
            self.tabs.remove(idx);
            if self.tabs.is_empty() {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                return;
            }
            self.active_tab_index = self.active_tab_index.min(self.tabs.len() - 1);
            self.load_active_tab_state();
        } else {
            self.tabs.remove(idx);
            if idx < self.active_tab_index {
                self.active_tab_index -= 1;
            }
        }
    }

    pub fn add_new_tab(&mut self, image: RgbaImage, mode: crate::capture::CaptureMode, timestamp_str: String) {
        let title = format!("📷 {}", timestamp_str);
        self.add_new_tab_with_title(image, mode, timestamp_str, title);
    }

    pub fn add_new_tab_with_title(
        &mut self,
        image: RgbaImage,
        mode: crate::capture::CaptureMode,
        timestamp_str: String,
        title: String,
    ) {
        self.commit_inline_text();
        self.drag_start = None;
        self.drag_current = None;
        self.freehand_points.clear();

        if self.tabs.len() == 1 && self.base_image.width() == 0 && self.base_image.height() == 0 {
            self.base_image = image;
            self.texture = None;
            self.scene.clear();
            self.undo_stack.clear();
            self.redo_stack.clear();
            self.selected_item_index = None;
            self.crop_selection = None;
            self.perspective_corners = None;
            self.auto_fit = true;
            if let Some(tab) = self.tabs.get_mut(0) {
                tab.title = title;
                tab.timestamp_str = timestamp_str.clone();
                tab.mode = mode;
            }
            self.set_status(format!("Imagem carregada ({timestamp_str})"));
            return;
        }

        self.save_active_tab_state();

        let tab_id = self.next_tab_id;
        self.next_tab_id += 1;
        let mut new_tab = EditorTab::new(tab_id, image, mode, timestamp_str.clone(), None, 0);
        new_tab.title = title;

        self.tabs.push(new_tab);
        self.active_tab_index = self.tabs.len() - 1;
        self.load_active_tab_state();

        self.set_status(format!("📸 Nova captura adicionada ({timestamp_str})"));
    }

    pub fn fit_to_viewport(&mut self, viewport_size: Vec2) {
        let img_w = self.base_image.width() as f32;
        let img_h = self.base_image.height() as f32;
        if img_w <= 0.0 || img_h <= 0.0 || viewport_size.x <= 0.0 || viewport_size.y <= 0.0 {
            return;
        }
        let fit_scale = (viewport_size.x / img_w).min(viewport_size.y / img_h).min(1.0);
        self.zoom_scale = fit_scale;
        self.pan_offset = Vec2::new(
            (viewport_size.x - img_w * fit_scale) * 0.5,
            (viewport_size.y - img_h * fit_scale) * 0.5,
        );
        self.auto_fit = true;
    }

    pub fn set_zoom_100(&mut self, viewport_rect: Rect) {
        let img_w = self.base_image.width() as f32;
        let img_h = self.base_image.height() as f32;
        self.zoom_scale = 1.0;
        self.pan_offset = Vec2::new(
            (viewport_rect.width() - img_w) * 0.5,
            (viewport_rect.height() - img_h) * 0.5,
        );
        self.auto_fit = false;
    }

    pub fn zoom_by(&mut self, factor: f32, focal_screen_pos: Pos2, viewport_origin: Pos2) {
        let img_w = self.base_image.width() as f32;
        let img_h = self.base_image.height() as f32;
        if img_w <= 0.0 || img_h <= 0.0 {
            return;
        }
        let old_scale = self.zoom_scale;
        let new_scale = (old_scale * factor).clamp(0.1, 20.0);
        if (new_scale - old_scale).abs() < 0.0001 {
            return;
        }

        let img_x = (focal_screen_pos.x - viewport_origin.x - self.pan_offset.x) / old_scale;
        let img_y = (focal_screen_pos.y - viewport_origin.y - self.pan_offset.y) / old_scale;
        self.zoom_scale = new_scale;
        self.pan_offset = Vec2::new(
            focal_screen_pos.x - viewport_origin.x - img_x * new_scale,
            focal_screen_pos.y - viewport_origin.y - img_y * new_scale,
        );
        self.auto_fit = false;
    }

    pub fn clamp_pan(&mut self, viewport_size: Vec2) {
        let img_w = self.base_image.width() as f32;
        let img_h = self.base_image.height() as f32;
        let img_screen_w = img_w * self.zoom_scale;
        let img_screen_h = img_h * self.zoom_scale;
        let margin_x = 100.0_f32.min(img_screen_w * 0.5).min(viewport_size.x * 0.5);
        let margin_y = 100.0_f32.min(img_screen_h * 0.5).min(viewport_size.y * 0.5);

        let min_pan_x = margin_x - img_screen_w;
        let max_pan_x = viewport_size.x - margin_x;
        let min_pan_y = margin_y - img_screen_h;
        let max_pan_y = viewport_size.y - margin_y;

        if min_pan_x <= max_pan_x {
            self.pan_offset.x = self.pan_offset.x.clamp(min_pan_x, max_pan_x);
        }
        if min_pan_y <= max_pan_y {
            self.pan_offset.y = self.pan_offset.y.clamp(min_pan_y, max_pan_y);
        }
    }

    fn set_status(&mut self, msg: impl Into<String>) {
        self.status_message = Some((msg.into(), std::time::Instant::now()));
    }

    fn color32(&self) -> Color32 {
        Color32::from_rgba_unmultiplied(
            self.current_color[0],
            self.current_color[1],
            self.current_color[2],
            self.current_color[3],
        )
    }

    fn save_snapshot_for_undo(&mut self) {
        self.undo_stack.push(EditorStateSnapshot {
            base_image: self.base_image.clone(),
            items: self.scene.items.clone(),
            next_badge_number: self.scene.next_badge_number,
            selected_item_index: self.selected_item_index,
        });
        self.redo_stack.clear();
    }

    fn undo(&mut self) {
        if let Some(prev) = self.undo_stack.pop() {
            self.redo_stack.push(EditorStateSnapshot {
                base_image: self.base_image.clone(),
                items: self.scene.items.clone(),
                next_badge_number: self.scene.next_badge_number,
                selected_item_index: self.selected_item_index,
            });
            self.base_image = prev.base_image;
            self.scene.items = prev.items;
            self.scene.next_badge_number = prev.next_badge_number;
            self.selected_item_index = prev.selected_item_index;
            self.texture = None;
            self.set_status("Desfeito");
        }
    }

    fn redo(&mut self) {
        if let Some(next) = self.redo_stack.pop() {
            self.undo_stack.push(EditorStateSnapshot {
                base_image: self.base_image.clone(),
                items: self.scene.items.clone(),
                next_badge_number: self.scene.next_badge_number,
                selected_item_index: self.selected_item_index,
            });
            self.base_image = next.base_image;
            self.scene.items = next.items;
            self.scene.next_badge_number = next.next_badge_number;
            self.selected_item_index = next.selected_item_index;
            self.texture = None;
            self.set_status("Refeito");
        }
    }

    fn commit_inline_text(&mut self) {
        if let Some(inline) = self.active_inline_text.take() {
            let trimmed = inline.text.trim();
            if !trimmed.is_empty() {
                self.save_snapshot_for_undo();
                self.scene.push_item(AnnotationItem::Text {
                    pos: inline.pos,
                    text: trimmed.to_string(),
                    color: self.current_color,
                    font_size: (self.stroke_width * 6.0).max(24.0),
                    family: self.selected_font_family,
                    bg_style: self.selected_text_bg,
                });
                self.selected_item_index = Some(self.scene.items.len() - 1);
                self.current_tool = ToolMode::Select;
                self.set_status("Texto inserido (modo Seleção ativo)");
            }
        }
    }

    pub fn finish_current_shape(&mut self, start: Pos2, mut end: Pos2, image_rect: Rect, is_ctrl_constrained: bool) -> bool {
        let to_image_coords = |p: Pos2| -> [f32; 2] {
            let x = (p.x - image_rect.min.x).clamp(0.0, image_rect.width());
            let y = (p.y - image_rect.min.y).clamp(0.0, image_rect.height());
            [x, y]
        };

        if is_ctrl_constrained && matches!(self.current_tool, ToolMode::Rectangle | ToolMode::Polygon | ToolMode::Ellipse | ToolMode::Crop) {
            let dx = end.x - start.x;
            let dy = end.y - start.y;
            let size = dx.abs().max(dy.abs());
            end = Pos2::new(start.x + dx.signum() * size, start.y + dy.signum() * size);
        }

        let p1 = to_image_coords(start);
        let p2 = to_image_coords(end);

        match self.current_tool {
            ToolMode::Arrow => {
                if (start - end).length() > 5.0 {
                    self.save_snapshot_for_undo();
                    self.scene.push_item(AnnotationItem::Arrow {
                        start: p1,
                        end: p2,
                        color: self.current_color,
                        width: self.stroke_width,
                    });
                    self.selected_item_index = Some(self.scene.items.len() - 1);
                    self.current_tool = ToolMode::Select;
                    self.set_status("Seta inserida (modo Seleção ativo)");
                }
            }
            ToolMode::Rectangle | ToolMode::Polygon => {
                let min = [p1[0].min(p2[0]), p1[1].min(p2[1])];
                let max = [p1[0].max(p2[0]), p1[1].max(p2[1])];
                if (max[0] - min[0]) > 4.0 && (max[1] - min[1]) > 4.0 {
                    self.save_snapshot_for_undo();
                    if self.polygon_sides == 4 {
                        self.scene.push_item(AnnotationItem::Rectangle {
                            min,
                            max,
                            color: self.current_color,
                            width: self.stroke_width,
                            fill: None,
                        });
                        self.set_status("Retângulo inserido (modo Seleção ativo)");
                    } else {
                        let cx = (min[0] + max[0]) / 2.0;
                        let cy = (min[1] + max[1]) / 2.0;
                        let mut rx = (max[0] - min[0]) / 2.0;
                        let mut ry = (max[1] - min[1]) / 2.0;
                        if is_ctrl_constrained {
                            let r = rx.min(ry).max(1.0);
                            rx = r;
                            ry = r;
                        }
                        let sides = self.polygon_sides.clamp(3, 16);
                        let pts = (0..sides)
                            .map(|i| {
                                let theta = -std::f32::consts::FRAC_PI_2
                                    + (i as f32 / sides as f32) * std::f32::consts::TAU;
                                [cx + rx * theta.cos(), cy + ry * theta.sin()]
                            })
                            .collect();
                        self.scene.push_item(AnnotationItem::Polygon {
                            points: pts,
                            sides,
                            color: self.current_color,
                            width: self.stroke_width,
                            fill: None,
                        });
                        self.set_status(format!("Polígono de {} lados inserido (modo Seleção ativo)", sides));
                    }
                    self.selected_item_index = Some(self.scene.items.len() - 1);
                    self.current_tool = ToolMode::Select;
                }
            }
            ToolMode::Bezier => {
                if (start - end).length() > 5.0 {
                    self.save_snapshot_for_undo();
                    let mid = [(p1[0] + p2[0]) / 2.0, (p1[1] + p2[1]) / 2.0];
                    let dx = p2[0] - p1[0];
                    let dy = p2[1] - p1[1];
                    let ctrl = [mid[0] - dy * 0.25, mid[1] + dx * 0.25];
                    self.scene.push_item(AnnotationItem::Bezier {
                        start: p1,
                        control: ctrl,
                        end: p2,
                        color: self.current_color,
                        width: self.stroke_width,
                        is_arrow: self.bezier_is_arrow,
                    });
                    self.selected_item_index = Some(self.scene.items.len() - 1);
                    self.current_tool = ToolMode::Select;
                    self.set_status("Curva Bézier inserida (modo Seleção ativo)");
                }
            }
            ToolMode::Ellipse => {
                let min = [p1[0].min(p2[0]), p1[1].min(p2[1])];
                let max = [p1[0].max(p2[0]), p1[1].max(p2[1])];
                if (max[0] - min[0]) > 4.0 && (max[1] - min[1]) > 4.0 {
                    self.save_snapshot_for_undo();
                    self.scene.push_item(AnnotationItem::Ellipse {
                        min,
                        max,
                        color: self.current_color,
                        width: self.stroke_width,
                        fill: None,
                    });
                    self.selected_item_index = Some(self.scene.items.len() - 1);
                    self.current_tool = ToolMode::Select;
                    self.set_status("Elipse inserida (modo Seleção ativo)");
                }
            }
            ToolMode::Highlight => {
                let min = [p1[0].min(p2[0]), p1[1].min(p2[1])];
                let max = [p1[0].max(p2[0]), p1[1].max(p2[1])];
                if (max[0] - min[0]) > 4.0 && (max[1] - min[1]) > 4.0 {
                    self.save_snapshot_for_undo();
                    self.scene.push_item(AnnotationItem::Highlight {
                        min,
                        max,
                        color: self.current_color,
                    });
                    self.selected_item_index = Some(self.scene.items.len() - 1);
                    self.current_tool = ToolMode::Select;
                    self.set_status("Grifo retangular inserido (modo Seleção ativo)");
                }
            }
            ToolMode::Blur => {
                let min = [p1[0].min(p2[0]), p1[1].min(p2[1])];
                let max = [p1[0].max(p2[0]), p1[1].max(p2[1])];
                if (max[0] - min[0]) > 2.0 && (max[1] - min[1]) > 2.0 {
                    self.save_snapshot_for_undo();
                    apply_obfuscation(
                        &mut self.base_image,
                        min,
                        max,
                        ObfuscateKind::Blur,
                        (self.stroke_width * 3.0) as u32,
                    );
                    self.texture = None;
                    self.set_status("Blur aplicado");
                }
            }
            ToolMode::Pixelate => {
                let min = [p1[0].min(p2[0]), p1[1].min(p2[1])];
                let max = [p1[0].max(p2[0]), p1[1].max(p2[1])];
                if (max[0] - min[0]) > 2.0 && (max[1] - min[1]) > 2.0 {
                    self.save_snapshot_for_undo();
                    apply_obfuscation(
                        &mut self.base_image,
                        min,
                        max,
                        ObfuscateKind::Pixelate,
                        (self.stroke_width * 3.0) as u32,
                    );
                    self.texture = None;
                    self.set_status("Pixelização aplicada");
                }
            }
            ToolMode::Crop => {
                let min_x = p1[0].min(p2[0]).max(0.0);
                let min_y = p1[1].min(p2[1]).max(0.0);
                let max_x = p1[0].max(p2[0]).min(self.base_image.width() as f32);
                let max_y = p1[1].max(p2[1]).min(self.base_image.height() as f32);

                if (max_x - min_x) > 8.0 && (max_y - min_y) > 8.0 {
                    self.crop_selection = Some(Rect::from_min_max(Pos2::new(min_x, min_y), Pos2::new(max_x, max_y)));
                    self.set_status("Trecho selecionado. Ajuste ou escolha Recortar / Copiar Trecho.");
                }
            }
            _ => {}
        }
        false
    }

    fn apply_crop(&mut self) -> bool {
        if let Some(crop_rect) = self.crop_selection.take() {
            let min_x = (crop_rect.min.x.max(0.0) as u32).min(self.base_image.width());
            let min_y = (crop_rect.min.y.max(0.0) as u32).min(self.base_image.height());
            let max_x = (crop_rect.max.x.max(0.0) as u32).min(self.base_image.width());
            let max_y = (crop_rect.max.y.max(0.0) as u32).min(self.base_image.height());

            if max_x > min_x + 8 && max_y > min_y + 8 {
                self.save_snapshot_for_undo();
                let cropped = image::imageops::crop_imm(
                    &self.base_image,
                    min_x,
                    min_y,
                    max_x - min_x,
                    max_y - min_y,
                )
                .to_image();
                self.base_image = cropped;
                self.texture = None;
                self.selected_item_index = None;
                self.current_tool = ToolMode::Select;
                self.auto_fit = true;
                self.set_status("Imagem recortada com sucesso");
                return true;
            }
        }
        false
    }

    fn rotate_90(&mut self, clockwise: bool) {
        if self.base_image.width() == 0 || self.base_image.height() == 0 {
            return;
        }
        self.commit_inline_text();
        self.save_snapshot_for_undo();

        let (old_w, old_h) = (
            self.base_image.width() as f32,
            self.base_image.height() as f32,
        );
        if clockwise {
            self.base_image = image::imageops::rotate90(&self.base_image);
            self.scene.rotate_90_cw(old_w, old_h);
        } else {
            self.base_image = image::imageops::rotate270(&self.base_image);
            self.scene.rotate_90_ccw(old_w, old_h);
        }

        if let Some(rect) = self.crop_selection.take() {
            let map = |x: f32, y: f32| -> [f32; 2] {
                if clockwise {
                    [old_h - y, x]
                } else {
                    [y, old_w - x]
                }
            };
            let p1 = map(rect.min.x, rect.min.y);
            let p2 = map(rect.max.x, rect.max.y);
            self.crop_selection = Some(Rect::from_min_max(
                Pos2::new(p1[0].min(p2[0]), p1[1].min(p2[1])),
                Pos2::new(p1[0].max(p2[0]), p1[1].max(p2[1])),
            ));
        }

        if let Some(ref mut corners) = self.perspective_corners {
            for pt in corners.iter_mut() {
                *pt = if clockwise {
                    [old_h - pt[1], pt[0]]
                } else {
                    [pt[1], old_w - pt[0]]
                };
            }
        }

        self.texture = None;
        self.auto_fit = true;
        self.set_status(if clockwise {
            "Imagem girada 90° para a direita"
        } else {
            "Imagem girada 90° para a esquerda"
        });
    }

    pub fn rotate_90_cw(&mut self) {
        self.rotate_90(true);
    }

    pub fn rotate_90_ccw(&mut self) {
        self.rotate_90(false);
    }

    fn flip_image(&mut self, horizontal: bool) {
        if self.base_image.width() == 0 || self.base_image.height() == 0 {
            return;
        }
        self.commit_inline_text();
        self.save_snapshot_for_undo();

        let (w, h) = (
            self.base_image.width() as f32,
            self.base_image.height() as f32,
        );
        if horizontal {
            self.base_image = image::imageops::flip_horizontal(&self.base_image);
            self.scene.flip_horizontal(w);
        } else {
            self.base_image = image::imageops::flip_vertical(&self.base_image);
            self.scene.flip_vertical(h);
        }

        if let Some(rect) = self.crop_selection.take() {
            let map = |x: f32, y: f32| -> [f32; 2] {
                if horizontal { [w - x, y] } else { [x, h - y] }
            };
            let p1 = map(rect.min.x, rect.min.y);
            let p2 = map(rect.max.x, rect.max.y);
            self.crop_selection = Some(Rect::from_min_max(
                Pos2::new(p1[0].min(p2[0]), p1[1].min(p2[1])),
                Pos2::new(p1[0].max(p2[0]), p1[1].max(p2[1])),
            ));
        }

        if let Some(ref mut corners) = self.perspective_corners {
            for pt in corners.iter_mut() {
                if horizontal {
                    pt[0] = w - pt[0];
                } else {
                    pt[1] = h - pt[1];
                }
            }
        }

        self.texture = None;
        self.set_status(if horizontal {
            "Imagem espelhada horizontalmente"
        } else {
            "Imagem espelhada verticalmente"
        });
    }

    pub fn flip_horizontal(&mut self) {
        self.flip_image(true);
    }

    pub fn flip_vertical(&mut self) {
        self.flip_image(false);
    }

    pub fn init_perspective_corners(&mut self) {
        let w = self.base_image.width() as f32;
        let h = self.base_image.height() as f32;
        if w <= 16.0 || h <= 16.0 {
            return;
        }
        let mx = (w * 0.12).clamp(8.0, w * 0.25);
        let my = (h * 0.12).clamp(8.0, h * 0.25);
        self.perspective_corners = Some([
            [mx, my],
            [w - mx, my],
            [w - mx, h - my],
            [mx, h - my],
        ]);
        self.set_status("Arraste os 4 cantos sobre o trapézio/documento e clique em ✔ Retificar");
    }

    pub fn apply_perspective_crop(&mut self) -> bool {
        if let Some(corners) = self.perspective_corners.take() {
            self.commit_inline_text();
            let composed = self.export_current_raster();
            if let Some(warped) = crate::rasterize::warp_perspective_quad(&composed, corners) {
                self.save_snapshot_for_undo();
                self.base_image = warped;
                self.scene.clear();
                self.texture = None;
                self.selected_item_index = None;
                self.crop_selection = None;
                self.current_tool = ToolMode::Select;
                self.auto_fit = true;
                self.set_status("Perspectiva retificada para retângulo com sucesso");
                return true;
            } else {
                self.perspective_corners = Some(corners);
                self.set_status("Seleção muito pequena ou inválida para retificação");
            }
        }
        false
    }

    fn commit_freeform_polygon(&mut self) {
        if self.polygon_freeform_points.len() >= 3 {
            self.save_snapshot_for_undo();
            let pts = std::mem::take(&mut self.polygon_freeform_points);
            let sides = pts.len() as u32;
            self.scene.push_item(AnnotationItem::Polygon {
                points: pts,
                sides,
                color: self.current_color,
                width: self.stroke_width,
                fill: None,
            });
            self.selected_item_index = Some(self.scene.items.len() - 1);
            self.current_tool = ToolMode::Select;
            self.set_status(format!("Polígono de {} vértices adicionado (modo Seleção ativo)", sides));
        } else {
            self.polygon_freeform_points.clear();
        }
    }

    fn copy_crop_selection(&mut self) {
        if let Some(crop_rect) = self.crop_selection {
            let min_x = (crop_rect.min.x.max(0.0) as u32).min(self.base_image.width());
            let min_y = (crop_rect.min.y.max(0.0) as u32).min(self.base_image.height());
            let max_x = (crop_rect.max.x.max(0.0) as u32).min(self.base_image.width());
            let max_y = (crop_rect.max.y.max(0.0) as u32).min(self.base_image.height());

            if max_x > min_x + 4 && max_y > min_y + 4 {
                let full_rendered = self.export_current_raster();
                let sub_img = image::imageops::crop_imm(
                    &full_rendered,
                    min_x,
                    min_y,
                    max_x - min_x,
                    max_y - min_y,
                )
                .to_image();
                if let Err(e) = Exporter::copy_to_clipboard(&sub_img) {
                    self.set_status(format!("Erro ao copiar trecho: {e}"));
                } else {
                    self.set_status("Trecho copiado para a área de transferência!");
                }
            }
        }
    }

    fn open_image_from_path(&mut self, path: &std::path::Path) {
        match crate::capture::CaptureBackend::load_image_from_path(path) {
            Ok(loaded) => {
                let filename = path.file_name().unwrap_or_default().to_string_lossy().to_string();
                let now_str = chrono::Local::now().format("%H:%M:%S").to_string();
                let title = if filename.chars().count() > 14 {
                    let prefix: String = filename.chars().take(11).collect();
                    format!("{prefix}...")
                } else {
                    filename.clone()
                };
                self.add_new_tab_with_title(
                    loaded,
                    crate::capture::CaptureMode::Fullscreen,
                    now_str,
                    format!("📂 {title}"),
                );
                self.set_status(format!("Imagem carregada: {filename}"));
            }
            Err(_) => {
                self.set_status("Falha ao abrir imagem selecionada.");
            }
        }
    }

    fn open_image_dialog(&mut self) {
        let selected: Option<std::path::PathBuf> = {
            #[cfg(target_os = "windows")]
            {
                use std::os::windows::process::CommandExt;
                let script = "Add-Type -AssemblyName System.Windows.Forms; $d = New-Object System.Windows.Forms.OpenFileDialog; $d.Title = 'Abrir Imagem para Edição'; $d.Filter = 'Imagens (*.png;*.jpg;*.jpeg;*.webp;*.bmp;*.gif)|*.png;*.jpg;*.jpeg;*.webp;*.bmp;*.gif|Todos (*.*)|*.*'; if ($d.ShowDialog() -eq 'OK') { Write-Output $d.FileName }";
                std::process::Command::new("powershell")
                    .args(["-NoProfile", "-STA", "-Command", script])
                    .creation_flags(0x08000000)
                    .output()
                    .ok()
                    .filter(|o| o.status.success())
                    .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                    .filter(|s| !s.is_empty())
                    .map(std::path::PathBuf::from)
            }
            #[cfg(not(target_os = "windows"))]
            {
                let zenity = std::process::Command::new("zenity")
                    .arg("--file-selection")
                    .arg("--title=Abrir Imagem para Edição")
                    .arg("--file-filter=Imagens (*.png *.jpg *.jpeg *.webp *.bmp *.gif) | *.png *.jpg *.jpeg *.webp *.bmp *.gif *.PNG *.JPG *.JPEG *.WEBP *.BMP *.GIF")
                    .output()
                    .ok()
                    .filter(|o| o.status.success())
                    .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                    .filter(|s| !s.is_empty());

                zenity
                    .or_else(|| {
                        std::process::Command::new("kdialog")
                            .args(["--getopenfilename", ".", "*.png *.jpg *.jpeg *.webp *.bmp *.gif|Imagens"])
                            .output()
                            .ok()
                            .filter(|o| o.status.success())
                            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                            .filter(|s| !s.is_empty())
                    })
                    .map(std::path::PathBuf::from)
            }
        };

        if let Some(path) = selected {
            self.open_image_from_path(&path);
        }
    }

    pub fn set_toolbar_position(&mut self, pos: crate::config::ToolbarPosition) {
        self.toolbar_position = pos;
        let mut cfg = crate::config::AppConfig::load();
        cfg.toolbar_position = pos;
        let _ = cfg.save();
    }

    pub fn toggle_toolbar_expanded(&mut self) {
        self.toolbar_expanded = !self.toolbar_expanded;
        let mut cfg = crate::config::AppConfig::load();
        cfg.toolbar_expanded = self.toolbar_expanded;
        let _ = cfg.save();
    }

    fn render_tools_content(&mut self, ui: &mut egui::Ui, is_vertical: bool) {
        let tools: &[(ToolMode, &str, &str, &str)] = &[
            (ToolMode::Select, "↖", "Seleção (V)", "Selecionar e transformar objetos (V)"),
            (ToolMode::Pan, "✋", "Mão / Pan (H)", "Mover visão do canvas (H ou Segure Espaço)"),
            (ToolMode::Freehand, "✏", "Caneta", "Desenhar livremente"),
            (ToolMode::FreehandHighlighter, "🖊", "Grifador Livre", "Marca-texto livre translúcido"),
            (ToolMode::Bezier, "➰", "Curva Bézier", "Linha ou seta curva com ponto de controle"),
            (ToolMode::Arrow, "↗", "Seta", "Desenhar seta reta indicadora"),
            (ToolMode::Polygon, "⬡", "Polígono", "Polígono regular de N lados ou vértices livres"),
            (ToolMode::Ellipse, "◯", "Elipse", "Desenhar elipse ou círculo (segure Ctrl)"),
            (ToolMode::Highlight, "▭", "Grifo Box", "Destacar área com grifo retangular"),
            (ToolMode::Text, "T", "Texto", "Inserir texto personalizável"),
            (ToolMode::StepBadge, "①", "Passo", "Estampar números de passos ordenados"),
            (ToolMode::Blur, "░", "Desfoque", "Ofuscar área sensível com desfoque"),
            (ToolMode::Pixelate, "▦", "Pixelizar", "Ofuscar área sensível com mosaico de pixels"),
            (ToolMode::Smudge, "≋", "Smudge", "Esfregar e distorcer cores da imagem"),
            (ToolMode::ColorErase, "🧹", "Apagar Cor", "Apagar cor de fundo semelhante por tolerância"),
            (ToolMode::Crop, "⯏", "Trecho / Corte", "Selecionar trecho para recorte ou cópia"),
            (ToolMode::PerspectiveCrop, "📐", "Retificar", "Selecionar 4 cantos (trapézio) e retificar em retângulo"),
        ];

        let next_badge = self.scene.next_badge_number;

        let render_buttons = |ui: &mut egui::Ui, self_app: &mut Self| {
            for &(mode, icon, label, tooltip) in tools {
                let is_selected = self_app.current_tool == mode;
                let btn_text = if is_vertical && self_app.toolbar_expanded {
                    if mode == ToolMode::StepBadge {
                        format!("{} Passo ({})", icon, next_badge)
                    } else {
                        format!("{} {}", icon, label)
                    }
                } else if !is_vertical && self_app.toolbar_expanded {
                    if mode == ToolMode::StepBadge {
                        format!("{} Passo ({})", icon, next_badge)
                    } else {
                        format!("{} {}", icon, label)
                    }
                } else if mode == ToolMode::StepBadge {
                    format!("①{}", next_badge)
                } else {
                    icon.to_string()
                };

                let btn = if is_vertical && !self_app.toolbar_expanded {
                    egui::Button::new(egui::RichText::new(&btn_text).size(14.0))
                        .min_size(Vec2::new(34.0, 32.0))
                        .rounding(Rounding::same(6.0))
                } else if is_vertical {
                    egui::Button::new(egui::RichText::new(&btn_text).size(13.0))
                        .min_size(Vec2::new(140.0, 30.0))
                        .rounding(Rounding::same(6.0))
                } else if !self_app.toolbar_expanded {
                    egui::Button::new(egui::RichText::new(&btn_text).size(13.5))
                        .min_size(Vec2::new(32.0, 28.0))
                        .rounding(Rounding::same(6.0))
                } else {
                    egui::Button::new(egui::RichText::new(&btn_text).size(12.5))
                        .rounding(Rounding::same(6.0))
                };

                let resp = if is_selected {
                    let active_bg = match self_app.theme_mode {
                        AdwaitaThemeMode::Dark => Color32::from_rgb(53, 132, 228),
                        AdwaitaThemeMode::Light => Color32::from_rgb(53, 132, 228),
                    };
                    ui.add(btn.fill(active_bg))
                } else {
                    ui.add(btn)
                };

                if resp.on_hover_text(tooltip).clicked() {
                    self_app.commit_inline_text();
                    self_app.current_tool = mode;
                    if mode == ToolMode::PerspectiveCrop && self_app.perspective_corners.is_none() {
                        self_app.init_perspective_corners();
                    }
                }
            }
        };

        if is_vertical {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(0.0, 4.0);
                render_buttons(ui, self);
            });
        } else {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);
                render_buttons(ui, self);
            });
        }
    }

    fn render_properties_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(6.0, 4.0);

            // 1. Color Palette Pills
            let palette: [[u8; 4]; 7] = [
                [224, 27, 36, 255],   // Adwaita Red
                [255, 120, 0, 255],   // Adwaita Orange
                [246, 211, 45, 255],  // Adwaita Yellow
                [46, 194, 126, 255],  // Adwaita Green
                [53, 132, 228, 255],  // Adwaita Blue
                [255, 255, 255, 255], // White
                [20, 20, 20, 255],    // Black
            ];

            ui.group(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(4.0, 0.0);
                for color in palette {
                    let c32 = Color32::from_rgba_unmultiplied(color[0], color[1], color[2], color[3]);
                    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(16.0), egui::Sense::click());
                    ui.painter().rect_filled(rect, Rounding::same(8.0), c32);
                    if self.current_color == color {
                        ui.painter().rect_stroke(rect, Rounding::same(8.0), Stroke::new(2.0_f32, Color32::WHITE));
                    }
                    if resp.clicked() {
                        self.current_color = color;
                        if let Some(idx) = self.selected_item_index {
                            if let Some(item) = self.scene.items.get_mut(idx) {
                                item.set_color(color);
                            }
                        }
                    }
                }
            });

            // 2. Stroke Width Slider
            ui.group(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(4.0, 0.0);
                ui.label("Traço:");
                let prev_width = self.stroke_width;
                ui.add(egui::Slider::new(&mut self.stroke_width, 1.0..=20.0).show_value(false));
                ui.label(format!("{:.0}px", self.stroke_width));
                if (prev_width - self.stroke_width).abs() > 0.05 {
                    if let Some(idx) = self.selected_item_index {
                        if let Some(item) = self.scene.items.get_mut(idx) {
                            item.set_width(self.stroke_width);
                        }
                    }
                }
            });

            // 3. Contextual Tool Settings
            match self.current_tool {
                ToolMode::Freehand | ToolMode::FreehandHighlighter => {
                    ui.separator();
                    ui.group(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(4.0, 0.0);
                        let smooth_txt = if self.freehand_smoothing { "✨ Suavizado" } else { "✏ Bruto (Raw)" };
                        if ui.button(smooth_txt).on_hover_text("Alternar entre traço bruto e curvas suavizadas").clicked() {
                            self.freehand_smoothing = !self.freehand_smoothing;
                        }
                        if self.freehand_smoothing {
                            ui.label("Intensidade:");
                            ui.add(egui::Slider::new(&mut self.freehand_smooth_intensity, 1..=5));
                        }
                    });
                }
                ToolMode::Polygon => {
                    ui.separator();
                    ui.group(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(4.0, 0.0);
                        let mode_txt = if self.polygon_is_freeform { "✏ Vértices Livres" } else { "⬡ Regular" };
                        if ui.button(mode_txt).on_hover_text("Alternar entre regular (N lados) e livre (clique ponto-a-ponto)").clicked() {
                            self.polygon_is_freeform = !self.polygon_is_freeform;
                            self.polygon_freeform_points.clear();
                        }
                        if !self.polygon_is_freeform {
                            ui.label("Lados:");
                            for s in [3, 4, 5, 6, 8] {
                                let lbl = match s {
                                    3 => "3 (▲)",
                                    4 => "4 (▢)",
                                    5 => "5 (⬠)",
                                    6 => "6 (⬡)",
                                    8 => "8 (🛑)",
                                    _ => "",
                                };
                                if ui.selectable_label(self.polygon_sides == s, lbl).clicked() {
                                    self.polygon_sides = s;
                                }
                            }
                            ui.add(egui::DragValue::new(&mut self.polygon_sides).range(3..=16));
                        } else if !self.polygon_freeform_points.is_empty() {
                            ui.label(format!("Vértices: {}", self.polygon_freeform_points.len()));
                            if ui.button("✔ Fechar").clicked() {
                                self.commit_freeform_polygon();
                            }
                            if ui.small_button("✕").clicked() {
                                self.polygon_freeform_points.clear();
                            }
                        }
                    });
                }
                ToolMode::Bezier => {
                    ui.separator();
                    ui.group(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(4.0, 0.0);
                        let kind_txt = if self.bezier_is_arrow { "↗ Seta Curva" } else { "➰ Linha Curva" };
                        if ui.button(kind_txt).on_hover_text("Alternar entre curva simples e seta curva").clicked() {
                            self.bezier_is_arrow = !self.bezier_is_arrow;
                        }
                    });
                }
                ToolMode::ColorErase => {
                    ui.separator();
                    ui.group(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(4.0, 0.0);
                        ui.label("Tolerância:");
                        ui.add(egui::Slider::new(&mut self.color_erase_tolerance, 1.0..=60.0).suffix("%"));
                        ui.label("Clique no pixel que deseja apagar");
                    });
                }
                _ => {}
            }

            // Text options when Text tool or a Text item is active
            let is_text_focused = self.current_tool == ToolMode::Text
                || self.selected_item_index.and_then(|idx| self.scene.items.get(idx)).map_or(false, |it| matches!(it, AnnotationItem::Text { .. }));

            if is_text_focused {
                ui.separator();
                ui.group(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(4.0, 0.0);
                    ui.label("Fonte:");
                    if ui.selectable_label(self.selected_font_family == FontFamily::Sans, "Sans").clicked() {
                        self.selected_font_family = FontFamily::Sans;
                        if let Some(idx) = self.selected_item_index {
                            if let Some(AnnotationItem::Text { family, .. }) = self.scene.items.get_mut(idx) {
                                *family = FontFamily::Sans;
                            }
                        }
                    }
                    if ui.selectable_label(self.selected_font_family == FontFamily::Monospace, "Mono").clicked() {
                        self.selected_font_family = FontFamily::Monospace;
                        if let Some(idx) = self.selected_item_index {
                            if let Some(AnnotationItem::Text { family, .. }) = self.scene.items.get_mut(idx) {
                                *family = FontFamily::Monospace;
                            }
                        }
                    }
                    if ui.selectable_label(self.selected_font_family == FontFamily::Serif, "Serif").clicked() {
                        self.selected_font_family = FontFamily::Serif;
                        if let Some(idx) = self.selected_item_index {
                            if let Some(AnnotationItem::Text { family, .. }) = self.scene.items.get_mut(idx) {
                                *family = FontFamily::Serif;
                            }
                        }
                    }

                    ui.separator();
                    ui.label("Fundo:");
                    if ui.selectable_label(self.selected_text_bg == TextBackground::Halo, "Halo").clicked() {
                        self.selected_text_bg = TextBackground::Halo;
                        if let Some(idx) = self.selected_item_index {
                            if let Some(AnnotationItem::Text { bg_style, .. }) = self.scene.items.get_mut(idx) {
                                *bg_style = TextBackground::Halo;
                            }
                        }
                    }
                    if ui.selectable_label(self.selected_text_bg == TextBackground::FilledTag, "Tag").clicked() {
                        self.selected_text_bg = TextBackground::FilledTag;
                        if let Some(idx) = self.selected_item_index {
                            if let Some(AnnotationItem::Text { bg_style, .. }) = self.scene.items.get_mut(idx) {
                                *bg_style = TextBackground::FilledTag;
                            }
                        }
                    }
                });
            }

            // Contextual Crop Options
            if let Some(crop_rect) = self.crop_selection {
                ui.separator();
                ui.group(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(4.0, 0.0);
                    let cw = (crop_rect.width()) as u32;
                    let ch = (crop_rect.height()) as u32;
                    ui.label(format!("Trecho: {}x{}px", cw, ch));

                    if ui.button("✂ Cortar Imagem").on_hover_text("Recortar a imagem inteira para o trecho selecionado").clicked() {
                        self.apply_crop();
                    }
                    if ui.button("📋 Copiar Trecho").on_hover_text("Copiar apenas este trecho para a área de transferência").clicked() {
                        self.copy_crop_selection();
                    }
                    if ui.small_button("✕").on_hover_text("Cancelar seleção de trecho").clicked() {
                        self.crop_selection = None;
                    }
                });
            }

            // Contextual Perspective Rectification Options
            if self.current_tool == ToolMode::PerspectiveCrop || self.perspective_corners.is_some() {
                ui.separator();
                ui.group(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(4.0, 0.0);
                    ui.label("📐 Retificar (4 cantos):");
                    if self.perspective_corners.is_none() {
                        if ui.button("Iniciar Cantos").clicked() {
                            self.init_perspective_corners();
                        }
                    } else {
                        if ui.button("✔ Retificar").on_hover_text("Corrigir perspectiva do trapézio para retângulo (Enter)").clicked() {
                            self.apply_perspective_crop();
                        }
                        if ui.button("↺ Resetar").on_hover_text("Reposicionar os 4 cantos").clicked() {
                            self.init_perspective_corners();
                        }
                        if ui.small_button("✕").on_hover_text("Cancelar retificação (Esc)").clicked() {
                            self.perspective_corners = None;
                            if self.current_tool == ToolMode::PerspectiveCrop {
                                self.current_tool = ToolMode::Select;
                            }
                        }
                    }
                });
            }
        });
    }

    fn export_current_raster(&self) -> RgbaImage {
        rasterize_scene(&self.base_image, &self.scene)
    }

    fn copy_image(&mut self) {
        self.commit_inline_text();
        let final_image = self.export_current_raster();
        if let Err(e) = Exporter::copy_to_clipboard(&final_image) {
            tracing::error!("Failed to copy to clipboard: {:#}", e);
            self.set_status(format!("Erro ao copiar: {e}"));
        } else {
            let _ = Exporter::auto_save(&final_image);
            // ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

impl eframe::App for EditorApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Enforce Libadwaita theme styling
        apply_adwaita_theme(ctx, self.theme_mode);

        // Drain incoming captures from IPC
        let incoming: Vec<crate::ipc::NewCapturePayload> = if let Some(ref rx) = self.ipc_rx {
            let mut msgs = Vec::new();
            while let Ok(payload) = rx.try_recv() {
                msgs.push(payload);
            }
            msgs
        } else {
            Vec::new()
        };

        for payload in incoming {
            if let Ok(img) = crate::capture::CaptureBackend::load_image_from_path(&payload.file_path) {
                if payload.delete_file_after_load {
                    let _ = std::fs::remove_file(&payload.file_path);
                    if let Err(e) = Exporter::copy_to_clipboard(&img) {
                        tracing::warn!("Failed to copy incoming capture to clipboard: {:#}", e);
                    }
                }
                self.add_new_tab(img, payload.mode, payload.timestamp_str);
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(egui::UserAttentionType::Critical));
            }
        }

        // Keep window title synchronized with active tab timestamp
        if let Some(tab) = self.tabs.get(self.active_tab_index) {
            let win_title = format!("BenderShot - {} (Aba {}/{})", tab.timestamp_str, self.active_tab_index + 1, self.tabs.len());
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(win_title));
        }

        // Initialize or update texture
        if self.texture.is_none() && self.base_image.width() > 0 && self.base_image.height() > 0 {
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            let (w, h) = self.base_image.dimensions();
            let color_image = egui::ColorImage::from_rgba_unmultiplied(
                [w as usize, h as usize],
                self.base_image.as_raw(),
            );
            self.texture = Some(ctx.load_texture(
                "screenshot",
                color_image,
                egui::TextureOptions {
                    magnification: egui::TextureFilter::Nearest,
                    minification: egui::TextureFilter::Linear,
                    ..Default::default()
                },
            ));
        }

        // Handle interactive key sequence recording when in Settings modal
        if let Some(target) = self.recording_shortcut_target {
            let escape_pressed = ctx.input(|i| i.key_pressed(egui::Key::Escape));
            let enter_pressed = ctx.input(|i| i.key_pressed(egui::Key::Enter));

            if escape_pressed {
                // Cancel recording mode without saving candidate
                self.recording_shortcut_target = None;
                self.set_status("Captura de atalho cancelada");
            } else if enter_pressed {
                // Confirm candidate key sequence
                self.recording_shortcut_target = None;
                match target {
                    ShortcutTarget::Screenshot => {
                        self.shortcut_conflict = crate::shortcuts::ShortcutManager::detect_conflict(&self.candidate_shortcut)
                            .map(|c| format!("⚠️ Conflito com: {} ({})", c.key, c.description));
                    }
                    ShortcutTarget::ActiveWindow => {
                        self.window_shortcut_conflict = crate::shortcuts::ShortcutManager::detect_conflict(&self.candidate_window_shortcut)
                            .map(|c| format!("⚠️ Conflito com: {} ({})", c.key, c.description));
                    }
                    ShortcutTarget::Region => {
                        self.region_shortcut_conflict = crate::shortcuts::ShortcutManager::detect_conflict(&self.candidate_region_shortcut)
                            .map(|c| format!("⚠️ Conflito com: {} ({})", c.key, c.description));
                    }
                    ShortcutTarget::ScreenRecord => {
                        self.record_shortcut_conflict = crate::shortcuts::ShortcutManager::detect_conflict(&self.candidate_record_shortcut)
                            .map(|c| format!("⚠️ Conflito com: {} ({})", c.key, c.description));
                    }
                }
                self.set_status("Atalho gravado! Clique em 'Salvar Atalhos' para aplicar");
            } else {
                // Inspect input for pressed key combination
                let new_binding = ctx.input(|i| {
                    let mut parts = Vec::new();
                    if i.modifiers.ctrl {
                        parts.push("<Ctrl>");
                    }
                    if i.modifiers.alt {
                        parts.push("<Alt>");
                    }
                    if i.modifiers.shift {
                        parts.push("<Shift>");
                    }
                    if i.modifiers.mac_cmd {
                        parts.push("<Super>");
                    }

                    // Look for non-modifier pressed keys in events
                    for event in &i.events {
                        if let egui::Event::Key { key, pressed: true, .. } = event {
                            let key_name = match key {
                                egui::Key::F1 => Some("F1"),
                                egui::Key::F2 => Some("F2"),
                                egui::Key::F3 => Some("F3"),
                                egui::Key::F4 => Some("F4"),
                                egui::Key::F5 => Some("F5"),
                                egui::Key::F6 => Some("F6"),
                                egui::Key::F7 => Some("F7"),
                                egui::Key::F8 => Some("F8"),
                                egui::Key::F9 => Some("F9"),
                                egui::Key::F10 => Some("F10"),
                                egui::Key::F11 => Some("F11"),
                                egui::Key::F12 => Some("F12"),
                                egui::Key::Space => Some("space"),
                                egui::Key::A => Some("a"),
                                egui::Key::B => Some("b"),
                                egui::Key::C => Some("c"),
                                egui::Key::D => Some("d"),
                                egui::Key::E => Some("e"),
                                egui::Key::F => Some("f"),
                                egui::Key::G => Some("g"),
                                egui::Key::H => Some("h"),
                                egui::Key::I => Some("i"),
                                egui::Key::J => Some("j"),
                                egui::Key::K => Some("k"),
                                egui::Key::L => Some("l"),
                                egui::Key::M => Some("m"),
                                egui::Key::N => Some("n"),
                                egui::Key::O => Some("o"),
                                egui::Key::P => Some("p"),
                                egui::Key::Q => Some("q"),
                                egui::Key::R => Some("r"),
                                egui::Key::S => Some("s"),
                                egui::Key::T => Some("t"),
                                egui::Key::U => Some("u"),
                                egui::Key::V => Some("v"),
                                egui::Key::W => Some("w"),
                                egui::Key::X => Some("x"),
                                egui::Key::Y => Some("y"),
                                egui::Key::Z => Some("z"),
                                egui::Key::Num0 => Some("0"),
                                egui::Key::Num1 => Some("1"),
                                egui::Key::Num2 => Some("2"),
                                egui::Key::Num3 => Some("3"),
                                egui::Key::Num4 => Some("4"),
                                egui::Key::Num5 => Some("5"),
                                egui::Key::Num6 => Some("6"),
                                egui::Key::Num7 => Some("7"),
                                egui::Key::Num8 => Some("8"),
                                egui::Key::Num9 => Some("9"),
                                _ => None,
                            };
                            if let Some(name) = key_name {
                                parts.push(name);
                                return Some(parts.concat());
                            }
                        }
                    }
                    None
                });

                if let Some(binding) = new_binding {
                    match target {
                        ShortcutTarget::Screenshot => {
                            self.candidate_shortcut = binding;
                        }
                        ShortcutTarget::ActiveWindow => {
                            self.candidate_window_shortcut = binding;
                        }
                        ShortcutTarget::Region => {
                            self.candidate_region_shortcut = binding;
                        }
                        ShortcutTarget::ScreenRecord => {
                            self.candidate_record_shortcut = binding;
                        }
                    }
                }
            }
        } else {
            // Global keyboard shortcuts (only active when not recording key combination)
            if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::C)) {
                self.copy_image();
            }
            if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::Z)) {
                self.undo();
            }
            if ctx.input(|i| {
                (i.modifiers.command && i.key_pressed(egui::Key::Y))
                    || (i.modifiers.command && i.modifiers.shift && i.key_pressed(egui::Key::Z))
            }) {
                self.redo();
            }
            if ctx.input(|i| i.key_pressed(egui::Key::Delete) || i.key_pressed(egui::Key::Backspace)) {
                if self.active_inline_text.is_none() {
                    if let Some(idx) = self.selected_item_index {
                        if idx < self.scene.items.len() {
                            self.save_snapshot_for_undo();
                            self.scene.items.remove(idx);
                            self.selected_item_index = None;
                            self.scene.recalc_badge_number();
                            self.set_status("Objeto removido");
                        }
                    }
                }
            }
            if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                if self.active_inline_text.is_some() {
                    self.active_inline_text = None;
                } else if self.perspective_corners.is_some() {
                    self.perspective_corners = None;
                    if self.current_tool == ToolMode::PerspectiveCrop {
                        self.current_tool = ToolMode::Select;
                    }
                } else if self.selected_item_index.is_some() {
                    self.selected_item_index = None;
                } else {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
            if self.active_inline_text.is_none()
                && self.perspective_corners.is_some()
                && ctx.input(|i| i.key_pressed(egui::Key::Enter))
            {
                self.apply_perspective_crop();
            }

            let is_ctrl = ctx.input(|i| i.modifiers.ctrl || i.modifiers.command);

            // Tab navigation shortcuts
            if is_ctrl && ctx.input(|i| i.key_pressed(egui::Key::W)) {
                self.close_tab(self.active_tab_index, ctx);
            }
            if is_ctrl && (ctx.input(|i| i.key_pressed(egui::Key::PageDown)) || ctx.input(|i| !i.modifiers.shift && i.key_pressed(egui::Key::Tab))) {
                if !self.tabs.is_empty() {
                    let next = (self.active_tab_index + 1) % self.tabs.len();
                    self.switch_tab(next);
                }
            }
            if is_ctrl && (ctx.input(|i| i.key_pressed(egui::Key::PageUp)) || ctx.input(|i| i.modifiers.shift && i.key_pressed(egui::Key::Tab))) {
                if !self.tabs.is_empty() {
                    let prev = if self.active_tab_index == 0 {
                        self.tabs.len() - 1
                    } else {
                        self.active_tab_index - 1
                    };
                    self.switch_tab(prev);
                }
            }

            if is_ctrl && ctx.input(|i| i.key_pressed(egui::Key::Num0)) {
                self.auto_fit = true;
                self.set_status("Ajustado à janela");
            }
            if is_ctrl && ctx.input(|i| i.key_pressed(egui::Key::Num1)) {
                self.zoom_scale = 1.0;
                self.auto_fit = false;
                self.set_status("Zoom: 100% (1:1)");
            }
            if is_ctrl && (ctx.input(|i| i.key_pressed(egui::Key::Plus)) || ctx.input(|i| i.key_pressed(egui::Key::Equals))) {
                self.zoom_scale = (self.zoom_scale * 1.15).clamp(0.1, 20.0);
                self.auto_fit = false;
                self.set_status(format!("Zoom: {:.0}%", self.zoom_scale * 100.0));
            }
            if is_ctrl && ctx.input(|i| i.key_pressed(egui::Key::Minus)) {
                self.zoom_scale = (self.zoom_scale / 1.15).clamp(0.1, 20.0);
                self.auto_fit = false;
                self.set_status(format!("Zoom: {:.0}%", self.zoom_scale * 100.0));
            }
            if is_ctrl && ctx.input(|i| i.key_pressed(egui::Key::R)) {
                let shift = ctx.input(|i| i.modifiers.shift);
                self.rotate_90(!shift);
            }
            if self.active_inline_text.is_none() && !is_ctrl {
                if ctx.input(|i| i.key_pressed(egui::Key::H)) {
                    self.commit_inline_text();
                    self.current_tool = ToolMode::Pan;
                    self.set_status("Ferramenta Mão (Pan) selecionada");
                }
                if ctx.input(|i| i.key_pressed(egui::Key::V)) {
                    self.commit_inline_text();
                    self.current_tool = ToolMode::Select;
                    self.set_status("Ferramenta Seleção ativada");
                }
            }
        }

        // Header Background
        let header_bg = match self.theme_mode {
            AdwaitaThemeMode::Dark => Color32::from_rgb(46, 46, 46),
            AdwaitaThemeMode::Light => Color32::from_rgb(255, 255, 255),
        };

        // Top HeaderBar (GNOME Libadwaita Style)
        egui::TopBottomPanel::top("adwaita_headerbar")
            .frame(Frame::none().fill(header_bg).inner_margin(Margin::symmetric(14.0, 8.0)))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    // App Title
                    ui.label(egui::RichText::new("📷 BenderShot").strong().size(15.0));
                    ui.separator();

                    // Undo / Redo
                    if ui.button("↶ Desfazer").on_hover_text("Desfazer (Ctrl+Z)").clicked() {
                        self.undo();
                    }
                    if ui.button("↷ Refazer").on_hover_text("Refazer (Ctrl+Shift+Z)").clicked() {
                        self.redo();
                    }

                    ui.separator();

                    // Rotate & Flip
                    if ui.button("↺ 90°").on_hover_text("Girar 90° para a esquerda (Ctrl+Shift+R)").clicked() {
                        self.rotate_90_ccw();
                    }
                    if ui.button("↻ 90°").on_hover_text("Girar 90° para a direita (Ctrl+R)").clicked() {
                        self.rotate_90_cw();
                    }
                    if ui.button("⇄").on_hover_text("Espelhar horizontalmente").clicked() {
                        self.flip_horizontal();
                    }
                    if ui.button("⇅").on_hover_text("Espelhar verticalmente").clicked() {
                        self.flip_vertical();
                    }

                    ui.separator();

                    // Action Buttons
                    let copy_btn = egui::Button::new(
                        egui::RichText::new("📋 Copiar")
                            .color(Color32::WHITE)
                            .strong(),
                    )
                    .fill(Color32::from_rgb(53, 132, 228)) // Adwaita Blue
                    .rounding(Rounding::same(8.0));

                    if ui.add(copy_btn).clicked() {
                        self.copy_image();
                    }

                    if ui.button("📂 Abrir").on_hover_text("Abrir imagem do disco para edição").clicked() {
                        self.open_image_dialog();
                    }

                    if ui.button("💾 Salvar").clicked() {
                        self.commit_inline_text();
                        let final_img = self.export_current_raster();
                        if let Ok(saved_path) = Exporter::auto_save(&final_img) {
                            self.set_status(format!("Salvo em: {:?}", saved_path));
                        }
                    }

                    if let Some(ref vid_path) = self.video_source_path {
                        let export_vid_btn = egui::Button::new(
                            egui::RichText::new("🎬 Exportar Vídeo")
                                .color(Color32::WHITE)
                                .strong(),
                        )
                        .fill(Color32::from_rgb(46, 194, 126)) // Adwaita Green
                        .rounding(Rounding::same(8.0));

                        if ui.add(export_vid_btn).on_hover_text("Exportar vídeo anotado em MP4").clicked() {
                            let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
                            let out_path = std::path::PathBuf::from(home)
                                .join("Pictures/Screenshots")
                                .join(format!("screencast_{}.mp4", chrono::Local::now().format("%Y%m%d_%H%M%S")));
                            if let Some(parent) = out_path.parent() {
                                let _ = std::fs::create_dir_all(parent);
                            }
                            match crate::video::VideoExporter::export_annotated_video(vid_path, &out_path, Some(&self.scene)) {
                                Ok(()) => {
                                    self.set_status(format!("Vídeo exportado com sucesso: {:?}", out_path));
                                }
                                Err(e) => {
                                    self.set_status(format!("Erro ao exportar vídeo: {e}"));
                                }
                            }
                        }
                    }

                    if ui.button("📌 Fixar").on_hover_text("Manter screenshot flutuando no topo").clicked() {
                        self.commit_inline_text();
                        let final_img = self.export_current_raster();
                        if let Some(ref sender) = self.pin_sender {
                            let _ = sender.send(final_img);
                        }
                        self.set_status("Screenshot fixado na tela");
                    }

                    // Check if background update check returned
                    if let Some(ref rx) = self.update_check_rx {
                        if let Ok(tag_opt) = rx.try_recv() {
                            self.available_update_tag = tag_opt;
                        }
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        // Dark / Light Theme Toggle
                        let theme_icon = match self.theme_mode {
                            AdwaitaThemeMode::Dark => "☀️",
                            AdwaitaThemeMode::Light => "🌙",
                        };
                        if ui.button(theme_icon).on_hover_text("Alternar tema Claro/Escuro").clicked() {
                            self.theme_mode = match self.theme_mode {
                                AdwaitaThemeMode::Dark => AdwaitaThemeMode::Light,
                                AdwaitaThemeMode::Light => AdwaitaThemeMode::Dark,
                            };
                        }

                        // Settings / Shortcuts dialog button
                        if ui.button("⚙").on_hover_text("Configurar atalhos globais de captura").clicked() {
                            self.show_settings_modal = true;
                            self.candidate_shortcut = crate::shortcuts::ShortcutManager::get_current_binding();
                            self.candidate_window_shortcut = crate::shortcuts::ShortcutManager::get_current_window_binding();
                            self.candidate_region_shortcut = crate::shortcuts::ShortcutManager::get_current_region_binding();
                            self.candidate_record_shortcut = crate::shortcuts::ShortcutManager::get_current_record_binding();
                            self.shortcut_conflict = crate::shortcuts::ShortcutManager::detect_conflict(&self.candidate_shortcut)
                                .map(|c| format!("Conflito com: {} ({})", c.key, c.description));
                            self.window_shortcut_conflict = crate::shortcuts::ShortcutManager::detect_conflict(&self.candidate_window_shortcut)
                                .map(|c| format!("Conflito com: {} ({})", c.key, c.description));
                            self.region_shortcut_conflict = crate::shortcuts::ShortcutManager::detect_conflict(&self.candidate_region_shortcut)
                                .map(|c| format!("Conflito com: {} ({})", c.key, c.description));
                            self.record_shortcut_conflict = crate::shortcuts::ShortcutManager::detect_conflict(&self.candidate_record_shortcut)
                                .map(|c| format!("Conflito com: {} ({})", c.key, c.description));
                        }

                        // Update available pill button
                        if let Some(ref tag) = self.available_update_tag {
                            let update_pill = egui::Button::new(
                                egui::RichText::new(format!("⬆️ Atualizar ({})", tag))
                                    .color(Color32::WHITE)
                                    .strong(),
                            )
                            .fill(Color32::from_rgb(46, 194, 126))
                            .rounding(Rounding::same(12.0));

                            if ui.add(update_pill).on_hover_text("Nova versão do BenderShot disponível! Clique para atualizar.").clicked() {
                                if let Ok(exe) = std::env::current_exe() {
                                    let _ = std::process::Command::new(exe).args(["update", "--gui"]).spawn();
                                }
                            }
                        }

                        // Toggle Layers Panel button
                        let layers_btn_text = if self.show_layers_panel { "☰ Camadas" } else { "☷ Camadas" };
                        if ui.selectable_label(self.show_layers_panel, layers_btn_text).clicked() {
                            self.show_layers_panel = !self.show_layers_panel;
                        }

                        // Toolbar Position Menu
                        let pos_label = match self.toolbar_position {
                            ToolbarPosition::Left => "◧ Barra: Esquerda",
                            ToolbarPosition::Top => "◰ Barra: Topo",
                            ToolbarPosition::Right => "◨ Barra: Direita",
                            ToolbarPosition::Bottom => "◳ Barra: Base",
                        };
                        ui.menu_button(pos_label, |ui| {
                            if ui.selectable_label(self.toolbar_position == ToolbarPosition::Left, "◧ Barra à Esquerda").clicked() {
                                self.set_toolbar_position(ToolbarPosition::Left);
                                ui.close_menu();
                            }
                            if ui.selectable_label(self.toolbar_position == ToolbarPosition::Top, "◰ Barra no Topo").clicked() {
                                self.set_toolbar_position(ToolbarPosition::Top);
                                ui.close_menu();
                            }
                            if ui.selectable_label(self.toolbar_position == ToolbarPosition::Right, "◨ Barra à Direita").clicked() {
                                self.set_toolbar_position(ToolbarPosition::Right);
                                ui.close_menu();
                            }
                            if ui.selectable_label(self.toolbar_position == ToolbarPosition::Bottom, "◳ Barra na Base").clicked() {
                                self.set_toolbar_position(ToolbarPosition::Bottom);
                                ui.close_menu();
                            }
                        });
                    });
                });
            });

        // Adwaita Tab Bar (GNOME Libadwaita Style)
        let tab_bar_bg = match self.theme_mode {
            AdwaitaThemeMode::Dark => Color32::from_rgb(34, 34, 34),
            AdwaitaThemeMode::Light => Color32::from_rgb(238, 238, 238),
        };
        let active_tab_bg = match self.theme_mode {
            AdwaitaThemeMode::Dark => Color32::from_rgb(52, 52, 52),
            AdwaitaThemeMode::Light => Color32::from_rgb(255, 255, 255),
        };
        let tab_border = match self.theme_mode {
            AdwaitaThemeMode::Dark => Color32::from_rgb(68, 68, 68),
            AdwaitaThemeMode::Light => Color32::from_rgb(210, 210, 210),
        };

        let mut tab_to_switch = None;
        let mut tab_to_close = None;

        egui::TopBottomPanel::top("adwaita_tab_bar")
            .frame(Frame::none().fill(tab_bar_bg).inner_margin(Margin::symmetric(10.0, 3.0)))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    egui::ScrollArea::horizontal()
                        .id_salt("adwaita_tabs_scroll")
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(4.0, 0.0);
                            for (idx, tab) in self.tabs.iter().enumerate() {
                                let is_active = idx == self.active_tab_index;
                                let is_dirty = if is_active {
                                    !self.scene.items.is_empty() || !self.undo_stack.is_empty()
                                } else {
                                    tab.is_dirty()
                                };

                                let fill = if is_active { active_tab_bg } else { Color32::TRANSPARENT };
                                let stroke = if is_active {
                                    Stroke::new(1.0_f32, tab_border)
                                } else {
                                    Stroke::NONE
                                };

                                Frame::none()
                                    .fill(fill)
                                    .stroke(stroke)
                                    .rounding(Rounding::same(6.0))
                                    .inner_margin(Margin::symmetric(8.0, 4.0))
                                    .show(ui, |ui| {
                                        ui.horizontal(|ui| {
                                            let icon = if tab.video_source_path.is_some() { "🎬" } else { "📷" };
                                            let dirty_marker = if is_dirty { " ●" } else { "" };
                                            let label_text = format!("{} {}{}", icon, tab.timestamp_str, dirty_marker);

                                            let text_color = if is_active {
                                                match self.theme_mode {
                                                    AdwaitaThemeMode::Dark => Color32::WHITE,
                                                    AdwaitaThemeMode::Light => Color32::BLACK,
                                                }
                                            } else {
                                                Color32::from_gray(160)
                                            };

                                            let tab_btn = ui.add(
                                                egui::Label::new(
                                                    egui::RichText::new(label_text)
                                                        .color(text_color)
                                                        .size(13.0)
                                                        .strong(),
                                                )
                                                .sense(egui::Sense::click()),
                                            );

                                            if tab_btn.clicked() {
                                                tab_to_switch = Some(idx);
                                            }

                                            // Close tab button
                                            let close_btn = ui.add(
                                                egui::Label::new(
                                                    egui::RichText::new("✕")
                                                        .color(Color32::from_gray(140))
                                                        .size(11.0),
                                                )
                                                .sense(egui::Sense::click()),
                                            );
                                            if close_btn.on_hover_text("Fechar aba (Ctrl+W)").clicked() {
                                                tab_to_close = Some(idx);
                                            }
                                        });
                                    });
                            }

                            // '+' Button to open image or capture
                            if ui.button("+").on_hover_text("Abrir imagem em nova aba (ou pressione PrintScreen)").clicked() {
                                self.open_image_dialog();
                            }
                        });
                });
            });

        if let Some(idx) = tab_to_close {
            self.close_tab(idx, ctx);
        } else if let Some(idx) = tab_to_switch {
            self.switch_tab(idx);
        }

        // Dedicated Properties Sub-bar below Headerbar
        let prop_bg = match self.theme_mode {
            AdwaitaThemeMode::Dark => Color32::from_rgb(38, 38, 38),
            AdwaitaThemeMode::Light => Color32::from_rgb(246, 246, 246),
        };
        egui::TopBottomPanel::top("adwaita_properties_bar")
            .frame(Frame::none().fill(prop_bg).inner_margin(Margin::symmetric(14.0, 5.0)))
            .show(ctx, |ui| {
                self.render_properties_bar(ui);
            });

        // Tools Dock if Top
        if self.toolbar_position == ToolbarPosition::Top {
            egui::TopBottomPanel::top("tools_dock_top")
                .frame(Frame::none().fill(header_bg).inner_margin(Margin::symmetric(14.0, 6.0)))
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        let toggle_lbl = if self.toolbar_expanded { "◀ Compacto" } else { "▶ Expandido" };
                        if ui.button(toggle_lbl).on_hover_text(if self.toolbar_expanded { "Recolher rótulos para modo compacto" } else { "Expandir para exibir rótulos das ferramentas" }).clicked() {
                            self.toggle_toolbar_expanded();
                        }
                        ui.separator();
                        self.render_tools_content(ui, false);
                    });
                });
        }

        // Tools Dock if Bottom
        if self.toolbar_position == ToolbarPosition::Bottom {
            egui::TopBottomPanel::bottom("tools_dock_bottom")
                .frame(Frame::none().fill(header_bg).inner_margin(Margin::symmetric(14.0, 6.0)))
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        let toggle_lbl = if self.toolbar_expanded { "◀ Compacto" } else { "▶ Expandido" };
                        if ui.button(toggle_lbl).on_hover_text(if self.toolbar_expanded { "Recolher rótulos para modo compacto" } else { "Expandir para exibir rótulos das ferramentas" }).clicked() {
                            self.toggle_toolbar_expanded();
                        }
                        ui.separator();
                        self.render_tools_content(ui, false);
                    });
                });
        }

        // Tools Dock if Left
        if self.toolbar_position == ToolbarPosition::Left {
            let panel_w = if self.toolbar_expanded { 156.0 } else { 44.0 };
            egui::SidePanel::left("tools_dock_left")
                .frame(Frame::none().fill(header_bg).inner_margin(Margin::symmetric(5.0, 8.0)))
                .resizable(false)
                .default_width(panel_w)
                .width_range(panel_w..=panel_w)
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        let toggle_icon = if self.toolbar_expanded { "«" } else { "»" };
                        if ui.button(egui::RichText::new(toggle_icon).strong()).on_hover_text(if self.toolbar_expanded { "Recolher para ícones compactos" } else { "Expandir para ver nomes das ferramentas" }).clicked() {
                            self.toggle_toolbar_expanded();
                        }
                        if self.toolbar_expanded {
                            ui.label(egui::RichText::new("Ferramentas").strong().size(12.0));
                        }
                    });
                    ui.separator();
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        self.render_tools_content(ui, true);
                    });
                });
        }

        // Tools Dock if Right
        if self.toolbar_position == ToolbarPosition::Right {
            let panel_w = if self.toolbar_expanded { 156.0 } else { 44.0 };
            egui::SidePanel::right("tools_dock_right")
                .frame(Frame::none().fill(header_bg).inner_margin(Margin::symmetric(5.0, 8.0)))
                .resizable(false)
                .default_width(panel_w)
                .width_range(panel_w..=panel_w)
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        let toggle_icon = if self.toolbar_expanded { "»" } else { "«" };
                        if ui.button(egui::RichText::new(toggle_icon).strong()).on_hover_text(if self.toolbar_expanded { "Recolher para ícones compactos" } else { "Expandir para ver nomes das ferramentas" }).clicked() {
                            self.toggle_toolbar_expanded();
                        }
                        if self.toolbar_expanded {
                            ui.label(egui::RichText::new("Ferramentas").strong().size(12.0));
                        }
                    });
                    ui.separator();
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        self.render_tools_content(ui, true);
                    });
                });
        }

        // Right-hand Layers Panel (Photoshop / Figma style)
        if self.show_layers_panel {
            egui::SidePanel::right("layers_panel")
                .frame(Frame::none().fill(header_bg).inner_margin(Margin::same(10.0)))
                .resizable(false)
                .default_width(220.0)
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new("📑 Camadas").strong().size(13.0));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button("🗑 Limpar").on_hover_text("Remover todas as anotações").clicked() {
                                if !self.scene.items.is_empty() {
                                    self.save_snapshot_for_undo();
                                    self.scene.clear();
                                    self.selected_item_index = None;
                                    self.set_status("Camadas limpas");
                                }
                            }
                        });
                    });
                    ui.separator();

                    if self.scene.items.is_empty() {
                        ui.vertical_centered(|ui| {
                            ui.add_space(20.0);
                            ui.label(egui::RichText::new("Nenhuma anotação ainda.\nDesenhe na imagem!").weak());
                        });
                    } else {
                        egui::ScrollArea::vertical().show(ui, |ui| {
                            let total_items = self.scene.items.len();
                            // Render from top (highest z-index) to bottom
                            for display_idx in 0..total_items {
                                let real_idx = total_items - 1 - display_idx;
                                let is_selected = self.selected_item_index == Some(real_idx);

                                let item = &self.scene.items[real_idx];
                                let label = item.layer_name();
                                let item_col = item.color();
                                let dot_color = Color32::from_rgba_unmultiplied(item_col[0], item_col[1], item_col[2], item_col[3]);

                                ui.group(|ui| {
                                    ui.horizontal(|ui| {
                                        // Color dot
                                        let (dot_rect, _) = ui.allocate_exact_size(Vec2::splat(10.0), egui::Sense::hover());
                                        ui.painter().circle_filled(dot_rect.center(), 4.5, dot_color);

                                        // Selectable row
                                        if ui.selectable_label(is_selected, &label).clicked() {
                                            self.selected_item_index = Some(real_idx);
                                            self.current_tool = ToolMode::Select;
                                        }

                                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                            // Delete layer button
                                            if ui.small_button("✕").on_hover_text("Excluir camada").clicked() {
                                                self.save_snapshot_for_undo();
                                                self.scene.items.remove(real_idx);
                                                self.selected_item_index = None;
                                                self.scene.recalc_badge_number();
                                            }

                                            // Reorder up (closer to front)
                                            if real_idx + 1 < total_items {
                                                if ui.small_button("▲").on_hover_text("Mover para frente").clicked() {
                                                    self.save_snapshot_for_undo();
                                                    self.scene.items.swap(real_idx, real_idx + 1);
                                                    self.selected_item_index = Some(real_idx + 1);
                                                }
                                            }

                                            // Reorder down (closer to back)
                                            if real_idx > 0 {
                                                if ui.small_button("▼").on_hover_text("Mover para trás").clicked() {
                                                    self.save_snapshot_for_undo();
                                                    self.scene.items.swap(real_idx, real_idx - 1);
                                                    self.selected_item_index = Some(real_idx - 1);
                                                }
                                            }
                                        });
                                    });
                                });
                            }
                        });
                    }
                });
        }

        // Video Timeline Panel (Play/Pause, Scrubber, Temporal Duration Slider per item)
        if self.video_source_path.is_some() && self.video_duration_ms > 0 {
            egui::TopBottomPanel::bottom("video_timeline_panel")
                .frame(Frame::none().fill(match self.theme_mode {
                    AdwaitaThemeMode::Dark => Color32::from_rgb(36, 36, 36),
                    AdwaitaThemeMode::Light => Color32::from_rgb(245, 245, 245),
                }).inner_margin(Margin::symmetric(14.0, 8.0)))
                .show(ctx, |ui| {
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            // Play / Pause button
                            let play_icon = if self.is_playing { "⏸ Pausar" } else { "▶ Reproduzir" };
                            if ui.button(play_icon).clicked() {
                                self.is_playing = !self.is_playing;
                                self.last_playback_tick = Some(std::time::Instant::now());
                            }

                            // Time display
                            let cur_s = (self.current_time_ms as f64) / 1000.0;
                            let total_s = (self.video_duration_ms as f64) / 1000.0;
                            ui.label(format!("{:.1}s / {:.1}s", cur_s, total_s));

                            // Scrubber
                            let mut slider_ms = self.current_time_ms;
                            let slider_resp = ui.add(
                                egui::Slider::new(&mut slider_ms, 0..=self.video_duration_ms)
                                    .show_value(false)
                            );
                            if slider_resp.changed() {
                                self.current_time_ms = slider_ms;
                                self.last_cached_idx = 0;
                                // Extract frame at new time
                                if let Some(ref path) = self.video_source_path {
                                    if let Ok(frame) = crate::video::VideoExporter::extract_frame_at(path, self.current_time_ms) {
                                        self.base_image = frame;
                                        self.texture = None;
                                    }
                                }
                            }

                            // Loop playback if playing
                            if self.is_playing {
                                if let Some(last) = self.last_playback_tick {
                                    let dt = last.elapsed().as_millis() as u64;
                                    if dt > 30 {
                                        self.current_time_ms += dt;
                                        if self.current_time_ms >= self.video_duration_ms {
                                            self.current_time_ms = 0;
                                        }
                                        self.last_playback_tick = Some(std::time::Instant::now());
                                        let idx = self.current_time_ms * PLAYBACK_FPS / 1000 + 1;
                                        if idx != self.last_cached_idx {
                                            let mut loaded: Option<RgbaImage> = None;
                                            if let Some(ref dir) = self.frame_cache_dir {
                                                let fp = dir.join(format!("f{:05}.jpg", idx));
                                                if let Ok(img) = image::open(&fp) {
                                                    loaded = Some(img.to_rgba8());
                                                }
                                            } else if let Some(ref path) = self.video_source_path {
                                                if let Ok(frame) = crate::video::VideoExporter::extract_frame_at(path, self.current_time_ms) {
                                                    loaded = Some(frame);
                                                }
                                            }
                                            if let Some(img) = loaded {
                                                self.base_image = img;
                                                self.last_cached_idx = idx;
                                                let (w, h) = self.base_image.dimensions();
                                                let ci = egui::ColorImage::from_rgba_unmultiplied(
                                                    [w as usize, h as usize],
                                                    self.base_image.as_raw(),
                                                );
                                                if let Some(tex) = self.texture.as_mut() {
                                                    tex.set(ci, egui::TextureOptions::LINEAR);
                                                } else {
                                                    self.texture = None;
                                                }
                                            }
                                        }
                                    }
                                }
                                ctx.request_repaint();
                            }
                        });

                        // Temporal Annotation Span configuration for selected item
                        if let Some(idx) = self.selected_item_index {
                            ui.separator();
                            ui.horizontal(|ui| {
                                ui.label(egui::RichText::new("⏱ Intervalo de Exibição do Objeto Selecionado:").strong().size(11.0));
                                let current_span = self.scene.spans.get(idx).and_then(|s| *s);
                                let mut has_span = current_span.is_some();
                                if ui.checkbox(&mut has_span, "Limitar tempo").clicked() {
                                    if has_span {
                                        let start = self.current_time_ms;
                                        let end = (start + 2000).min(self.video_duration_ms);
                                        if idx < self.scene.spans.len() {
                                            self.scene.spans[idx] = Some(crate::model::AnnotationSpan::new(start, end));
                                        }
                                    } else if idx < self.scene.spans.len() {
                                        self.scene.spans[idx] = None;
                                    }
                                }

                                if let Some(mut span) = current_span {
                                    ui.label("Início:");
                                    let mut s_val = span.start_ms;
                                    if ui.add(egui::DragValue::new(&mut s_val).range(0..=span.end_ms).suffix("ms")).changed() {
                                        span.start_ms = s_val;
                                        self.scene.spans[idx] = Some(span);
                                    }

                                    ui.label("Fim:");
                                    let mut e_val = span.end_ms;
                                    if ui.add(egui::DragValue::new(&mut e_val).range(span.start_ms..=self.video_duration_ms).suffix("ms")).changed() {
                                        span.end_ms = e_val;
                                        self.scene.spans[idx] = Some(span);
                                    }

                                    ui.separator();
                                    ui.label("✍ Entrada Orgânica:");
                                    let mut dt = span.draw_transition_ms;
                                    if ui.add(egui::DragValue::new(&mut dt).range(0..=3000).suffix("ms")).on_hover_text("Duração do traçado orgânico de entrada").changed() {
                                        span.draw_transition_ms = dt;
                                        self.scene.spans[idx] = Some(span);
                                    }

                                    ui.label("🌫 Desvanecer:");
                                    let mut fo = span.fade_out_ms;
                                    if ui.add(egui::DragValue::new(&mut fo).range(0..=2000).suffix("ms")).on_hover_text("Duração do desvanecimento de saída").changed() {
                                        span.fade_out_ms = fo;
                                        self.scene.spans[idx] = Some(span);
                                    }

                                    if ui.button("Definir Início Aqui").clicked() {
                                        span.start_ms = self.current_time_ms;
                                        if span.end_ms < span.start_ms {
                                            span.end_ms = (span.start_ms + 1000).min(self.video_duration_ms);
                                        }
                                        self.scene.spans[idx] = Some(span);
                                    }
                                    if ui.button("Definir Fim Aqui").clicked() {
                                        span.end_ms = self.current_time_ms.max(span.start_ms + 100);
                                        self.scene.spans[idx] = Some(span);
                                    }
                                }
                            });
                        }
                    });
                });
        }

        // Bottom Status Toast
        egui::TopBottomPanel::bottom("adwaita_footer")
            .frame(Frame::none().fill(header_bg).inner_margin(Margin::symmetric(14.0, 6.0)))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(format!(
                        "{}x{} px | {} camadas",
                        self.base_image.width(),
                        self.base_image.height(),
                        self.scene.items.len()
                    )).weak().size(12.0));

                    ui.separator();
                    ui.checkbox(&mut self.show_loupe, "🔍 Lupa");

                    if self.current_tool == ToolMode::Text {
                        ui.separator();
                        ui.label(egui::RichText::new("👉 Clique na imagem para posicionar a caixa de texto.").size(12.0));
                    } else if self.current_tool == ToolMode::StepBadge {
                        ui.separator();
                        ui.label(egui::RichText::new("👉 Clique diretamente para estampar o próximo passo.").size(12.0));
                    } else if self.current_tool == ToolMode::Smudge {
                        ui.separator();
                        ui.label(egui::RichText::new("👉 Clique e arraste livremente para esfregar e borrar a área.").size(12.0));
                    } else if self.current_tool == ToolMode::Select {
                        ui.separator();
                        ui.label(egui::RichText::new("👉 Clique em um objeto para selecionar, arrastar ou tecle Delete para remover.").size(12.0));
                    } else if matches!(self.current_tool, ToolMode::Ellipse | ToolMode::Rectangle) {
                        ui.separator();
                        ui.label(egui::RichText::new("💡 Segure Ctrl para travar em círculo ou quadrado perfeito.").size(12.0));
                    }

                    if let Some((msg, time)) = &self.status_message {
                        if time.elapsed().as_secs() < 4 {
                            ui.separator();
                            ui.colored_label(Color32::from_rgb(46, 194, 126), msg);
                        }
                    }

                    // Zoom Controls on the Right side of the footer
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(3.0, 0.0);
                        if ui.button("⛶ Ajustar").on_hover_text("Ajustar à Janela (Ctrl + 0)").clicked() {
                            self.fit_to_viewport(self.last_viewport_rect.size());
                            self.set_status("Ajustado à janela");
                        }
                        if ui.button("➕").on_hover_text("Aumentar Zoom (Ctrl + +)").clicked() {
                            self.zoom_by(1.15, self.last_viewport_rect.center(), self.last_viewport_rect.min);
                            self.clamp_pan(self.last_viewport_rect.size());
                            self.set_status(format!("Zoom: {:.0}%", self.zoom_scale * 100.0));
                        }
                        let zoom_pct = (self.zoom_scale * 100.0).round() as i32;
                        if ui.button(format!("{}%", zoom_pct)).on_hover_text("Tamanho Real 100% (Ctrl + 1)").clicked() {
                            self.set_zoom_100(self.last_viewport_rect);
                            self.set_status("Zoom: 100% (1:1)");
                        }
                        if ui.button("➖").on_hover_text("Reduzir Zoom (Ctrl + -)").clicked() {
                            self.zoom_by(1.0 / 1.15, self.last_viewport_rect.center(), self.last_viewport_rect.min);
                            self.clamp_pan(self.last_viewport_rect.size());
                            self.set_status(format!("Zoom: {:.0}%", self.zoom_scale * 100.0));
                        }
                    });
                });
            });

        // Handle drag-and-drop image files onto the editor window
        let dropped = ctx.input(|i| i.raw.dropped_files.clone());
        for file in dropped {
            if let Some(path) = file.path {
                self.open_image_from_path(&path);
            }
        }

        // Central Canvas Area
        egui::CentralPanel::default().show(ctx, |ui| {
            let available_size = ui.available_size();
            let img_w = self.base_image.width() as f32;
            let img_h = self.base_image.height() as f32;

            if available_size.x <= 10.0 || available_size.y <= 10.0 {
                return;
            }

            if img_w <= 0.0 || img_h <= 0.0 {
                ui.centered_and_justified(|ui| {
                    ui.vertical_centered(|ui| {
                        ui.add_space((available_size.y * 0.25).max(20.0));
                        ui.label(egui::RichText::new("📷 BenderShot — Editor de Imagens").size(22.0).strong());
                        ui.add_space(8.0);
                        ui.label(
                            egui::RichText::new("Nenhuma imagem aberta. Abra um arquivo ou arraste uma imagem para esta janela.")
                                .size(14.0)
                                .weak(),
                        );
                        ui.add_space(16.0);
                        let open_btn = egui::Button::new(
                            egui::RichText::new("📂 Abrir Imagem...").color(Color32::WHITE).strong().size(15.0),
                        )
                        .fill(Color32::from_rgb(53, 132, 228))
                        .rounding(Rounding::same(8.0))
                        .min_size(Vec2::new(180.0, 38.0));
                        if ui.add(open_btn).clicked() {
                            self.open_image_dialog();
                        }
                    });
                });
                return;
            }

            let (viewport_rect, response) = ui.allocate_exact_size(available_size, egui::Sense::click_and_drag());
            self.last_viewport_rect = viewport_rect;
            let painter = ui.painter_at(viewport_rect).with_clip_rect(viewport_rect);

            // Neutral Adwaita background
            let canvas_bg = match self.theme_mode {
                AdwaitaThemeMode::Dark => Color32::from_rgb(34, 34, 34),
                AdwaitaThemeMode::Light => Color32::from_rgb(238, 238, 238),
            };
            painter.rect_filled(viewport_rect, Rounding::ZERO, canvas_bg);

            // In Auto-Fit mode, update scale and centered pan to fit window
            if self.auto_fit {
                self.fit_to_viewport(viewport_rect.size());
            } else {
                self.clamp_pan(viewport_rect.size());
            }

            // Check Spacebar spring-loaded pan
            let space_held = ctx.input(|i| i.key_down(egui::Key::Space)) && self.active_inline_text.is_none();
            let is_middle_down = ctx.input(|i| i.pointer.button_down(egui::PointerButton::Middle));
            let is_pan_active = self.current_tool == ToolMode::Pan || space_held || is_middle_down;

            // Mouse wheel Zoom and Pan gestures
            let is_ctrl = ctx.input(|i| i.modifiers.ctrl || i.modifiers.command);
            let scroll_delta = ctx.input(|i| i.smooth_scroll_delta);
            let zoom_delta = ctx.input(|i| i.zoom_delta());

            if let Some(hover_pos) = response.hover_pos() {
                if is_ctrl && scroll_delta.y.abs() > 0.1 {
                    let factor = if scroll_delta.y > 0.0 { 1.15 } else { 1.0 / 1.15 };
                    self.zoom_by(factor, hover_pos, viewport_rect.min);
                    self.clamp_pan(viewport_rect.size());
                } else if zoom_delta != 1.0 {
                    self.zoom_by(zoom_delta, hover_pos, viewport_rect.min);
                    self.clamp_pan(viewport_rect.size());
                } else if !is_ctrl && (scroll_delta.x.abs() > 0.1 || scroll_delta.y.abs() > 0.1) {
                    self.pan_offset += scroll_delta;
                    self.auto_fit = false;
                    self.clamp_pan(viewport_rect.size());
                }
            }

            // Direct drag Pan handling
            if is_pan_active {
                let is_dragging = ctx.input(|i| i.pointer.button_down(egui::PointerButton::Primary)) || is_middle_down;
                if is_dragging {
                    ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
                    let delta = ctx.input(|i| i.pointer.delta());
                    if delta.length_sq() > 0.0 {
                        self.pan_offset += delta;
                        self.auto_fit = false;
                        self.clamp_pan(viewport_rect.size());
                    }
                } else {
                    ctx.set_cursor_icon(egui::CursorIcon::Grab);
                }
            }

            let scale = self.zoom_scale;
            let canvas_rect = Rect::from_min_size(
                viewport_rect.min + self.pan_offset,
                Vec2::new(img_w * scale, img_h * scale),
            );

            // 1. Draw base screenshot texture
            if let Some(texture) = &self.texture {
                painter.image(
                    texture.id(),
                    canvas_rect,
                    Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0, 1.0)),
                    Color32::WHITE,
                );
                // Subtle edge border around the screenshot canvas
                painter.rect_stroke(canvas_rect, Rounding::ZERO, Stroke::new(1.0_f32, Color32::from_black_alpha(45)));
            }

            // Transform helpers
            let to_screen = |coord: [f32; 2]| -> Pos2 {
                Pos2::new(
                    canvas_rect.min.x + coord[0] * scale,
                    canvas_rect.min.y + coord[1] * scale,
                )
            };
            let to_screen_size = |s: f32| -> f32 { s * scale };

            // 2. Draw existing vector annotations
            for (idx, item) in self.scene.items.iter().enumerate() {
                // If in video editing mode, check if item is temporally visible
                if self.video_source_path.is_some() && !self.scene.is_item_active_at(idx, self.current_time_ms) {
                    continue;
                }

                let (progress, alpha_factor) = if self.video_source_path.is_some() {
                    (
                        self.scene.item_transition_progress(idx, self.current_time_ms),
                        self.scene.item_alpha_factor(idx, self.current_time_ms),
                    )
                } else {
                    (1.0, 1.0)
                };

                if progress <= 0.001 || alpha_factor <= 0.001 {
                    continue;
                }

                let is_selected = self.selected_item_index == Some(idx);

                match item {
                    AnnotationItem::Freehand { points, color, width, is_highlighter } => {
                        if points.len() >= 2 {
                            let num_pts = ((points.len() as f32 * progress).ceil() as usize).max(2).min(points.len());
                            let sub_points = &points[..num_pts];
                            let base_alpha = if *is_highlighter { 100 } else { color[3] };
                            let a = ((base_alpha as f32) * alpha_factor).round() as u8;
                            let col = Color32::from_rgba_unmultiplied(color[0], color[1], color[2], a);
                            let w = if *is_highlighter { (*width).max(18.0) } else { *width };
                            let stroke = Stroke::new(to_screen_size(w), col);
                            let screen_points: Vec<Pos2> = sub_points.iter().map(|p| to_screen(*p)).collect();
                            painter.add(egui::Shape::line(screen_points, stroke));
                        }
                    }
                    AnnotationItem::Arrow { start, end, color, width } => {
                        let p_start = to_screen(*start);
                        let p_end = to_screen(*end);
                        let cur_end = Pos2::new(
                            p_start.x + (p_end.x - p_start.x) * progress,
                            p_start.y + (p_end.y - p_start.y) * progress,
                        );
                        let a = ((color[3] as f32) * alpha_factor).round() as u8;
                        let col = Color32::from_rgba_unmultiplied(color[0], color[1], color[2], a);
                        let stroke = Stroke::new(to_screen_size(*width), col);
                        painter.line_segment([p_start, cur_end], stroke);

                        let head_len = to_screen_size(width * 4.0).max(12.0);
                        let dist = (cur_end - p_start).length();
                        // Arrowhead appears as soon as distinguishable from the shaft line (dist >= head_len * 0.4)
                        if dist >= head_len * 0.4 {
                            let dir = (p_end - p_start).normalized();
                            let normal = Vec2::new(-dir.y, dir.x);
                            let h1 = cur_end - dir * head_len + normal * (head_len * 0.5);
                            let h2 = cur_end - dir * head_len - normal * (head_len * 0.5);
                            painter.line_segment([cur_end, h1], stroke);
                            painter.line_segment([cur_end, h2], stroke);
                        }
                    }
                    AnnotationItem::Bezier { start, control, end, color, width, is_arrow } => {
                        let p_start = to_screen(*start);
                        let p_ctrl = to_screen(*control);
                        let p_end = to_screen(*end);
                        let a = ((color[3] as f32) * alpha_factor).round() as u8;
                        let col = Color32::from_rgba_unmultiplied(color[0], color[1], color[2], a);
                        let stroke = Stroke::new(to_screen_size(*width), col);

                        let steps = 40;
                        let max_step = ((steps as f32 * progress).ceil() as usize).max(2).min(steps);
                        let pts: Vec<Pos2> = (0..=max_step).map(|i| {
                            let t = (i as f32 / steps as f32).min(progress);
                            let u = 1.0 - t;
                            let x = u * u * p_start.x + 2.0 * u * t * p_ctrl.x + t * t * p_end.x;
                            let y = u * u * p_start.y + 2.0 * u * t * p_ctrl.y + t * t * p_end.y;
                            Pos2::new(x, y)
                        }).collect();
                        if pts.len() >= 2 {
                            painter.add(egui::Shape::line(pts.clone(), stroke));
                        }

                        if *is_arrow && pts.len() >= 2 {
                            let tip = *pts.last().unwrap();
                            let prev = pts[pts.len() - 2];
                            let dir = (tip - prev).normalized();
                            let head_len = to_screen_size(width * 4.0).max(12.0);
                            let dist = (tip - p_start).length();
                            if dist >= head_len * 0.4 {
                                let normal = Vec2::new(-dir.y, dir.x);
                                let h1 = tip - dir * head_len + normal * (head_len * 0.5);
                                let h2 = tip - dir * head_len - normal * (head_len * 0.5);
                                painter.line_segment([tip, h1], stroke);
                                painter.line_segment([tip, h2], stroke);
                            }
                        }
                    }
                    AnnotationItem::Polygon { points, color, width, .. } => {
                        if points.len() >= 3 {
                            let a = ((color[3] as f32) * alpha_factor).round() as u8;
                            let col = Color32::from_rgba_unmultiplied(color[0], color[1], color[2], a);
                            let stroke = Stroke::new(to_screen_size(*width), col);

                            let mut loop_pts: Vec<Pos2> = points.iter().map(|p| to_screen(*p)).collect();
                            loop_pts.push(loop_pts[0]);
                            let total_segments = loop_pts.len() - 1;
                            let progress_segments = (total_segments as f32 * progress).clamp(0.0, total_segments as f32);
                            let full_segs = progress_segments.floor() as usize;
                            let frac = progress_segments.fract();

                            let mut drawn_pts: Vec<Pos2> = loop_pts[..=full_segs].to_vec();
                            if frac > 0.001 && full_segs < total_segments {
                                let p_a = loop_pts[full_segs];
                                let p_b = loop_pts[full_segs + 1];
                                drawn_pts.push(Pos2::new(p_a.x + (p_b.x - p_a.x) * frac, p_a.y + (p_b.y - p_a.y) * frac));
                            }
                            if drawn_pts.len() >= 2 {
                                painter.add(egui::Shape::line(drawn_pts, stroke));
                            }
                        }
                    }
                    AnnotationItem::Rectangle { min, max, color, width, .. } => {
                        let p_min = to_screen(*min);
                        let p_max = to_screen(*max);
                        let a = ((color[3] as f32) * alpha_factor).round() as u8;
                        let col = Color32::from_rgba_unmultiplied(color[0], color[1], color[2], a);
                        let stroke = Stroke::new(to_screen_size(*width), col);

                        if progress >= 0.999 {
                            let r = Rect::from_min_max(p_min, p_max);
                            painter.rect_stroke(r, Rounding::same(3.0), stroke);
                        } else {
                            let corners = [
                                p_min,
                                Pos2::new(p_max.x, p_min.y),
                                p_max,
                                Pos2::new(p_min.x, p_max.y),
                                p_min,
                            ];
                            let progress_segs = 4.0 * progress;
                            let full_segs = progress_segs.floor() as usize;
                            let frac = progress_segs.fract();
                            let mut drawn_pts: Vec<Pos2> = corners[..=full_segs].to_vec();
                            if frac > 0.001 && full_segs < 4 {
                                let p_a = corners[full_segs];
                                let p_b = corners[full_segs + 1];
                                drawn_pts.push(Pos2::new(p_a.x + (p_b.x - p_a.x) * frac, p_a.y + (p_b.y - p_a.y) * frac));
                            }
                            if drawn_pts.len() >= 2 {
                                painter.add(egui::Shape::line(drawn_pts, stroke));
                            }
                        }
                    }
                    AnnotationItem::Ellipse { min, max, color, width, .. } => {
                        let p_min = to_screen(*min);
                        let p_max = to_screen(*max);
                        let cx = (p_min.x + p_max.x) / 2.0;
                        let cy = (p_min.y + p_max.y) / 2.0;
                        let rx = ((p_max.x - p_min.x).abs() / 2.0).max(1.0);
                        let ry = ((p_max.y - p_min.y).abs() / 2.0).max(1.0);
                        let a = ((color[3] as f32) * alpha_factor).round() as u8;
                        let col = Color32::from_rgba_unmultiplied(color[0], color[1], color[2], a);
                        let stroke = Stroke::new(to_screen_size(*width), col);

                        let total_steps = 48;
                        let current_steps = ((total_steps as f32 * progress).ceil() as usize).max(2).min(total_steps);
                        let points: Vec<Pos2> = (0..=current_steps)
                            .map(|i| {
                                let theta = -std::f32::consts::FRAC_PI_2 + (i as f32 / total_steps as f32) * std::f32::consts::TAU;
                                Pos2::new(cx + rx * theta.cos(), cy + ry * theta.sin())
                            })
                            .collect();
                        if points.len() >= 2 {
                            painter.add(egui::Shape::line(points, stroke));
                        }
                    }
                    AnnotationItem::Highlight { min, max, color } => {
                        let s_min = to_screen(*min);
                        let s_max = to_screen(*max);
                        let cur_max_x = s_min.x + (s_max.x - s_min.x) * progress;
                        let rect = Rect::from_min_max(s_min, Pos2::new(cur_max_x, s_max.y));
                        let a = (100.0 * alpha_factor).round() as u8;
                        let highlight_col = Color32::from_rgba_unmultiplied(color[0], color[1], color[2], a);
                        painter.rect_filled(rect, Rounding::ZERO, highlight_col);
                    }
                    AnnotationItem::StepBadge { pos, number, color, radius } => {
                        let center = to_screen(*pos);
                        let r = to_screen_size(*radius).max(10.0) * progress;
                        let a = ((color[3] as f32) * alpha_factor).round() as u8;
                        let col = Color32::from_rgba_unmultiplied(color[0], color[1], color[2], a);
                        let text_a = (255.0 * alpha_factor).round() as u8;
                        painter.circle_filled(center, r, col);
                        if progress > 0.4 {
                            painter.text(
                                center,
                                egui::Align2::CENTER_CENTER,
                                number.to_string(),
                                egui::FontId::proportional(r * 1.2),
                                Color32::from_rgba_unmultiplied(255, 255, 255, text_a),
                            );
                        }
                    }
                    AnnotationItem::Text { pos, text, color, font_size, family, bg_style } => {
                        let p = to_screen(*pos);
                        let a = ((color[3] as f32) * alpha_factor).round() as u8;
                        let col = Color32::from_rgba_unmultiplied(color[0], color[1], color[2], a);
                        let rendered_size = (to_screen_size(*font_size)).max(18.0);
                        let font_id = match family {
                            FontFamily::Sans => egui::FontId::proportional(rendered_size),
                            FontFamily::Monospace => egui::FontId::monospace(rendered_size),
                            FontFamily::Serif => egui::FontId::proportional(rendered_size),
                        };

                        if *bg_style == TextBackground::FilledTag {
                            let text_len = text.len() as f32 * rendered_size * 0.65;
                            let tag_rect = Rect::from_min_size(
                                Pos2::new(p.x - 6.0, p.y - 3.0),
                                Vec2::new(text_len + 12.0, rendered_size + 6.0),
                            );
                            let tag_a = (200.0 * alpha_factor).round() as u8;
                            painter.rect_filled(tag_rect, Rounding::same(4.0), Color32::from_black_alpha(tag_a));
                        } else {
                            let halo_a = (220.0 * alpha_factor).round() as u8;
                            let halo_color = if (col.r() as u32 + col.g() as u32 + col.b() as u32) > 380 {
                                Color32::from_black_alpha(halo_a)
                            } else {
                                Color32::from_white_alpha(halo_a)
                            };

                            for (dx, dy) in [(-1.5, 0.0), (1.5, 0.0), (0.0, -1.5), (0.0, 1.5)] {
                                painter.text(
                                    Pos2::new(p.x + dx, p.y + dy),
                                    egui::Align2::LEFT_TOP,
                                    text,
                                    font_id.clone(),
                                    halo_color,
                                );
                            }
                        }
                        painter.text(p, egui::Align2::LEFT_TOP, text, font_id, col);
                    }
                    AnnotationItem::Obfuscate { .. } => {}
                }

                // If layer is selected, draw selection indicators (strictly hide during active video playback)
                if is_selected && !self.is_playing {
                    match item {
                        AnnotationItem::Arrow { start, end, .. } => {
                            let p_start = to_screen(*start);
                            let p_end = to_screen(*end);
                            let handle_r = 7.0_f32;
                            let handle_fill = Color32::from_rgb(53, 132, 228);
                            let handle_stroke = Stroke::new(2.0_f32, Color32::WHITE);

                            painter.circle_filled(p_start, handle_r, handle_fill);
                            painter.circle_stroke(p_start, handle_r, handle_stroke);

                            painter.circle_filled(p_end, handle_r, handle_fill);
                            painter.circle_stroke(p_end, handle_r, handle_stroke);
                        }
                        AnnotationItem::Bezier { start, control, end, .. } => {
                            let p_start = to_screen(*start);
                            let p_ctrl = to_screen(*control);
                            let p_end = to_screen(*end);
                            let handle_r = 7.0_f32;
                            let handle_fill = Color32::from_rgb(53, 132, 228);
                            let ctrl_fill = Color32::from_rgb(255, 120, 0);
                            let handle_stroke = Stroke::new(2.0_f32, Color32::WHITE);

                            // Tangent guide lines to control point
                            painter.line_segment([p_start, p_ctrl], Stroke::new(1.0_f32, Color32::from_white_alpha(120)));
                            painter.line_segment([p_ctrl, p_end], Stroke::new(1.0_f32, Color32::from_white_alpha(120)));

                            painter.circle_filled(p_start, handle_r, handle_fill);
                            painter.circle_stroke(p_start, handle_r, handle_stroke);

                            painter.circle_filled(p_ctrl, handle_r, ctrl_fill);
                            painter.circle_stroke(p_ctrl, handle_r, handle_stroke);

                            painter.circle_filled(p_end, handle_r, handle_fill);
                            painter.circle_stroke(p_end, handle_r, handle_stroke);
                        }
                        AnnotationItem::Polygon { points, .. } => {
                            let handle_r = 6.0_f32;
                            let handle_fill = Color32::from_rgb(53, 132, 228);
                            let handle_stroke = Stroke::new(2.0_f32, Color32::WHITE);
                            for pt in points {
                                let s_pt = to_screen(*pt);
                                painter.circle_filled(s_pt, handle_r, handle_fill);
                                painter.circle_stroke(s_pt, handle_r, handle_stroke);
                            }
                        }
                        AnnotationItem::Ellipse { min, max, .. } => {
                            let p_min = to_screen(*min);
                            let p_max = to_screen(*max);
                            let cx = (p_min.x + p_max.x) / 2.0;
                            let cy = (p_min.y + p_max.y) / 2.0;
                            let rx = (p_max.x - p_min.x).abs() / 2.0;
                            let ry = (p_max.y - p_min.y).abs() / 2.0;

                            // Cardinal tangent handle dots (North, South, East, West) on perimeter - NO blue rectangle box!
                            let handle_r = 5.0_f32;
                            let handle_fill = Color32::from_rgb(53, 132, 228);
                            let handle_stroke = Stroke::new(1.5_f32, Color32::WHITE);
                            for pt in [
                                Pos2::new(cx, cy - ry),
                                Pos2::new(cx, cy + ry),
                                Pos2::new(cx - rx, cy),
                                Pos2::new(cx + rx, cy),
                            ] {
                                painter.circle_filled(pt, handle_r, handle_fill);
                                painter.circle_stroke(pt, handle_r, handle_stroke);
                            }
                        }
                        _ => {
                            let (b_min, b_max) = item.bounding_box();
                            let s_min = to_screen(b_min);
                            let s_max = to_screen(b_max);
                            let sel_rect = Rect::from_min_max(
                                Pos2::new(s_min.x - 4.0, s_min.y - 4.0),
                                Pos2::new(s_max.x + 4.0, s_max.y + 4.0),
                            );
                            painter.rect_stroke(sel_rect, Rounding::same(3.0), Stroke::new(1.5_f32, Color32::from_rgb(53, 132, 228)));
                        }
                    }
                }
            }

            // 2.5 Draw Crop Selection Overlay and Handles if active
            if let Some(crop_rect) = self.crop_selection {
                let s_min = to_screen([crop_rect.min.x, crop_rect.min.y]);
                let s_max = to_screen([crop_rect.max.x, crop_rect.max.y]);
                let screen_crop_rect = Rect::from_min_max(s_min, s_max);

                // Darken surrounding regions outside crop
                let top_dim = Rect::from_min_max(canvas_rect.min, Pos2::new(canvas_rect.max.x, screen_crop_rect.min.y));
                let bottom_dim = Rect::from_min_max(Pos2::new(canvas_rect.min.x, screen_crop_rect.max.y), canvas_rect.max);
                let left_dim = Rect::from_min_max(Pos2::new(canvas_rect.min.x, screen_crop_rect.min.y), Pos2::new(screen_crop_rect.min.x, screen_crop_rect.max.y));
                let right_dim = Rect::from_min_max(Pos2::new(screen_crop_rect.max.x, screen_crop_rect.min.y), Pos2::new(canvas_rect.max.x, screen_crop_rect.max.y));

                for dim in [top_dim, bottom_dim, left_dim, right_dim] {
                    if dim.is_positive() {
                        painter.rect_filled(dim, Rounding::ZERO, Color32::from_black_alpha(140));
                    }
                }

                // Stroke crop boundary
                painter.rect_stroke(screen_crop_rect, Rounding::ZERO, Stroke::new(2.0_f32, Color32::from_rgb(53, 132, 228)));

                // Draw Corner Handles
                let corner_handle_r = 6.0_f32;
                let handle_fill = Color32::from_rgb(53, 132, 228);
                let handle_stroke = Stroke::new(2.0_f32, Color32::WHITE);
                for pt in [
                    screen_crop_rect.left_top(),
                    screen_crop_rect.right_top(),
                    screen_crop_rect.left_bottom(),
                    screen_crop_rect.right_bottom(),
                ] {
                    painter.circle_filled(pt, corner_handle_r, handle_fill);
                    painter.circle_stroke(pt, corner_handle_r, handle_stroke);
                }

                // Draw Attached Toolbar with Tick ('✔') and Cancel ('✕') buttons
                let bar_w = 84.0_f32;
                let bar_h = 36.0_f32;
                let mut bar_x = screen_crop_rect.max.x - bar_w;
                let mut bar_y = screen_crop_rect.max.y + 6.0;
                if bar_y + bar_h > canvas_rect.max.y {
                    bar_y = screen_crop_rect.max.y - bar_h - 6.0;
                }
                bar_x = bar_x.clamp(canvas_rect.min.x + 4.0, canvas_rect.max.x - bar_w - 4.0);
                bar_y = bar_y.clamp(canvas_rect.min.y + 4.0, canvas_rect.max.y - bar_h - 4.0);
                let bar_rect = Rect::from_min_size(Pos2::new(bar_x, bar_y), Vec2::new(bar_w, bar_h));
                let c_rect = Rect::from_center_size(Pos2::new(bar_rect.min.x + 20.0, bar_rect.center().y), Vec2::new(28.0, 28.0));
                let t_rect = Rect::from_center_size(Pos2::new(bar_rect.max.x - 20.0, bar_rect.center().y), Vec2::new(28.0, 28.0));

                painter.rect_filled(bar_rect, Rounding::same(18.0), Color32::from_rgb(32, 32, 40));
                painter.rect_stroke(bar_rect, Rounding::same(18.0), Stroke::new(1.0_f32, Color32::from_rgb(60, 60, 72)));

                let pointer_pos = ui.ctx().input(|i| i.pointer.hover_pos());
                let cancel_hov = pointer_pos.map_or(false, |p| c_rect.contains(p));
                let tick_hov = pointer_pos.map_or(false, |p| t_rect.contains(p));

                if cancel_hov || tick_hov {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }

                painter.circle_filled(c_rect.center(), 13.0, if cancel_hov { Color32::from_rgb(224, 27, 36) } else { Color32::from_rgb(50, 50, 60) });
                painter.text(c_rect.center(), egui::Align2::CENTER_CENTER, "✕", egui::FontId::proportional(14.0), Color32::WHITE);

                painter.circle_filled(t_rect.center(), 13.0, if tick_hov { Color32::from_rgb(58, 215, 142) } else { Color32::from_rgb(46, 194, 126) });
                painter.text(t_rect.center(), egui::Align2::CENTER_CENTER, "✔", egui::FontId::proportional(15.0), Color32::WHITE);
            }

            // 2.6 Draw 4-Point Perspective Quad Overlay and Handles if active
            let mut perspective_bar_rects: Option<(Rect, Rect, Rect)> = None;
            if let Some(corners) = self.perspective_corners {
                let s_pts: [Pos2; 4] = [
                    to_screen(corners[0]),
                    to_screen(corners[1]),
                    to_screen(corners[2]),
                    to_screen(corners[3]),
                ];
                let quad_stroke = Stroke::new(2.0_f32, Color32::from_rgb(46, 194, 126));
                painter.add(egui::Shape::closed_line(s_pts.to_vec(), quad_stroke));
                // Subtle internal perspective grid (thirds) for visual alignment
                for frac in [1.0_f32 / 3.0, 2.0 / 3.0] {
                    let top = s_pts[0].lerp(s_pts[1], frac);
                    let bot = s_pts[3].lerp(s_pts[2], frac);
                    let left = s_pts[0].lerp(s_pts[3], frac);
                    let right = s_pts[1].lerp(s_pts[2], frac);
                    let grid_stroke = Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(46, 194, 126, 110));
                    painter.line_segment([top, bot], grid_stroke);
                    painter.line_segment([left, right], grid_stroke);
                }

                let handle_r = 7.5_f32;
                let handle_fill = Color32::from_rgb(46, 194, 126);
                let handle_stroke = Stroke::new(2.0_f32, Color32::WHITE);
                for pt in s_pts {
                    painter.circle_filled(pt, handle_r, handle_fill);
                    painter.circle_stroke(pt, handle_r, handle_stroke);
                }

                let max_x_s = s_pts.iter().map(|p| p.x).fold(f32::MIN, f32::max);
                let max_y_s = s_pts.iter().map(|p| p.y).fold(f32::MIN, f32::max);
                let bar_w = 84.0_f32;
                let bar_h = 36.0_f32;
                let bar_x = (max_x_s - bar_w).clamp(canvas_rect.min.x + 4.0, canvas_rect.max.x - bar_w - 4.0);
                let mut bar_y = max_y_s + 8.0;
                if bar_y + bar_h > canvas_rect.max.y {
                    bar_y = max_y_s - bar_h - 8.0;
                }
                bar_y = bar_y.clamp(canvas_rect.min.y + 4.0, canvas_rect.max.y - bar_h - 4.0);
                let bar_rect = Rect::from_min_size(Pos2::new(bar_x, bar_y), Vec2::new(bar_w, bar_h));
                let c_rect = Rect::from_center_size(Pos2::new(bar_rect.min.x + 20.0, bar_rect.center().y), Vec2::new(28.0, 28.0));
                let t_rect = Rect::from_center_size(Pos2::new(bar_rect.max.x - 20.0, bar_rect.center().y), Vec2::new(28.0, 28.0));

                painter.rect_filled(bar_rect, Rounding::same(18.0), Color32::from_rgb(32, 32, 40));
                painter.rect_stroke(bar_rect, Rounding::same(18.0), Stroke::new(1.0_f32, Color32::from_rgb(60, 60, 72)));

                let pointer_pos = ui.ctx().input(|i| i.pointer.hover_pos());
                let cancel_hov = pointer_pos.map_or(false, |p| c_rect.contains(p));
                let tick_hov = pointer_pos.map_or(false, |p| t_rect.contains(p));
                if cancel_hov || tick_hov {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }

                painter.circle_filled(c_rect.center(), 13.0, if cancel_hov { Color32::from_rgb(224, 27, 36) } else { Color32::from_rgb(50, 50, 60) });
                painter.text(c_rect.center(), egui::Align2::CENTER_CENTER, "✕", egui::FontId::proportional(14.0), Color32::WHITE);
                painter.circle_filled(t_rect.center(), 13.0, if tick_hov { Color32::from_rgb(58, 215, 142) } else { Color32::from_rgb(46, 194, 126) });
                painter.text(t_rect.center(), egui::Align2::CENTER_CENTER, "✔", egui::FontId::proportional(15.0), Color32::WHITE);
                perspective_bar_rects = Some((bar_rect, c_rect, t_rect));
            }

            // 3. Handle Single Click placement (StepBadge, Inline Text, or Selection)
            if response.clicked() && !is_pan_active {
                if let Some(click_pos) = response.interact_pointer_pos() {
                    if canvas_rect.contains(click_pos) {
                        let img_x = ((click_pos.x - canvas_rect.min.x) / scale).clamp(0.0, img_w);
                        let img_y = ((click_pos.y - canvas_rect.min.y) / scale).clamp(0.0, img_h);

                        // If Crop mode and clicked attached tick or cancel buttons
                        if self.current_tool == ToolMode::Crop && self.crop_selection.is_some() {
                            let crop = self.crop_selection.unwrap();
                            let s_min = to_screen([crop.min.x, crop.min.y]);
                            let s_max = to_screen([crop.max.x, crop.max.y]);
                            let screen_crop_rect = Rect::from_min_max(s_min, s_max);

                            let bar_w = 84.0_f32;
                            let bar_h = 36.0_f32;
                            let mut bar_x = screen_crop_rect.max.x - bar_w;
                            let mut bar_y = screen_crop_rect.max.y + 6.0;
                            if bar_y + bar_h > canvas_rect.max.y {
                                bar_y = screen_crop_rect.max.y - bar_h - 6.0;
                            }
                            bar_x = bar_x.clamp(canvas_rect.min.x + 4.0, canvas_rect.max.x - bar_w - 4.0);
                            bar_y = bar_y.clamp(canvas_rect.min.y + 4.0, canvas_rect.max.y - bar_h - 4.0);
                            let bar_rect = Rect::from_min_size(Pos2::new(bar_x, bar_y), Vec2::new(bar_w, bar_h));
                            let c_rect = Rect::from_center_size(Pos2::new(bar_rect.min.x + 20.0, bar_rect.center().y), Vec2::new(28.0, 28.0));
                            let t_rect = Rect::from_center_size(Pos2::new(bar_rect.max.x - 20.0, bar_rect.center().y), Vec2::new(28.0, 28.0));

                            if c_rect.contains(click_pos) {
                                self.crop_selection = None;
                                return;
                            } else if t_rect.contains(click_pos) {
                                self.apply_crop();
                                return;
                            }
                        }

                        if let Some((_bar_rect, c_rect, t_rect)) = perspective_bar_rects {
                            if c_rect.contains(click_pos) {
                                self.perspective_corners = None;
                                if self.current_tool == ToolMode::PerspectiveCrop {
                                    self.current_tool = ToolMode::Select;
                                }
                                return;
                            } else if t_rect.contains(click_pos) {
                                self.apply_perspective_crop();
                                return;
                            }
                        }

                        if self.current_tool == ToolMode::ColorErase {
                            let px = (img_x as u32).min(self.base_image.width() - 1);
                            let py = (img_y as u32).min(self.base_image.height() - 1);
                            let target_pixel = *self.base_image.get_pixel(px, py);
                            self.save_snapshot_for_undo();
                            crate::rasterize::apply_color_erase(
                                &mut self.base_image,
                                target_pixel.0,
                                self.color_erase_tolerance,
                            );
                            self.texture = None;
                            self.set_status(format!(
                                "Cor [{}, {}, {}] apagada com tolerância {:.0}%",
                                target_pixel[0], target_pixel[1], target_pixel[2], self.color_erase_tolerance
                            ));
                        } else if self.current_tool == ToolMode::StepBadge {
                            self.commit_inline_text();
                            self.save_snapshot_for_undo();
                            self.scene.push_item(AnnotationItem::StepBadge {
                                pos: [img_x, img_y],
                                number: self.scene.next_badge_number,
                                color: self.current_color,
                                radius: (self.stroke_width * 3.5).max(14.0),
                            });
                            self.selected_item_index = Some(self.scene.items.len() - 1);
                            self.set_status(format!("Passo {} adicionado", self.scene.next_badge_number - 1));
                        } else if self.current_tool == ToolMode::Text {
                            self.commit_inline_text();
                            self.active_inline_text = Some(InlineTextState {
                                pos: [img_x, img_y],
                                text: String::new(),
                            });
                        } else if self.current_tool == ToolMode::Polygon && self.polygon_is_freeform {
                            self.polygon_freeform_points.push([img_x, img_y]);
                            self.set_status(format!("Vértice {} adicionado (duplo clique para fechar)", self.polygon_freeform_points.len()));
                        } else if self.current_tool == ToolMode::Select {
                            // First check if a handle of the currently selected item was clicked
                            let mut clicked_handle = false;
                            if let Some(sel_idx) = self.selected_item_index {
                                match self.scene.items.get(sel_idx) {
                                    Some(AnnotationItem::Arrow { start, end, .. }) => {
                                        let p_start = to_screen(*start);
                                        let p_end = to_screen(*end);
                                        let handle_click_dist = 14.0_f32;
                                        if click_pos.distance(p_start) <= handle_click_dist || click_pos.distance(p_end) <= handle_click_dist {
                                            clicked_handle = true;
                                        }
                                    }
                                    Some(AnnotationItem::Bezier { start, control, end, .. }) => {
                                        let p_start = to_screen(*start);
                                        let p_ctrl = to_screen(*control);
                                        let p_end = to_screen(*end);
                                        let handle_click_dist = 14.0_f32;
                                        if click_pos.distance(p_start) <= handle_click_dist
                                            || click_pos.distance(p_ctrl) <= handle_click_dist
                                            || click_pos.distance(p_end) <= handle_click_dist
                                        {
                                            clicked_handle = true;
                                        }
                                    }
                                    Some(AnnotationItem::Polygon { points, .. }) => {
                                        let handle_click_dist = 14.0_f32;
                                        for pt in points {
                                            if click_pos.distance(to_screen(*pt)) <= handle_click_dist {
                                                clicked_handle = true;
                                                break;
                                            }
                                        }
                                    }
                                    _ => {}
                                }
                            }

                            if !clicked_handle {
                                // Hit test items in reverse order
                                let mut found = None;
                                for (idx, item) in self.scene.items.iter().enumerate().rev() {
                                    let (b_min, b_max) = item.bounding_box();
                                    let pad = 8.0_f32;
                                    if img_x >= b_min[0] - pad && img_x <= b_max[0] + pad
                                        && img_y >= b_min[1] - pad && img_y <= b_max[1] + pad {
                                        found = Some(idx);
                                        break;
                                    }
                                }
                                self.selected_item_index = found;
                            }
                        }
                    }
                }
            }

            if response.double_clicked() && !is_pan_active && self.current_tool == ToolMode::Polygon && self.polygon_is_freeform {
                self.commit_freeform_polygon();
            }

            // 4. Render Active Inline Text Input directly on the Canvas
            let current_color_32 = self.color32();
            let text_font_size = (to_screen_size(self.stroke_width * 6.0)).max(20.0);
            let mut commit_text = false;

            if let Some(inline) = &mut self.active_inline_text {
                let screen_pos = to_screen(inline.pos);
                let area_rect = Rect::from_min_size(screen_pos, Vec2::new(260.0, 36.0));

                ui.allocate_new_ui(egui::UiBuilder::new().max_rect(area_rect), |ui| {
                    ui.visuals_mut().widgets.inactive.bg_fill = Color32::from_black_alpha(200);
                    ui.visuals_mut().widgets.hovered.bg_fill = Color32::from_black_alpha(230);
                    ui.visuals_mut().widgets.active.bg_fill = Color32::from_black_alpha(240);

                    let edit = egui::TextEdit::singleline(&mut inline.text)
                        .font(egui::FontId::proportional(text_font_size))
                        .text_color(current_color_32)
                        .hint_text("Digite aqui e tecle Enter...");

                    let output = ui.add(edit);
                    output.request_focus();

                    if output.lost_focus() || ctx.input(|i| i.key_pressed(egui::Key::Enter)) {
                        commit_text = true;
                    }
                });
            }

            if commit_text {
                self.commit_inline_text();
            }

            // 5. Handle Dragging (Shapes, Moving Selected Items, Resizing Arrows, Adjusting Crop, and Smudge Brush)
            let mut cropped_now = false;

            if !matches!(self.current_tool, ToolMode::StepBadge | ToolMode::Text | ToolMode::Pan) && !is_pan_active {
                if response.drag_started() {
                    if let Some(pos) = response.interact_pointer_pos() {
                        self.drag_start = Some(pos);
                        self.drag_current = Some(pos);
                        self.drag_mode = DragMode::None;

                        if self.current_tool == ToolMode::Smudge {
                            self.save_snapshot_for_undo();
                            self.smudge_carried_color = None;
                        } else if self.current_tool == ToolMode::Freehand || self.current_tool == ToolMode::FreehandHighlighter {
                            self.save_snapshot_for_undo();
                            let img_pos = [
                                ((pos.x - canvas_rect.min.x) / scale).clamp(0.0, img_w),
                                ((pos.y - canvas_rect.min.y) / scale).clamp(0.0, img_h),
                            ];
                            self.freehand_points = vec![img_pos];
                        } else if self.current_tool == ToolMode::Crop && self.crop_selection.is_some() {
                            let crop = self.crop_selection.unwrap();
                            let s_min = to_screen([crop.min.x, crop.min.y]);
                            let s_max = to_screen([crop.max.x, crop.max.y]);
                            let screen_rect = Rect::from_min_max(s_min, s_max);
                            let grab_d = 14.0_f32;

                            let bar_w = 84.0_f32;
                            let bar_h = 36.0_f32;
                            let mut bar_x = screen_rect.max.x - bar_w;
                            let mut bar_y = screen_rect.max.y + 6.0;
                            if bar_y + bar_h > canvas_rect.max.y {
                                bar_y = screen_rect.max.y - bar_h - 6.0;
                            }
                            bar_x = bar_x.clamp(canvas_rect.min.x + 4.0, canvas_rect.max.x - bar_w - 4.0);
                            bar_y = bar_y.clamp(canvas_rect.min.y + 4.0, canvas_rect.max.y - bar_h - 4.0);
                            let bar_rect = Rect::from_min_size(Pos2::new(bar_x, bar_y), Vec2::new(bar_w, bar_h));

                            if !bar_rect.contains(pos) {
                                if pos.distance(screen_rect.left_top()) <= grab_d {
                                    self.drag_mode = DragMode::AdjustCrop { handle: CropHandle::TopLeft };
                                } else if pos.distance(screen_rect.right_top()) <= grab_d {
                                    self.drag_mode = DragMode::AdjustCrop { handle: CropHandle::TopRight };
                                } else if pos.distance(screen_rect.left_bottom()) <= grab_d {
                                    self.drag_mode = DragMode::AdjustCrop { handle: CropHandle::BottomLeft };
                                } else if pos.distance(screen_rect.right_bottom()) <= grab_d {
                                    self.drag_mode = DragMode::AdjustCrop { handle: CropHandle::BottomRight };
                                } else if screen_rect.contains(pos) {
                                    self.drag_mode = DragMode::AdjustCrop { handle: CropHandle::Inside };
                                }
                            }
                        } else if self.current_tool == ToolMode::PerspectiveCrop {
                            let blocked_by_bar = perspective_bar_rects.map_or(false, |(bar_rect, _, _)| bar_rect.contains(pos));
                            if !blocked_by_bar {
                                if let Some(corners) = self.perspective_corners {
                                    let grab_d = 16.0_f32;
                                    for (idx, pt) in corners.iter().enumerate() {
                                        if pos.distance(to_screen(*pt)) <= grab_d {
                                            self.drag_mode = DragMode::MovePerspectiveCorner { corner_index: idx };
                                            break;
                                        }
                                    }
                                }
                            }
                        } else if self.current_tool == ToolMode::Select {
                            let mut handle_drag = None;
                            if let Some(sel_idx) = self.selected_item_index {
                                if let Some(item) = self.scene.items.get(sel_idx) {
                                    let grab_dist = 14.0_f32;
                                    match item {
                                        AnnotationItem::Arrow { start, end, .. } => {
                                            let p_start = to_screen(*start);
                                            let p_end = to_screen(*end);
                                            if pos.distance(p_start) <= grab_dist {
                                                handle_drag = Some(DragMode::ResizeArrow { item_index: sel_idx, handle: ArrowHandle::Start });
                                            } else if pos.distance(p_end) <= grab_dist {
                                                handle_drag = Some(DragMode::ResizeArrow { item_index: sel_idx, handle: ArrowHandle::End });
                                            }
                                        }
                                        AnnotationItem::Bezier { start, control, end, .. } => {
                                            let p_start = to_screen(*start);
                                            let p_ctrl = to_screen(*control);
                                            let p_end = to_screen(*end);
                                            if pos.distance(p_start) <= grab_dist {
                                                handle_drag = Some(DragMode::ResizeBezier { item_index: sel_idx, handle: BezierHandle::Start });
                                            } else if pos.distance(p_ctrl) <= grab_dist {
                                                handle_drag = Some(DragMode::ResizeBezier { item_index: sel_idx, handle: BezierHandle::Control });
                                            } else if pos.distance(p_end) <= grab_dist {
                                                handle_drag = Some(DragMode::ResizeBezier { item_index: sel_idx, handle: BezierHandle::End });
                                            }
                                        }
                                        AnnotationItem::Polygon { points, .. } => {
                                            for (v_idx, pt) in points.iter().enumerate() {
                                                if pos.distance(to_screen(*pt)) <= grab_dist {
                                                    handle_drag = Some(DragMode::MovePolygonVertex { item_index: sel_idx, vertex_index: v_idx });
                                                    break;
                                                }
                                            }
                                        }
                                        _ => {}
                                    }
                                }
                            }

                            if let Some(h) = handle_drag {
                                self.save_snapshot_for_undo();
                                self.drag_mode = h;
                            } else if self.selected_item_index.is_some() {
                                self.save_snapshot_for_undo();
                                self.drag_mode = DragMode::TranslateItem;
                            }
                        }
                    }
                }
                if response.dragged() && !is_pan_active {
                    if let Some(pos) = response.interact_pointer_pos() {
                        if self.current_tool == ToolMode::Smudge {
                            if let Some(prev_pos) = self.drag_current {
                                let unscale = |p: Pos2| -> [f32; 2] {
                                    [
                                        (p.x - canvas_rect.min.x) / scale,
                                        (p.y - canvas_rect.min.y) / scale,
                                    ]
                                };
                                let from = unscale(prev_pos);
                                let to = unscale(pos);
                                let brush_radius = (self.stroke_width * 3.0).max(10.0);
                                apply_smudge_step(
                                    &mut self.base_image,
                                    from,
                                    to,
                                    brush_radius,
                                    &mut self.smudge_carried_color,
                                );
                                self.texture = None;
                            }
                        } else if self.current_tool == ToolMode::Freehand || self.current_tool == ToolMode::FreehandHighlighter {
                            let img_pos = [
                                ((pos.x - canvas_rect.min.x) / scale).clamp(0.0, img_w),
                                ((pos.y - canvas_rect.min.y) / scale).clamp(0.0, img_h),
                            ];
                            if self.freehand_points.last().map_or(true, |last| {
                                let dx = last[0] - img_pos[0];
                                let dy = last[1] - img_pos[1];
                                (dx * dx + dy * dy) > 4.0
                            }) {
                                self.freehand_points.push(img_pos);
                            }
                        } else if self.current_tool == ToolMode::Crop {
                            if let (DragMode::AdjustCrop { handle }, Some(prev_pos)) = (self.drag_mode, self.drag_current) {
                                if let Some(mut crop) = self.crop_selection {
                                    let delta_x = (pos.x - prev_pos.x) / scale;
                                    let delta_y = (pos.y - prev_pos.y) / scale;
                                    let img_pos_x = ((pos.x - canvas_rect.min.x) / scale).clamp(0.0, img_w);
                                    let img_pos_y = ((pos.y - canvas_rect.min.y) / scale).clamp(0.0, img_h);

                                    match handle {
                                        CropHandle::TopLeft => {
                                            crop.min.x = img_pos_x.min(crop.max.x - 8.0);
                                            crop.min.y = img_pos_y.min(crop.max.y - 8.0);
                                        }
                                        CropHandle::TopRight => {
                                            crop.max.x = img_pos_x.max(crop.min.x + 8.0);
                                            crop.min.y = img_pos_y.min(crop.max.y - 8.0);
                                        }
                                        CropHandle::BottomLeft => {
                                            crop.min.x = img_pos_x.min(crop.max.x - 8.0);
                                            crop.max.y = img_pos_y.max(crop.min.y + 8.0);
                                        }
                                        CropHandle::BottomRight => {
                                            crop.max.x = img_pos_x.max(crop.min.x + 8.0);
                                            crop.max.y = img_pos_y.max(crop.min.y + 8.0);
                                        }
                                        CropHandle::Inside => {
                                            let w = crop.width();
                                            let h = crop.height();
                                            let new_min_x = (crop.min.x + delta_x).clamp(0.0, img_w - w);
                                            let new_min_y = (crop.min.y + delta_y).clamp(0.0, img_h - h);
                                            crop = Rect::from_min_size(Pos2::new(new_min_x, new_min_y), Vec2::new(w, h));
                                        }
                                    }
                                    self.crop_selection = Some(crop);
                                }
                            }
                        } else if self.current_tool == ToolMode::PerspectiveCrop {
                            if let DragMode::MovePerspectiveCorner { corner_index } = self.drag_mode {
                                if let Some(ref mut corners) = self.perspective_corners {
                                    let img_pos_x = ((pos.x - canvas_rect.min.x) / scale).clamp(0.0, img_w);
                                    let img_pos_y = ((pos.y - canvas_rect.min.y) / scale).clamp(0.0, img_h);
                                    if corner_index < 4 {
                                        corners[corner_index] = [img_pos_x, img_pos_y];
                                    }
                                }
                            }
                        } else if self.current_tool == ToolMode::Select {
                            match self.drag_mode {
                                DragMode::ResizeArrow { item_index, handle } => {
                                    let img_pos = [
                                        ((pos.x - canvas_rect.min.x) / scale).clamp(0.0, img_w),
                                        ((pos.y - canvas_rect.min.y) / scale).clamp(0.0, img_h),
                                    ];
                                    if let Some(AnnotationItem::Arrow { start, end, .. }) = self.scene.items.get_mut(item_index) {
                                        match handle {
                                            ArrowHandle::Start => *start = img_pos,
                                            ArrowHandle::End => *end = img_pos,
                                        }
                                    }
                                }
                                DragMode::ResizeBezier { item_index, handle } => {
                                    let img_pos = [
                                        ((pos.x - canvas_rect.min.x) / scale).clamp(0.0, img_w),
                                        ((pos.y - canvas_rect.min.y) / scale).clamp(0.0, img_h),
                                    ];
                                    if let Some(AnnotationItem::Bezier { start, control, end, .. }) = self.scene.items.get_mut(item_index) {
                                        match handle {
                                            BezierHandle::Start => *start = img_pos,
                                            BezierHandle::Control => *control = img_pos,
                                            BezierHandle::End => *end = img_pos,
                                        }
                                    }
                                }
                                DragMode::MovePolygonVertex { item_index, vertex_index } => {
                                    let img_pos = [
                                        ((pos.x - canvas_rect.min.x) / scale).clamp(0.0, img_w),
                                        ((pos.y - canvas_rect.min.y) / scale).clamp(0.0, img_h),
                                    ];
                                    if let Some(AnnotationItem::Polygon { points, .. }) = self.scene.items.get_mut(item_index) {
                                        if vertex_index < points.len() {
                                            points[vertex_index] = img_pos;
                                        }
                                    }
                                }
                                DragMode::TranslateItem => {
                                    if let (Some(prev_pos), Some(sel_idx)) = (self.drag_current, self.selected_item_index) {
                                        if let Some(item) = self.scene.items.get_mut(sel_idx) {
                                            let delta_x = (pos.x - prev_pos.x) / scale;
                                            let delta_y = (pos.y - prev_pos.y) / scale;
                                            item.translate([delta_x, delta_y]);
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }
                        self.drag_current = Some(pos);
                    }
                }
                if response.drag_stopped() && !is_pan_active {
                    if self.current_tool == ToolMode::Smudge {
                        self.smudge_carried_color = None;
                        self.drag_start = None;
                        self.drag_current = None;
                        self.drag_mode = DragMode::None;
                        self.set_status("Smudge aplicado");
                    } else if self.current_tool == ToolMode::Freehand || self.current_tool == ToolMode::FreehandHighlighter {
                        if self.freehand_points.len() >= 2 {
                            let is_highlighter = self.current_tool == ToolMode::FreehandHighlighter;
                            let raw_pts = std::mem::take(&mut self.freehand_points);
                            let smoothed_pts = if self.freehand_smoothing {
                                crate::smooth::smooth_stroke(&raw_pts, self.freehand_smooth_intensity)
                            } else {
                                raw_pts
                            };
                            let width = if is_highlighter { self.stroke_width.max(18.0) } else { self.stroke_width };
                            let col = if is_highlighter {
                                [self.current_color[0], self.current_color[1], self.current_color[2], 100]
                            } else {
                                self.current_color
                            };
                            self.scene.push_item(AnnotationItem::Freehand {
                                points: smoothed_pts,
                                color: col,
                                width,
                                is_highlighter,
                            });
                            self.selected_item_index = Some(self.scene.items.len() - 1);
                            self.set_status(if is_highlighter { "Grifo livre adicionado" } else { "Desenho livre adicionado" });
                        } else {
                            self.freehand_points.clear();
                        }
                        self.drag_start = None;
                        self.drag_current = None;
                        self.drag_mode = DragMode::None;
                    } else if self.current_tool == ToolMode::Select {
                        self.drag_start = None;
                        self.drag_current = None;
                        self.drag_mode = DragMode::None;
                    } else if self.current_tool == ToolMode::Crop && matches!(self.drag_mode, DragMode::AdjustCrop { .. }) {
                        self.drag_start = None;
                        self.drag_current = None;
                        self.drag_mode = DragMode::None;
                    } else if self.current_tool == ToolMode::PerspectiveCrop {
                        self.drag_start = None;
                        self.drag_current = None;
                        self.drag_mode = DragMode::None;
                    } else if let (Some(start), Some(end)) = (self.drag_start.take(), self.drag_current.take()) {
                        self.drag_mode = DragMode::None;
                        let unscale = |p: Pos2| -> Pos2 {
                            Pos2::new(
                                (p.x - canvas_rect.min.x) / scale,
                                (p.y - canvas_rect.min.y) / scale,
                            )
                        };
                        cropped_now = self.finish_current_shape(
                            unscale(start),
                            unscale(end),
                            Rect::from_min_size(Pos2::ZERO, Vec2::new(img_w, img_h)),
                            is_ctrl,
                        );
                    }
                }
            }

            if cropped_now {
                ctx.request_repaint();
                return;
            }

            // Draw active preview while dragging shapes
            if !is_pan_active {
                if let (Some(start), Some(mut curr)) = (self.drag_start, self.drag_current) {
                if is_ctrl && matches!(self.current_tool, ToolMode::Rectangle | ToolMode::Polygon | ToolMode::Ellipse | ToolMode::Crop) {
                    let dx = curr.x - start.x;
                    let dy = curr.y - start.y;
                    let size = dx.abs().max(dy.abs());
                    curr = Pos2::new(start.x + dx.signum() * size, start.y + dy.signum() * size);
                }

                let stroke = Stroke::new(to_screen_size(self.stroke_width), self.color32());
                match self.current_tool {
                    ToolMode::Freehand => {
                        if self.freehand_points.len() >= 2 {
                            let screen_points: Vec<Pos2> = self.freehand_points.iter().map(|p| to_screen(*p)).collect();
                            painter.add(egui::Shape::line(screen_points, stroke));
                        }
                    }
                    ToolMode::FreehandHighlighter => {
                        if self.freehand_points.len() >= 2 {
                            let screen_points: Vec<Pos2> = self.freehand_points.iter().map(|p| to_screen(*p)).collect();
                            let hl_col = Color32::from_rgba_unmultiplied(self.current_color[0], self.current_color[1], self.current_color[2], 100);
                            let hl_stroke = Stroke::new(to_screen_size(self.stroke_width.max(18.0)), hl_col);
                            painter.add(egui::Shape::line(screen_points, hl_stroke));
                        }
                    }
                    ToolMode::Arrow => {
                        painter.line_segment([start, curr], stroke);
                        let dir = (curr - start).normalized();
                        let head_len = to_screen_size(self.stroke_width * 4.0).max(12.0);
                        if (curr - start).length() > 4.0 {
                            let normal = Vec2::new(-dir.y, dir.x);
                            let h1 = curr - dir * head_len + normal * (head_len * 0.5);
                            let h2 = curr - dir * head_len - normal * (head_len * 0.5);
                            painter.line_segment([curr, h1], stroke);
                            painter.line_segment([curr, h2], stroke);
                        }
                    }
                    ToolMode::Bezier => {
                        painter.line_segment([start, curr], stroke);
                        let mid = Pos2::new((start.x + curr.x) / 2.0, (start.y + curr.y) / 2.0);
                        let dx = curr.x - start.x;
                        let dy = curr.y - start.y;
                        let ctrl = Pos2::new(mid.x - dy * 0.25, mid.y + dx * 0.25);
                        let pts: Vec<Pos2> = (0..=30).map(|i| {
                            let t = i as f32 / 30.0;
                            let u = 1.0 - t;
                            let x = u * u * start.x + 2.0 * u * t * ctrl.x + t * t * curr.x;
                            let y = u * u * start.y + 2.0 * u * t * ctrl.y + t * t * curr.y;
                            Pos2::new(x, y)
                        }).collect();
                        painter.add(egui::Shape::line(pts, stroke));
                    }
                    ToolMode::Rectangle | ToolMode::Crop => {
                        let r = Rect::from_two_pos(start, curr);
                        painter.rect_stroke(r, Rounding::same(3.0), stroke);
                    }
                    ToolMode::Polygon => {
                        if self.polygon_sides == 4 {
                            let r = Rect::from_two_pos(start, curr);
                            painter.rect_stroke(r, Rounding::same(3.0), stroke);
                        } else {
                            let cx = (start.x + curr.x) / 2.0;
                            let cy = (start.y + curr.y) / 2.0;
                            let mut rx = ((curr.x - start.x).abs() / 2.0).max(1.0);
                            let mut ry = ((curr.y - start.y).abs() / 2.0).max(1.0);
                            if is_ctrl {
                                let r = rx.min(ry);
                                rx = r;
                                ry = r;
                            }
                            let sides = self.polygon_sides.clamp(3, 16);
                            let mut pts: Vec<Pos2> = (0..sides)
                                .map(|i| {
                                    let theta = -std::f32::consts::FRAC_PI_2 + (i as f32 / sides as f32) * std::f32::consts::TAU;
                                    Pos2::new(cx + rx * theta.cos(), cy + ry * theta.sin())
                                })
                                .collect();
                            pts.push(pts[0]);
                            painter.add(egui::Shape::line(pts, stroke));
                        }
                    }
                    ToolMode::Highlight => {
                        let r = Rect::from_two_pos(start, curr);
                        let highlight_col = Color32::from_rgba_unmultiplied(
                            self.current_color[0],
                            self.current_color[1],
                            self.current_color[2],
                            100,
                        );
                        painter.rect_filled(r, Rounding::ZERO, highlight_col);
                        painter.rect_stroke(r, Rounding::ZERO, Stroke::new(1.0_f32, self.color32()));
                    }
                    ToolMode::Ellipse => {
                        let cx = (start.x + curr.x) / 2.0;
                        let cy = (start.y + curr.y) / 2.0;
                        let rx = ((curr.x - start.x).abs() / 2.0).max(1.0);
                        let ry = ((curr.y - start.y).abs() / 2.0).max(1.0);
                        let points: Vec<Pos2> = (0..=48)
                            .map(|i| {
                                let theta = (i as f32) * std::f32::consts::TAU / 48.0;
                                Pos2::new(cx + rx * theta.cos(), cy + ry * theta.sin())
                            })
                            .collect();
                        painter.add(egui::Shape::line(points, stroke));
                    }
                    ToolMode::Blur | ToolMode::Pixelate => {
                        let r = Rect::from_two_pos(start, curr);
                        painter.rect_filled(r, Rounding::same(3.0), Color32::from_black_alpha(100));
                        painter.rect_stroke(r, Rounding::same(3.0), Stroke::new(1.0_f32, Color32::WHITE));
                    }
                    ToolMode::Smudge => {
                        let brush_radius_screen = to_screen_size((self.stroke_width * 3.0).max(10.0));
                        painter.circle_stroke(curr, brush_radius_screen, Stroke::new(1.5_f32, Color32::from_white_alpha(200)));
                    }
                    _ => {}
                }
            }
            }

            // Draw active freeform polygon vertices and lines
            if self.current_tool == ToolMode::Polygon && self.polygon_is_freeform && !self.polygon_freeform_points.is_empty() {
                let screen_pts: Vec<Pos2> = self.polygon_freeform_points.iter().map(|p| to_screen(*p)).collect();
                let preview_stroke = Stroke::new(to_screen_size(self.stroke_width), self.color32());
                if screen_pts.len() >= 2 {
                    painter.add(egui::Shape::line(screen_pts.clone(), preview_stroke));
                }
                for pt in screen_pts {
                    painter.circle_filled(pt, 4.0, Color32::from_rgb(53, 132, 228));
                    painter.circle_stroke(pt, 4.0, Stroke::new(1.5_f32, Color32::WHITE));
                }
            }

            // 6. Live Loupe (Magnifier) & Color Picker with Strict Bounds Checking
            if self.show_loupe {
                if let Some(cursor_pos) = response.hover_pos() {
                    if canvas_rect.contains(cursor_pos) {
                        let w = self.base_image.width();
                        let h = self.base_image.height();
                        if w > 0 && h > 0 {
                            let pixel_x = ((cursor_pos.x - canvas_rect.min.x) / scale).clamp(0.0, (w - 1) as f32) as u32;
                            let pixel_y = ((cursor_pos.y - canvas_rect.min.y) / scale).clamp(0.0, (h - 1) as f32) as u32;

                            if pixel_x < w && pixel_y < h {
                                let px = self.base_image.get_pixel(pixel_x, pixel_y);
                                let hex_code = format!("#{:02X}{:02X}{:02X}", px[0], px[1], px[2]);
                                let rgb_code = format!("rgb({}, {}, {})", px[0], px[1], px[2]);

                                let loupe_size = 92.0;
                                let offset_x = if cursor_pos.x + 20.0 + loupe_size > viewport_rect.max.x {
                                    -loupe_size - 20.0
                                } else {
                                    20.0
                                };
                                let offset_y = if cursor_pos.y + 20.0 + loupe_size + 30.0 > viewport_rect.max.y {
                                    -loupe_size - 30.0
                                } else {
                                    20.0
                                };
                                let loupe_pos = Pos2::new(
                                    (cursor_pos.x + offset_x).clamp(viewport_rect.min.x + 10.0, viewport_rect.max.x - loupe_size - 10.0),
                                    (cursor_pos.y + offset_y).clamp(viewport_rect.min.y + 10.0, viewport_rect.max.y - loupe_size - 40.0),
                                );
                                let loupe_rect = Rect::from_min_size(loupe_pos, Vec2::splat(loupe_size));

                                painter.rect_filled(loupe_rect, Rounding::same(10.0), Color32::from_black_alpha(230));
                                painter.rect_stroke(loupe_rect, Rounding::same(10.0), Stroke::new(1.5_f32, Color32::WHITE));

                                let pixel_color = Color32::from_rgb(px[0], px[1], px[2]);
                                painter.circle_filled(loupe_rect.center(), 12.0, pixel_color);
                                painter.circle_stroke(loupe_rect.center(), 12.0, Stroke::new(1.0_f32, Color32::WHITE));

                                let text_pos = if loupe_rect.max.y + 28.0 > viewport_rect.max.y {
                                    Pos2::new(loupe_rect.min.x + 6.0, loupe_rect.min.y - 24.0)
                                } else {
                                    Pos2::new(loupe_rect.min.x + 6.0, loupe_rect.max.y + 4.0)
                                };
                                painter.text(
                                    text_pos,
                                    egui::Align2::LEFT_TOP,
                                    format!("{}\n{}", hex_code, rgb_code),
                                    egui::FontId::monospace(10.0),
                                    Color32::WHITE,
                                );
                            }
                        }
                    }
                }
            }
        });

        // 6. Settings Modal (Global Shortcuts Configuration and Conflict Detection)
        if self.show_settings_modal {
            let mut close_modal = false;
            egui::Window::new("⚙ Configurações de Atalhos")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.set_width(480.0);
                    ui.heading("Atalhos do Ambiente de Trabalho (DE)");
                    ui.add_space(8.0);

                    egui::ScrollArea::vertical().max_height(480.0).show(ui, |ui| {
                        // 1. Screenshot Shortcut (Fullscreen)
                        ui.label(egui::RichText::new("🖥️ Atalho para Captura de Tela Cheia:").strong());
                        ui.horizontal(|ui| {
                            let is_rec = self.recording_shortcut_target == Some(ShortcutTarget::Screenshot);
                            let btn_label = if is_rec {
                                "🔴 Pressione as teclas... (Enter confirma, Esc descarta)"
                            } else {
                                "🎹 Pressionar Teclas para Definir"
                            };
                            let btn = egui::Button::new(
                                egui::RichText::new(btn_label)
                                    .color(if is_rec { Color32::from_rgb(255, 120, 0) } else { Color32::WHITE })
                                    .strong(),
                            )
                            .fill(if is_rec { Color32::from_rgb(70, 30, 20) } else { Color32::from_rgb(53, 132, 228) })
                            .rounding(Rounding::same(6.0));

                            if ui.add(btn).clicked() {
                                if is_rec {
                                    self.recording_shortcut_target = None;
                                } else {
                                    self.recording_shortcut_target = Some(ShortcutTarget::Screenshot);
                                }
                            }

                            let response = ui.text_edit_singleline(&mut self.candidate_shortcut);
                            if response.changed() {
                                self.shortcut_conflict = crate::shortcuts::ShortcutManager::detect_conflict(&self.candidate_shortcut)
                                    .map(|c| format!("⚠️ Conflito com: {} ({})", c.key, c.description));
                            }
                        });

                        ui.add_space(2.0);
                        if let Some(ref conflict) = self.shortcut_conflict {
                            ui.colored_label(Color32::from_rgb(224, 27, 36), conflict);
                        } else {
                            ui.colored_label(Color32::from_rgb(46, 194, 126), "✔ Nenhum conflito detectado");
                        }

                        ui.add_space(4.0);
                        ui.label(egui::RichText::new("Predefinições comuns para Tela Cheia:").italics());
                        ui.horizontal_wrapped(|ui| {
                            let mut quick_btn = |label: &str| {
                                if ui.button(label).clicked() {
                                    self.candidate_shortcut = label.to_string();
                                    self.shortcut_conflict = crate::shortcuts::ShortcutManager::detect_conflict(&self.candidate_shortcut)
                                        .map(|c| format!("⚠️ Conflito com: {} ({})", c.key, c.description));
                                }
                            };
                            quick_btn("Print");
                            quick_btn("Ctrl+Print");
                            quick_btn("<Ctrl>Print");
                            quick_btn("<Super><Shift>S");
                        });

                        ui.add_space(10.0);
                        ui.separator();
                        ui.add_space(6.0);

                        // 2. Active Window Shortcut
                        ui.label(egui::RichText::new("🪟 Atalho para Captura de Janela Ativa:").strong());
                        ui.horizontal(|ui| {
                            let is_rec = self.recording_shortcut_target == Some(ShortcutTarget::ActiveWindow);
                            let btn_label = if is_rec {
                                "🔴 Pressione as teclas... (Enter confirma, Esc descarta)"
                            } else {
                                "🎹 Pressionar Teclas para Definir"
                            };
                            let btn = egui::Button::new(
                                egui::RichText::new(btn_label)
                                    .color(if is_rec { Color32::from_rgb(255, 120, 0) } else { Color32::WHITE })
                                    .strong(),
                            )
                            .fill(if is_rec { Color32::from_rgb(70, 30, 20) } else { Color32::from_rgb(53, 132, 228) })
                            .rounding(Rounding::same(6.0));

                            if ui.add(btn).clicked() {
                                if is_rec {
                                    self.recording_shortcut_target = None;
                                } else {
                                    self.recording_shortcut_target = Some(ShortcutTarget::ActiveWindow);
                                }
                            }

                            let response_win = ui.text_edit_singleline(&mut self.candidate_window_shortcut);
                            if response_win.changed() {
                                self.window_shortcut_conflict = crate::shortcuts::ShortcutManager::detect_conflict(&self.candidate_window_shortcut)
                                    .map(|c| format!("⚠️ Conflito com: {} ({})", c.key, c.description));
                            }
                        });

                        ui.add_space(2.0);
                        if let Some(ref conflict) = self.window_shortcut_conflict {
                            ui.colored_label(Color32::from_rgb(224, 27, 36), conflict);
                        } else {
                            ui.colored_label(Color32::from_rgb(46, 194, 126), "✔ Nenhum conflito detectado");
                        }

                        ui.add_space(4.0);
                        ui.label(egui::RichText::new("Predefinições comuns para Janela Ativa:").italics());
                        ui.horizontal_wrapped(|ui| {
                            let mut quick_btn = |label: &str| {
                                if ui.button(label).clicked() {
                                    self.candidate_window_shortcut = label.to_string();
                                    self.window_shortcut_conflict = crate::shortcuts::ShortcutManager::detect_conflict(&self.candidate_window_shortcut)
                                        .map(|c| format!("⚠️ Conflito com: {} ({})", c.key, c.description));
                                }
                            };
                            quick_btn("<Alt>Print");
                            quick_btn("Alt+Print");
                            quick_btn("<Super><Alt>Print");
                        });

                        ui.add_space(10.0);
                        ui.separator();
                        ui.add_space(6.0);

                        // 3. Region Shortcut (Parte da Tela)
                        ui.label(egui::RichText::new("📸 Atalho para Captura de Parte da Tela (Região):").strong());
                        ui.horizontal(|ui| {
                            let is_rec = self.recording_shortcut_target == Some(ShortcutTarget::Region);
                            let btn_label = if is_rec {
                                "🔴 Pressione as teclas... (Enter confirma, Esc descarta)"
                            } else {
                                "🎹 Pressionar Teclas para Definir"
                            };
                            let btn = egui::Button::new(
                                egui::RichText::new(btn_label)
                                    .color(if is_rec { Color32::from_rgb(255, 120, 0) } else { Color32::WHITE })
                                    .strong(),
                            )
                            .fill(if is_rec { Color32::from_rgb(70, 30, 20) } else { Color32::from_rgb(53, 132, 228) })
                            .rounding(Rounding::same(6.0));

                            if ui.add(btn).clicked() {
                                if is_rec {
                                    self.recording_shortcut_target = None;
                                } else {
                                    self.recording_shortcut_target = Some(ShortcutTarget::Region);
                                }
                            }

                            let response_reg = ui.text_edit_singleline(&mut self.candidate_region_shortcut);
                            if response_reg.changed() {
                                self.region_shortcut_conflict = crate::shortcuts::ShortcutManager::detect_conflict(&self.candidate_region_shortcut)
                                    .map(|c| format!("⚠️ Conflito com: {} ({})", c.key, c.description));
                            }
                        });

                        ui.add_space(2.0);
                        if let Some(ref conflict) = self.region_shortcut_conflict {
                            ui.colored_label(Color32::from_rgb(224, 27, 36), conflict);
                        } else {
                            ui.colored_label(Color32::from_rgb(46, 194, 126), "✔ Nenhum conflito detectado");
                        }

                        ui.add_space(4.0);
                        ui.label(egui::RichText::new("Predefinições comuns para Parte da Tela:").italics());
                        ui.horizontal_wrapped(|ui| {
                            let mut quick_btn = |label: &str| {
                                if ui.button(label).clicked() {
                                    self.candidate_region_shortcut = label.to_string();
                                    self.region_shortcut_conflict = crate::shortcuts::ShortcutManager::detect_conflict(&self.candidate_region_shortcut)
                                        .map(|c| format!("⚠️ Conflito com: {} ({})", c.key, c.description));
                                }
                            };
                            quick_btn("<Shift>Print");
                            quick_btn("Shift+Print");
                            quick_btn("<Ctrl><Shift>Print");
                        });

                        ui.add_space(10.0);
                        ui.separator();
                        ui.add_space(6.0);

                        // 4. Screen Recording Shortcut
                        ui.label(egui::RichText::new("🎥 Atalho para Iniciar / Parar Gravação de Vídeo:").strong());
                        ui.horizontal(|ui| {
                            let is_rec = self.recording_shortcut_target == Some(ShortcutTarget::ScreenRecord);
                            let btn_label = if is_rec {
                                "🔴 Pressione as teclas... (Enter confirma, Esc descarta)"
                            } else {
                                "🎹 Pressionar Teclas para Definir"
                            };
                            let btn = egui::Button::new(
                                egui::RichText::new(btn_label)
                                    .color(if is_rec { Color32::from_rgb(255, 120, 0) } else { Color32::WHITE })
                                    .strong(),
                            )
                            .fill(if is_rec { Color32::from_rgb(70, 30, 20) } else { Color32::from_rgb(46, 194, 126) })
                            .rounding(Rounding::same(6.0));

                            if ui.add(btn).clicked() {
                                if is_rec {
                                    self.recording_shortcut_target = None;
                                } else {
                                    self.recording_shortcut_target = Some(ShortcutTarget::ScreenRecord);
                                }
                            }

                            let response_rec = ui.text_edit_singleline(&mut self.candidate_record_shortcut);
                            if response_rec.changed() {
                                self.record_shortcut_conflict = crate::shortcuts::ShortcutManager::detect_conflict(&self.candidate_record_shortcut)
                                    .map(|c| format!("⚠️ Conflito com: {} ({})", c.key, c.description));
                            }
                        });

                        ui.add_space(2.0);
                        if let Some(ref conflict) = self.record_shortcut_conflict {
                            ui.colored_label(Color32::from_rgb(224, 27, 36), conflict);
                        } else {
                            ui.colored_label(Color32::from_rgb(46, 194, 126), "✔ Nenhum conflito detectado");
                        }

                        if self.recording_shortcut_target.is_some() {
                            ui.add_space(6.0);
                            ui.colored_label(
                                Color32::from_rgb(255, 120, 0),
                                "👉 Pressione no teclado a combinação desejada. Tecle ENTER para confirmar ou ESC para cancelar.",
                            );
                        }

                        ui.add_space(4.0);
                        ui.label(egui::RichText::new("Predefinições comuns para Gravação:").italics());
                        ui.horizontal_wrapped(|ui| {
                            let mut quick_btn = |label: &str| {
                                if ui.button(label).clicked() {
                                    self.candidate_record_shortcut = label.to_string();
                                    self.record_shortcut_conflict = crate::shortcuts::ShortcutManager::detect_conflict(&self.candidate_record_shortcut)
                                        .map(|c| format!("⚠️ Conflito com: {} ({})", c.key, c.description));
                                }
                            };
                            quick_btn("<Ctrl><Shift>R");
                            quick_btn("<Ctrl>Print");
                            quick_btn("<Super><Alt>R");
                            quick_btn("<Control><Alt>v");
                        });
                    });

                    ui.add_space(14.0);
                    ui.separator();
                    ui.horizontal(|ui| {
                        if ui.button(egui::RichText::new("Salvar Atalhos").strong()).clicked() {
                            let mut ok = true;
                            if let Err(e) = crate::shortcuts::ShortcutManager::set_binding(&self.candidate_shortcut) {
                                self.set_status(format!("Erro ao definir atalho de captura: {}", e));
                                ok = false;
                            }
                            if let Err(e) = crate::shortcuts::ShortcutManager::set_window_binding(&self.candidate_window_shortcut) {
                                self.set_status(format!("Erro ao definir atalho de janela: {}", e));
                                ok = false;
                            }
                            if let Err(e) = crate::shortcuts::ShortcutManager::set_region_binding(&self.candidate_region_shortcut) {
                                self.set_status(format!("Erro ao definir atalho de trecho: {}", e));
                                ok = false;
                            }
                            if let Err(e) = crate::shortcuts::ShortcutManager::set_record_binding(&self.candidate_record_shortcut) {
                                self.set_status(format!("Erro ao definir atalho de gravação: {}", e));
                                ok = false;
                            }
                            if ok {
                                self.set_status("Atalhos atualizados com sucesso!");
                                close_modal = true;
                            }
                        }
                        if ui.button("🔄 Atualizações").clicked() {
                            if let Ok(exe) = std::env::current_exe() {
                                let _ = std::process::Command::new(exe).args(["update", "--gui"]).spawn();
                            }
                        }
                        if ui.button("Fechar").clicked() {
                            close_modal = true;
                        }
                    });
                });

            if close_modal {
                self.show_settings_modal = false;
            }
        }
    }
}

pub fn run_editor(
    image: RgbaImage,
    pin_sender: Option<Sender<RgbaImage>>,
    mode: crate::capture::CaptureMode,
) -> Result<(), eframe::Error> {
    let width = (image.width() as f32).clamp(700.0, 1600.0) + 220.0; // Extra room for layers panel
    let height = (image.height() as f32).clamp(500.0, 1000.0) + 100.0;

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("BenderShot")
        .with_app_id("bendershot")
        .with_inner_size([width, height])
        .with_min_inner_size([700.0, 480.0]);
    if let Some(icon) = crate::ui::load_app_icon() {
        viewport = viewport.with_icon(icon);
    }

    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    let (ipc_tx, ipc_rx) = std::sync::mpsc::channel();
    let ipc_guard = crate::ipc::start_editor_ipc_listener(ipc_tx);

    eframe::run_native(
        "bendershot",
        options,
        Box::new(move |_cc| Ok(Box::new(EditorApp::with_ipc(image, pin_sender, mode, Some(ipc_rx), ipc_guard)))),
    )
}

pub fn run_video_editor(video_path: std::path::PathBuf) -> Result<(), eframe::Error> {
    let duration_ms = crate::video::VideoExporter::probe_video_duration(&video_path).unwrap_or(5000);
    let initial_frame = crate::video::VideoExporter::extract_frame_at(&video_path, 0)
        .unwrap_or_else(|_| RgbaImage::new(1280, 720));

    let width = (initial_frame.width() as f32).clamp(700.0, 1600.0) + 220.0;
    let height = (initial_frame.height() as f32).clamp(500.0, 1000.0) + 160.0;

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("BenderShot - Editor de Vídeo")
        .with_app_id("bendershot")
        .with_inner_size([width, height])
        .with_min_inner_size([750.0, 520.0]);
    if let Some(icon) = crate::ui::load_app_icon() {
        viewport = viewport.with_icon(icon);
    }

    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    let (ipc_tx, ipc_rx) = std::sync::mpsc::channel();
    let ipc_guard = crate::ipc::start_editor_ipc_listener(ipc_tx);

    eframe::run_native(
        "bendershot",
        options,
        Box::new(move |_cc| {
            let mut app = EditorApp::with_ipc(initial_frame, None, crate::capture::CaptureMode::Fullscreen, Some(ipc_rx), ipc_guard);
            app.video_source_path = Some(video_path.clone());
            app.video_duration_ms = duration_ms;
            app.current_time_ms = 0;
            if let Some(tab) = app.tabs.get_mut(0) {
                tab.video_source_path = Some(video_path);
                tab.video_duration_ms = duration_ms;
                tab.title = format!("🎬 {}", tab.timestamp_str);
            }
            // Pre-extract frames in background (ffmpeg runs once) so playback doesn't spawn ffmpeg per frame
            let dir = std::env::temp_dir().join(format!("bendershot-frames-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            if std::fs::create_dir_all(&dir).is_ok() {
                let pattern = dir.join("f%05d.jpg");
                let spawned = std::process::Command::new(crate::video::ScreenRecorder::ffmpeg_bin())
                    .args([
                        "-y", "-loglevel", "error",
                        "-i", app.video_source_path.as_ref().and_then(|p| p.to_str()).unwrap_or_default(),
                        "-vf", &format!("fps={}", PLAYBACK_FPS),
                        "-q:v", "6",
                        pattern.to_str().unwrap_or_default(),
                    ])
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .spawn();
                if spawned.is_ok() {
                    app.frame_cache_dir = Some(dir);
                }
            }
            Ok(Box::new(app))
        }),
    )
}


const PLAYBACK_FPS: u64 = 10;
