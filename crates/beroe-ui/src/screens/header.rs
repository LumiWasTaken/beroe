use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

use beroe_backend::{InputEvent, KeyCode, PointerButton};
use beroe_models::{AppAction, AuthSession, ImageType};

use super::keyboard::{
    ease_out_cubic, step_focus_progress, FontWeight, QuadStyle, RequestedImageTracker,
    ScreenCanvas, TextAlign, TextStyle, TvColors, UiColor, UiRect, LOGICAL_WIDTH,
};

pub const HEADER_HEIGHT: f32 = 96.0;
pub const HEADER_SIDE_PADDING: f32 = 64.0;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum HeaderTabId {
    Home,
    Favorites,
    Library,
    Custom(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeaderTabItem {
    pub id: HeaderTabId,
    pub label: String,
}

impl HeaderTabItem {
    pub fn new(id: HeaderTabId, label: impl Into<String>) -> Self {
        Self {
            id,
            label: label.into(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeaderFocusSlot {
    BackButton,
    Tab(usize),
    SearchButton,
    UserAvatar,
    SettingsButton,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HeaderEvent {
    Ignored,
    Consumed,
    NavigateBack,
    SelectTab(HeaderTabId),
    OpenSearch,
    OpenUserMenu,
    OpenSettings,
    FocusContentBelow,
}

#[derive(Clone, Debug)]
struct PositionedSlot {
    slot: HeaderFocusSlot,
    rect: UiRect,
}

#[derive(Clone, Debug, Default)]
struct LocalTzData {
    transitions: Vec<(i64, i32)>,
    fallback_offset_sec: i32,
}

impl LocalTzData {
    fn offset_seconds_at(&self, unix_sec: i64) -> i32 {
        let idx = self.transitions.partition_point(|(ts, _)| *ts <= unix_sec);
        if idx == 0 {
            self.fallback_offset_sec
        } else {
            self.transitions[idx - 1].1
        }
    }
}

fn read_be_u32(bytes: &[u8], pos: usize) -> Option<u32> {
    Some(u32::from_be_bytes(
        bytes.get(pos..pos + 4)?.try_into().ok()?,
    ))
}

fn read_be_i32(bytes: &[u8], pos: usize) -> Option<i32> {
    Some(i32::from_be_bytes(
        bytes.get(pos..pos + 4)?.try_into().ok()?,
    ))
}

fn read_be_i64(bytes: &[u8], pos: usize) -> Option<i64> {
    Some(i64::from_be_bytes(
        bytes.get(pos..pos + 8)?.try_into().ok()?,
    ))
}

fn parse_tzif_block(bytes: &[u8], header_offset: usize, wide_times: bool) -> Option<LocalTzData> {
    if bytes.get(header_offset..header_offset + 4)? != b"TZif" {
        return None;
    }
    let tzh_ttisutcnt = read_be_u32(bytes, header_offset + 20)? as usize;
    let tzh_ttisstdcnt = read_be_u32(bytes, header_offset + 24)? as usize;
    let tzh_leapcnt = read_be_u32(bytes, header_offset + 28)? as usize;
    let tzh_timecnt = read_be_u32(bytes, header_offset + 32)? as usize;
    let tzh_typecnt = read_be_u32(bytes, header_offset + 36)? as usize;
    let tzh_charcnt = read_be_u32(bytes, header_offset + 40)? as usize;

    if tzh_typecnt == 0 {
        return None;
    }

    let time_size = if wide_times { 8usize } else { 4usize };
    let times_start = header_offset + 44;
    let types_start = times_start.checked_add(tzh_timecnt.checked_mul(time_size)?)?;
    let ttinfo_start = types_start.checked_add(tzh_timecnt)?;
    let block_end = ttinfo_start
        .checked_add(tzh_typecnt.checked_mul(6)?)?
        .checked_add(tzh_charcnt)?
        .checked_add(tzh_leapcnt.checked_mul(time_size + 4)?)?
        .checked_add(tzh_ttisstdcnt)?
        .checked_add(tzh_ttisutcnt)?;
    if block_end > bytes.len() {
        return None;
    }

    let mut utoffs = Vec::with_capacity(tzh_typecnt);
    let mut non_dst_default = None;
    for i in 0..tzh_typecnt {
        let base = ttinfo_start + i * 6;
        let utoff = read_be_i32(bytes, base)?;
        if *bytes.get(base + 4)? == 0 && non_dst_default.is_none() {
            non_dst_default = Some(utoff);
        }
        utoffs.push(utoff);
    }
    let fallback_offset_sec = non_dst_default
        .or_else(|| utoffs.first().copied())
        .unwrap_or(0);

    let mut transitions = Vec::with_capacity(tzh_timecnt);
    for i in 0..tzh_timecnt {
        let ts = if wide_times {
            read_be_i64(bytes, times_start + i * 8)?
        } else {
            i64::from(read_be_i32(bytes, times_start + i * 4)?)
        };
        let type_idx = *bytes.get(types_start + i)? as usize;
        transitions.push((ts, *utoffs.get(type_idx)?));
    }

    Some(LocalTzData {
        transitions,
        fallback_offset_sec,
    })
}

fn load_system_tz() -> LocalTzData {
    static CACHED_TZ: OnceLock<LocalTzData> = OnceLock::new();
    CACHED_TZ
        .get_or_init(|| {
            if let Ok(bytes) = std::fs::read("/etc/localtime") {
                if bytes.len() >= 44 && &bytes[0..4] == b"TZif" {
                    // TZif v2+ appends a 64-bit block immediately after the 32-bit v1 block.
                    if matches!(bytes[4], b'2' | b'3' | b'4') {
                        if let (
                            Some(utcnt),
                            Some(stdcnt),
                            Some(leapcnt),
                            Some(timecnt),
                            Some(typecnt),
                            Some(charcnt),
                        ) = (
                            read_be_u32(&bytes, 20),
                            read_be_u32(&bytes, 24),
                            read_be_u32(&bytes, 28),
                            read_be_u32(&bytes, 32),
                            read_be_u32(&bytes, 36),
                            read_be_u32(&bytes, 40),
                        ) {
                            let v2_offset = 44usize
                                + (timecnt as usize) * 5
                                + (typecnt as usize) * 6
                                + (charcnt as usize)
                                + (leapcnt as usize) * 8
                                + (stdcnt as usize)
                                + (utcnt as usize);
                            if let Some(parsed_v2) = parse_tzif_block(&bytes, v2_offset, true) {
                                return parsed_v2;
                            }
                        }
                    }
                    if let Some(parsed_v1) = parse_tzif_block(&bytes, 0, false) {
                        return parsed_v1;
                    }
                }
            }
            LocalTzData::default()
        })
        .clone()
}

#[cfg(any(
    all(unix, target_pointer_width = "64"),
    all(
        target_os = "linux",
        any(target_env = "gnu", target_env = "uclibc"),
        target_pointer_width = "32"
    )
))]
fn unix_localtime_hm(unix_sec: i64) -> Option<(u8, u8)> {
    use std::ffi::{c_int, c_long};

    #[repr(C)]
    struct RawTm {
        tm_sec: c_int,
        tm_min: c_int,
        tm_hour: c_int,
        tm_mday: c_int,
        tm_mon: c_int,
        tm_year: c_int,
        tm_wday: c_int,
        tm_yday: c_int,
        tm_isdst: c_int,
        _ext: [usize; 8],
    }

    extern "C" {
        fn localtime_r(timep: *const c_long, result: *mut RawTm) -> *mut RawTm;
    }

    let raw_time = c_long::try_from(unix_sec).ok()?;
    let mut tm = RawTm {
        tm_sec: 0,
        tm_min: 0,
        tm_hour: 0,
        tm_mday: 0,
        tm_mon: 0,
        tm_year: 0,
        tm_wday: 0,
        tm_yday: 0,
        tm_isdst: 0,
        _ext: [0; 8],
    };
    // SAFETY: `raw_time` and `tm` are aligned stack locals; `_ext` reserves trailing space for libc `tm_gmtoff` + `tm_zone`.
    let out = unsafe { localtime_r(&raw_time, &mut tm) };
    if out.is_null() {
        return None;
    }
    let hours = u8::try_from(tm.tm_hour.rem_euclid(24)).ok()?;
    let minutes = u8::try_from(tm.tm_min.rem_euclid(60)).ok()?;
    Some((hours, minutes))
}

#[cfg(not(any(
    all(unix, target_pointer_width = "64"),
    all(
        target_os = "linux",
        any(target_env = "gnu", target_env = "uclibc"),
        target_pointer_width = "32"
    )
)))]
fn unix_localtime_hm(_unix_sec: i64) -> Option<(u8, u8)> {
    None
}

/// Resolve local 24-hour `(hour, minute)` via `localtime_r` on Unix with `/etc/localtime` TZif fallback.
pub fn local_24h_hm_at(unix_sec: i64) -> (u8, u8) {
    if let Some(hm) = unix_localtime_hm(unix_sec) {
        return hm;
    }
    let offset_sec = i64::from(load_system_tz().offset_seconds_at(unix_sec));
    let local_sec = (unix_sec + offset_sec).rem_euclid(86_400);
    let hours = ((local_sec / 3_600) % 24) as u8;
    let minutes = ((local_sec % 3_600) / 60) as u8;
    (hours, minutes)
}

pub fn current_24h_clock_hm() -> (u8, u8) {
    let unix_sec = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    local_24h_hm_at(unix_sec)
}

pub const BRAND_LOGO_CACHE_KEY: &str = "__brand_logo__";
pub const BRAND_MARK_CACHE_KEY: &str = "__beroe_brand_mark_64";

pub fn paint_beroe_brand_mark(canvas: &mut dyn ScreenCanvas, rect: UiRect) {
    if canvas.draw_image(rect, BRAND_LOGO_CACHE_KEY, 0.0, 1.0) {
        return;
    }

    // Transparent-interior vector fallback for non-GL DrawCommandList tests.
    let (cx, cy) = rect.center();
    let (w, h) = (rect.w, rect.h);
    let dome_w = w * 0.72;
    let dome_h = h * 0.76;
    let wall = (w * 0.13).max(2.4);
    let dome_rect = UiRect::new(cx - dome_w * 0.5, cy - dome_h * 0.5, dome_w, dome_h);
    canvas.draw_quad(
        dome_rect,
        QuadStyle::solid(UiColor::TRANSPARENT, dome_w * 0.46).with_border(wall, TvColors::ACCENT),
    );
    let crown_w = dome_w * 0.74;
    let crown_h = wall * 1.05;
    canvas.draw_quad(
        UiRect::new(cx - crown_w * 0.5, dome_rect.y, crown_w, crown_h),
        QuadStyle::solid(TvColors::BRAND_VIOLET, crown_h * 0.5),
    );

    let play_slices: [(f32, f32, f32); 3] =
        [(-0.08, 0.30, 0.25), (0.01, 0.20, 0.55), (0.09, 0.10, 0.85)];
    for (ox, hf, t) in play_slices {
        let sh = h * hf;
        let sw = (w * 0.10).max(2.0);
        let col = TvColors::BRAND_VIOLET.lerp(TvColors::ACCENT, t);
        canvas.draw_quad(
            UiRect::new(cx + ox * w - sw * 0.5, cy + h * 0.03 - sh * 0.5, sw, sh),
            QuadStyle::solid(col, sw * 0.48),
        );
    }
}

#[inline]
pub fn paint_jellyfin_brand_mark(canvas: &mut dyn ScreenCanvas, rect: UiRect) {
    paint_beroe_brand_mark(canvas, rect);
}

fn paint_back_icon(canvas: &mut dyn ScreenCanvas, center: (f32, f32), color: UiColor) {
    let (cx, cy) = center;
    canvas.draw_quad(
        UiRect::new(cx - 8.0, cy - 1.5, 17.0, 3.0),
        QuadStyle::solid(color, 1.5),
    );
    for step in 0..4 {
        let s = step as f32 * 2.2;
        canvas.draw_quad(
            UiRect::new(cx - 8.5 + s, cy - 1.5 - s, 3.2, 3.2),
            QuadStyle::solid(color, 1.5),
        );
        canvas.draw_quad(
            UiRect::new(cx - 8.5 + s, cy - 1.5 + s, 3.2, 3.2),
            QuadStyle::solid(color, 1.5),
        );
    }
}

fn paint_search_icon(canvas: &mut dyn ScreenCanvas, center: (f32, f32), color: UiColor) {
    let (cx, cy) = center;
    canvas.draw_quad(
        UiRect::new(cx - 9.5, cy - 9.5, 15.0, 15.0),
        QuadStyle::solid(UiColor::TRANSPARENT, 7.5).with_border(2.6, color),
    );
    for step in 0..4 {
        let off = 3.5 + step as f32 * 2.0;
        canvas.draw_quad(
            UiRect::new(cx + off - 1.5, cy + off - 1.5, 3.2, 3.2),
            QuadStyle::solid(color, 1.5),
        );
    }
}

fn paint_settings_gear_icon(canvas: &mut dyn ScreenCanvas, center: (f32, f32), color: UiColor) {
    let (cx, cy) = center;
    let offsets: [(f32, f32); 8] = [
        (0.0, -9.0),
        (0.0, 9.0),
        (-9.0, 0.0),
        (9.0, 0.0),
        (-6.4, -6.4),
        (6.4, -6.4),
        (-6.4, 6.4),
        (6.4, 6.4),
    ];
    for (ox, oy) in offsets {
        canvas.draw_quad(
            UiRect::new(cx + ox - 2.2, cy + oy - 2.2, 4.4, 4.4),
            QuadStyle::solid(color, 1.6),
        );
    }
    canvas.draw_quad(
        UiRect::new(cx - 7.5, cy - 7.5, 15.0, 15.0),
        QuadStyle::solid(UiColor::TRANSPARENT, 7.5).with_border(3.2, color),
    );
}

fn paint_icon_slot(
    canvas: &mut dyn ScreenCanvas,
    rect: UiRect,
    focused: bool,
    eased: f32,
    icon_fn: fn(&mut dyn ScreenCanvas, (f32, f32), UiColor),
) {
    if focused {
        canvas.draw_quad(
            rect,
            QuadStyle::solid(TvColors::ICON_HALO, 24.0)
                .with_border(2.0, TvColors::ACCENT.with_alpha(eased)),
        );
    }
    let color = if focused {
        TvColors::ACCENT
    } else {
        TvColors::TEXT_SECONDARY
    };
    icon_fn(canvas, rect.center(), color);
}

#[derive(Clone, Debug)]
pub struct TopHeaderBar {
    title: String,
    show_back_button: bool,
    tabs: Vec<HeaderTabItem>,
    active_tab: HeaderTabId,
    focused_slot: HeaderFocusSlot,
    focus_anim: f32,
    username: String,
    user_id: Option<String>,
    user_avatar_tag: Option<String>,
    server_scope: Option<String>,
    server_name: Option<String>,
    clock_hm: (u8, u8),
    clock_override: Option<(u8, u8)>,
    clock_refresh_accum: f32,
    requested_images: RequestedImageTracker,
}

impl Default for TopHeaderBar {
    fn default() -> Self {
        Self::new_home()
    }
}

impl TopHeaderBar {
    fn with_config(
        title: String,
        show_back_button: bool,
        tabs: Vec<HeaderTabItem>,
        active_tab: HeaderTabId,
    ) -> Self {
        Self {
            title,
            show_back_button,
            tabs,
            active_tab,
            focused_slot: HeaderFocusSlot::Tab(0),
            focus_anim: 1.0,
            username: "User".to_string(),
            user_id: None,
            user_avatar_tag: None,
            server_scope: None,
            server_name: None,
            clock_hm: current_24h_clock_hm(),
            clock_override: None,
            clock_refresh_accum: 0.0,
            requested_images: RequestedImageTracker::with_capacity(16),
        }
    }

    pub fn new_home() -> Self {
        Self::with_config(
            "Beroe".to_string(),
            false,
            vec![
                HeaderTabItem::new(HeaderTabId::Home, "Home"),
                HeaderTabItem::new(HeaderTabId::Favorites, "Favorites"),
                HeaderTabItem::new(HeaderTabId::Library, "Library"),
            ],
            HeaderTabId::Home,
        )
    }

    pub fn new_library(title: impl Into<String>) -> Self {
        let name = title.into();
        let tabs = vec![
            HeaderTabItem::new(HeaderTabId::Library, name.clone()),
            HeaderTabItem::new(HeaderTabId::Home, "Home"),
            HeaderTabItem::new(HeaderTabId::Favorites, "Favorites"),
        ];
        Self::with_config(name, true, tabs, HeaderTabId::Library)
    }

    pub fn set_session(&mut self, session: Option<&AuthSession>) {
        match session {
            Some(sess) => {
                let next_scope = if !sess.server_id.trim().is_empty() {
                    Some(sess.server_id.trim().to_string())
                } else {
                    let clean_url = sess.server_url.trim().trim_end_matches('/');
                    (!clean_url.is_empty()).then(|| clean_url.to_string())
                };
                if self.user_id.as_deref() != Some(sess.user_id.as_str())
                    || self.user_avatar_tag != sess.primary_image_tag
                    || self.server_scope != next_scope
                {
                    self.requested_images.clear();
                }
                self.username = if sess.username.is_empty() {
                    "User".to_string()
                } else {
                    sess.username.clone()
                };
                self.user_id = Some(sess.user_id.clone());
                self.user_avatar_tag = sess.primary_image_tag.clone();
                self.server_scope = next_scope;
                let clean_srv = sess.server_name.trim();
                self.server_name = (!clean_srv.is_empty()).then(|| clean_srv.to_string());
            }
            None => {
                self.username = "User".to_string();
                self.user_id = None;
                self.user_avatar_tag = None;
                self.server_scope = None;
                self.server_name = None;
                self.requested_images.clear();
            }
        }
    }

    pub fn username(&self) -> &str {
        &self.username
    }

    pub fn server_name(&self) -> Option<&str> {
        self.server_name.as_deref()
    }

    pub fn avatar_rect(&self, y_offset: f32) -> Option<UiRect> {
        self.layout_slots(y_offset)
            .into_iter()
            .find(|s| s.slot == HeaderFocusSlot::UserAvatar)
            .map(|s| s.rect)
    }

    pub fn set_title(&mut self, title: impl Into<String>) {
        self.title = title.into();
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    pub fn set_show_back_button(&mut self, show: bool) {
        self.show_back_button = show;
        if !show && self.focused_slot == HeaderFocusSlot::BackButton {
            self.focused_slot = if self.tabs.is_empty() {
                HeaderFocusSlot::SearchButton
            } else {
                HeaderFocusSlot::Tab(0)
            };
        }
    }

    pub fn set_tabs(&mut self, tabs: Vec<HeaderTabItem>, active: HeaderTabId) {
        self.tabs = tabs;
        self.active_tab = active;
        if let HeaderFocusSlot::Tab(idx) = self.focused_slot {
            if idx >= self.tabs.len() {
                self.focused_slot = if self.tabs.is_empty() {
                    HeaderFocusSlot::SearchButton
                } else {
                    HeaderFocusSlot::Tab(0)
                };
            }
        }
    }

    pub fn active_tab(&self) -> &HeaderTabId {
        &self.active_tab
    }

    pub fn set_active_tab(&mut self, tab: HeaderTabId) {
        if let Some(idx) = self.tabs.iter().position(|t| t.id == tab) {
            self.focused_slot = HeaderFocusSlot::Tab(idx);
        }
        self.active_tab = tab;
    }

    pub const fn focused_slot(&self) -> HeaderFocusSlot {
        self.focused_slot
    }

    pub fn set_focused_slot(&mut self, slot: HeaderFocusSlot) {
        self.focused_slot = slot;
        self.focus_anim = 0.35;
    }

    pub fn set_clock_override(&mut self, hm: Option<(u8, u8)>) {
        self.clock_override = hm;
        self.clock_hm = match hm {
            Some(pinned) => (pinned.0 % 24, pinned.1 % 60),
            None => current_24h_clock_hm(),
        };
    }

    pub fn formatted_clock(&self) -> String {
        let (h, m) = self.clock_override.unwrap_or(self.clock_hm);
        format!("{h:02}:{m:02}")
    }

    pub fn user_avatar_cache_key(&self) -> Option<String> {
        let uid = self.user_id.as_deref().filter(|s| !s.is_empty())?;
        let tag = self.user_avatar_tag.as_deref().filter(|s| !s.is_empty())?;
        match self.server_scope.as_deref().filter(|s| !s.is_empty()) {
            Some(scope) => Some(format!("user:{scope}:{uid}:Primary:{tag}:w96")),
            None => Some(format!("user:{uid}:Primary:{tag}:w96")),
        }
    }

    pub fn clear_requested_images(&mut self) {
        self.requested_images.clear();
    }

    pub fn sync_resident_images<F: FnMut(&str) -> bool>(&mut self, keep: F) {
        self.requested_images.retain(keep);
    }

    pub fn take_pending_image_requests(&mut self) -> Vec<AppAction> {
        let mut actions = Vec::new();
        if let (Some(uid), Some(tag), Some(cache_key)) = (
            self.user_id.clone(),
            self.user_avatar_tag.clone(),
            self.user_avatar_cache_key(),
        ) {
            if self.requested_images.mark_if_new(&cache_key) {
                actions.push(AppAction::RequestImage {
                    cache_key,
                    item_id: uid,
                    image_type: ImageType::Primary,
                    tag: Some(tag),
                    max_width: 96,
                    max_height: Some(96),
                });
            }
        }
        actions
    }

    #[inline]
    pub fn is_animating(&self, has_focus: bool) -> bool {
        let target = if has_focus { 1.0 } else { 0.0 };
        (self.focus_anim - target).abs() > 0.005
    }

    pub fn tick(&mut self, dt_sec: f32, has_focus: bool) {
        self.focus_anim = step_focus_progress(self.focus_anim, has_focus, dt_sec);
        if self.clock_override.is_none() && dt_sec > 0.0 {
            self.clock_refresh_accum += dt_sec;
            if self.clock_refresh_accum >= 5.0 {
                self.clock_refresh_accum = 0.0;
                self.clock_hm = current_24h_clock_hm();
            }
        }
    }

    fn ordered_slots(&self) -> Vec<HeaderFocusSlot> {
        let mut slots = Vec::with_capacity(self.tabs.len() + 4);
        if self.show_back_button {
            slots.push(HeaderFocusSlot::BackButton);
        }
        for i in 0..self.tabs.len() {
            slots.push(HeaderFocusSlot::Tab(i));
        }
        slots.push(HeaderFocusSlot::SearchButton);
        slots.push(HeaderFocusSlot::SettingsButton);
        slots.push(HeaderFocusSlot::UserAvatar);
        slots
    }

    fn layout_slots(&self, y_offset: f32) -> Vec<PositionedSlot> {
        let cy = y_offset + HEADER_HEIGHT * 0.5;
        let mut out = Vec::with_capacity(self.tabs.len() + 4);

        if self.show_back_button {
            out.push(PositionedSlot {
                slot: HeaderFocusSlot::BackButton,
                rect: UiRect::new(HEADER_SIDE_PADDING, cy - 24.0, 48.0, 48.0),
            });
        }

        let tab_gap = 18.0;
        let tab_widths: Vec<f32> = self
            .tabs
            .iter()
            .map(|t| ((t.label.chars().count() as f32) * 11.2 + 40.0).clamp(96.0, 320.0))
            .collect();
        let total_tabs_w: f32 =
            tab_widths.iter().sum::<f32>() + tab_gap * (self.tabs.len().saturating_sub(1) as f32);
        let mut tab_x = (LOGICAL_WIDTH - total_tabs_w) * 0.5;
        for (i, w) in tab_widths.into_iter().enumerate() {
            out.push(PositionedSlot {
                slot: HeaderFocusSlot::Tab(i),
                rect: UiRect::new(tab_x, cy - 23.0, w, 46.0),
            });
            tab_x += w + tab_gap;
        }

        let clock_w = 82.0;
        let right_edge = LOGICAL_WIDTH - HEADER_SIDE_PADDING - clock_w - 18.0;
        let avatar_rect = UiRect::new(right_edge - 46.0, cy - 23.0, 46.0, 46.0);
        let settings_rect = UiRect::new(avatar_rect.x - 14.0 - 48.0, cy - 24.0, 48.0, 48.0);
        let search_rect = UiRect::new(settings_rect.x - 12.0 - 48.0, cy - 24.0, 48.0, 48.0);

        out.push(PositionedSlot {
            slot: HeaderFocusSlot::SearchButton,
            rect: search_rect,
        });
        out.push(PositionedSlot {
            slot: HeaderFocusSlot::SettingsButton,
            rect: settings_rect,
        });
        out.push(PositionedSlot {
            slot: HeaderFocusSlot::UserAvatar,
            rect: avatar_rect,
        });
        out
    }

    fn activate_slot(&mut self, slot: HeaderFocusSlot) -> HeaderEvent {
        match slot {
            HeaderFocusSlot::BackButton => HeaderEvent::NavigateBack,
            HeaderFocusSlot::Tab(idx) => {
                if let Some(tab) = self.tabs.get(idx).cloned() {
                    self.active_tab = tab.id.clone();
                    HeaderEvent::SelectTab(tab.id)
                } else {
                    HeaderEvent::Consumed
                }
            }
            HeaderFocusSlot::SearchButton => HeaderEvent::OpenSearch,
            HeaderFocusSlot::SettingsButton => HeaderEvent::OpenSettings,
            HeaderFocusSlot::UserAvatar => HeaderEvent::OpenUserMenu,
        }
    }

    pub fn hit_test(&self, x: f32, y: f32, y_offset: f32) -> Option<HeaderFocusSlot> {
        let bar_rect = UiRect::new(0.0, y_offset, LOGICAL_WIDTH, HEADER_HEIGHT);
        if !bar_rect.contains(x, y) {
            return None;
        }
        self.layout_slots(y_offset)
            .into_iter()
            .find(|s| s.rect.contains(x, y))
            .map(|s| s.slot)
    }

    pub fn handle_input(&mut self, event: &InputEvent, y_offset: f32) -> HeaderEvent {
        let slots = self.ordered_slots();
        if !slots.contains(&self.focused_slot) {
            if let Some(first) = slots.first().copied() {
                self.focused_slot = first;
            }
        }

        match event {
            InputEvent::KeyDown { key, .. } => match key {
                KeyCode::Left => {
                    if let Some(pos) = slots.iter().position(|s| *s == self.focused_slot) {
                        if pos > 0 {
                            self.focused_slot = slots[pos - 1];
                            self.focus_anim = 0.25;
                        }
                    }
                    HeaderEvent::Consumed
                }
                KeyCode::Right => {
                    if let Some(pos) = slots.iter().position(|s| *s == self.focused_slot) {
                        if pos + 1 < slots.len() {
                            self.focused_slot = slots[pos + 1];
                            self.focus_anim = 0.25;
                        }
                    }
                    HeaderEvent::Consumed
                }
                KeyCode::Down => HeaderEvent::FocusContentBelow,
                KeyCode::Up => HeaderEvent::Consumed,
                KeyCode::Back if self.show_back_button => HeaderEvent::NavigateBack,
                KeyCode::Search => HeaderEvent::OpenSearch,
                KeyCode::Ok => self.activate_slot(self.focused_slot),
                _ => HeaderEvent::Ignored,
            },
            InputEvent::PointerMove { x, y, .. } => {
                if let Some(hit) = self.hit_test(*x, *y, y_offset) {
                    if self.focused_slot != hit {
                        self.focused_slot = hit;
                        self.focus_anim = 0.35;
                    }
                    HeaderEvent::Consumed
                } else {
                    HeaderEvent::Ignored
                }
            }
            InputEvent::PointerDown {
                x,
                y,
                button: PointerButton::Primary,
            } => {
                if let Some(hit) = self.hit_test(*x, *y, y_offset) {
                    self.focused_slot = hit;
                    self.focus_anim = 1.0;
                    self.activate_slot(hit)
                } else {
                    HeaderEvent::Ignored
                }
            }
            InputEvent::PointerDown {
                button: PointerButton::Back,
                ..
            } if self.show_back_button => HeaderEvent::NavigateBack,
            _ => HeaderEvent::Ignored,
        }
    }

    pub fn render(&self, canvas: &mut dyn ScreenCanvas, y_offset: f32, has_focus: bool) {
        let header_rect = UiRect::new(0.0, y_offset, LOGICAL_WIDTH, HEADER_HEIGHT);
        if header_rect.bottom() < 0.0 || header_rect.y > 1080.0 {
            return;
        }

        // Pass 1: coalesce all header SDF quads into one SDF batch.
        canvas.draw_gradient(
            header_rect,
            UiColor::rgba(16, 16, 16, 185),
            UiColor::rgba(16, 16, 16, 0),
            true,
            0.0,
        );

        let cy = y_offset + HEADER_HEIGHT * 0.5;
        let eased = ease_out_cubic(self.focus_anim);
        let positioned = self.layout_slots(y_offset);

        let mut brand_x = HEADER_SIDE_PADDING;
        if self.show_back_button {
            if let Some(back_pos) = positioned
                .iter()
                .find(|p| p.slot == HeaderFocusSlot::BackButton)
            {
                let focused = has_focus && self.focused_slot == HeaderFocusSlot::BackButton;
                paint_icon_slot(canvas, back_pos.rect, focused, eased, paint_back_icon);
                brand_x = back_pos.rect.right() + 14.0;
            }
        }

        for (idx, tab) in self.tabs.iter().enumerate() {
            let Some(pos) = positioned
                .iter()
                .find(|p| p.slot == HeaderFocusSlot::Tab(idx))
            else {
                continue;
            };
            let is_active = tab.id == self.active_tab;
            let is_focused = has_focus && self.focused_slot == HeaderFocusSlot::Tab(idx);

            if is_focused {
                canvas.draw_quad(
                    pos.rect,
                    QuadStyle::solid(TvColors::ICON_HALO, 23.0)
                        .with_border(2.0, TvColors::ACCENT.with_alpha(eased)),
                );
            }
            if is_active {
                let (tcx, _) = pos.rect.center();
                let indicator_w = (pos.rect.w - 30.0).max(28.0);
                canvas.draw_quad(
                    UiRect::new(
                        tcx - indicator_w * 0.5,
                        pos.rect.bottom() - 3.0,
                        indicator_w,
                        3.0,
                    ),
                    QuadStyle::solid(TvColors::ACCENT, 1.5),
                );
            }
        }

        let mut avatar_slot_rect: Option<UiRect> = None;
        for item in &positioned {
            match item.slot {
                HeaderFocusSlot::SearchButton => {
                    let focused = has_focus && self.focused_slot == HeaderFocusSlot::SearchButton;
                    paint_icon_slot(canvas, item.rect, focused, eased, paint_search_icon);
                }
                HeaderFocusSlot::SettingsButton => {
                    let focused = has_focus && self.focused_slot == HeaderFocusSlot::SettingsButton;
                    paint_icon_slot(canvas, item.rect, focused, eased, paint_settings_gear_icon);
                }
                HeaderFocusSlot::UserAvatar => {
                    let focused = has_focus && self.focused_slot == HeaderFocusSlot::UserAvatar;
                    let avatar_fill = TvColors::procedural_card_color(&self.username);
                    let border_col = if focused {
                        TvColors::ACCENT
                    } else {
                        TvColors::DIVIDER
                    };
                    if focused {
                        canvas.draw_quad(
                            item.rect.expand(5.0, 5.0),
                            QuadStyle::solid(TvColors::ICON_HALO, 28.0),
                        );
                    }
                    canvas.draw_quad(
                        item.rect,
                        QuadStyle::solid(avatar_fill, 23.0)
                            .with_border(if focused { 3.0 } else { 1.5 }, border_col),
                    );
                    avatar_slot_rect = Some(item.rect);
                }
                _ => {}
            }
        }

        // Pass 2: brand mark texture and optional resident user avatar texture.
        let mark_rect = UiRect::new(brand_x, cy - 19.0, 38.0, 38.0);
        paint_beroe_brand_mark(canvas, mark_rect);

        let avatar_resident = match (avatar_slot_rect, self.user_avatar_cache_key()) {
            (Some(rect), Some(key)) => canvas.draw_image(rect, &key, 23.0, 1.0),
            _ => false,
        };

        // Pass 3: coalesce all header text into one glyph-atlas batch.
        let title_x = mark_rect.right() + 12.0;
        let next_slot_left = positioned
            .iter()
            .find(|p| p.slot != HeaderFocusSlot::BackButton)
            .map_or(LOGICAL_WIDTH - HEADER_SIDE_PADDING, |p| p.rect.x);
        let available_title_w = (next_slot_left - 16.0 - title_x).min(340.0);
        if available_title_w >= 24.0 {
            canvas.draw_text(
                (title_x, cy - 15.0),
                &self.title,
                TextStyle::new(25.0, TvColors::TEXT_PRIMARY, FontWeight::Bold)
                    .with_max_width(available_title_w),
            );
        }

        for (idx, tab) in self.tabs.iter().enumerate() {
            let Some(pos) = positioned
                .iter()
                .find(|p| p.slot == HeaderFocusSlot::Tab(idx))
            else {
                continue;
            };
            let is_active = tab.id == self.active_tab;
            let is_focused = has_focus && self.focused_slot == HeaderFocusSlot::Tab(idx);
            let text_col = if is_focused {
                TvColors::ACCENT
            } else if is_active {
                TvColors::TEXT_PRIMARY
            } else {
                TvColors::TEXT_SECONDARY
            };
            let weight = if is_active || is_focused {
                FontWeight::Bold
            } else {
                FontWeight::Medium
            };
            let (tcx, tcy) = pos.rect.center();
            canvas.draw_text(
                (tcx, tcy - 12.0),
                &tab.label,
                TextStyle::new(20.0, text_col, weight)
                    .with_align(TextAlign::Center)
                    .with_max_width((pos.rect.w - 24.0).max(48.0)),
            );
        }

        if let (Some(rect), false) = (avatar_slot_rect, avatar_resident) {
            let initial: String = self
                .username
                .chars()
                .next()
                .unwrap_or('U')
                .to_uppercase()
                .collect();
            let (acx, acy) = rect.center();
            canvas.draw_text(
                (acx, acy - 12.0),
                &initial,
                TextStyle::new(19.0, TvColors::TEXT_PRIMARY, FontWeight::Bold)
                    .with_align(TextAlign::Center),
            );
        }

        let clock_str = self.formatted_clock();
        canvas.draw_text(
            (LOGICAL_WIDTH - HEADER_SIDE_PADDING, cy - 13.0),
            &clock_str,
            TextStyle::new(22.0, TvColors::TEXT_PRIMARY, FontWeight::Medium)
                .with_align(TextAlign::Right),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::super::keyboard::{DrawCommand, DrawCommandList};
    use super::*;

    const fn key_down(key: KeyCode) -> InputEvent {
        InputEvent::KeyDown { key, repeat: false }
    }

    #[test]
    fn header_navigates_tabs_and_right_actions_and_formats_24h_clock() {
        let mut header = TopHeaderBar::new_home();
        header.set_clock_override(Some((21, 5)));
        assert_eq!(header.formatted_clock(), "21:05");

        assert_eq!(header.focused_slot(), HeaderFocusSlot::Tab(0));
        assert_eq!(
            header.handle_input(&key_down(KeyCode::Right), 0.0),
            HeaderEvent::Consumed
        );
        assert_eq!(
            header.handle_input(&key_down(KeyCode::Ok), 0.0),
            HeaderEvent::SelectTab(HeaderTabId::Favorites)
        );
        assert_eq!(header.active_tab(), &HeaderTabId::Favorites);

        let _ = header.handle_input(&key_down(KeyCode::Right), 0.0);
        let _ = header.handle_input(&key_down(KeyCode::Right), 0.0);
        assert_eq!(header.focused_slot(), HeaderFocusSlot::SearchButton);
        assert_eq!(
            header.handle_input(&key_down(KeyCode::Ok), 0.0),
            HeaderEvent::OpenSearch
        );
        assert_eq!(
            header.handle_input(&key_down(KeyCode::Down), 0.0),
            HeaderEvent::FocusContentBelow
        );
    }

    #[test]
    fn header_clamps_long_library_title_before_first_tab_and_resolves_local_clock() {
        let long_name = "Ultra HD 4K Remuxes and Extended Director Cuts Collection";
        let mut header = TopHeaderBar::new_library(long_name);
        header.set_tabs(
            vec![
                HeaderTabItem::new(HeaderTabId::Library, long_name),
                HeaderTabItem::new(HeaderTabId::Home, "Home"),
                HeaderTabItem::new(HeaderTabId::Favorites, "Favorites"),
                HeaderTabItem::new(HeaderTabId::Custom("genres".into()), "Genres & Studios"),
                HeaderTabItem::new(HeaderTabId::Custom("collections".into()), "Collections"),
            ],
            HeaderTabId::Library,
        );
        let tab0_left = header
            .layout_slots(0.0)
            .into_iter()
            .find(|s| s.slot == HeaderFocusSlot::Tab(0))
            .map(|s| s.rect.x)
            .unwrap_or(LOGICAL_WIDTH);

        let mut canvas = DrawCommandList::new();
        header.render(&mut canvas, 0.0, true);
        let title_cmd = canvas.commands().iter().find_map(|c| match c {
            DrawCommand::Text { pos, text, style }
                if text == long_name && style.align == TextAlign::Left =>
            {
                Some((*pos, style.max_width))
            }
            _ => None,
        });
        if let Some(((tx, _), Some(max_w))) = title_cmd {
            assert!(tx + max_w <= tab0_left - 15.5);
        }

        let (wh, wm) = local_24h_hm_at(1_704_067_200);
        let (sh, sm) = local_24h_hm_at(1_719_792_000);
        assert!(wh < 24 && wm < 60 && sh < 24 && sm < 60);
    }

    #[test]
    fn brand_mark_avoids_opaque_canvas_cutout_and_home_title_is_beroe() {
        let mut header = TopHeaderBar::new_home();
        assert_eq!(header.title(), "Beroe");
        assert!(header.is_animating(false));
        header.tick(0.25, false);
        assert!(!header.is_animating(false));

        let mut canvas = DrawCommandList::new();
        paint_beroe_brand_mark(&mut canvas, UiRect::new(64.0, 29.0, 38.0, 38.0));
        assert!(canvas.commands().iter().any(|c| matches!(
            c,
            DrawCommand::Image { cache_key, .. } if cache_key == BRAND_LOGO_CACHE_KEY
        )));
        assert!(!canvas.commands().iter().any(|c| matches!(
            c,
            DrawCommand::Quad { style, .. } if style.fill == TvColors::BG_CANVAS
        )));
    }

    #[test]
    fn header_scopes_avatar_cache_key_by_server_and_emits_user_menu_event() {
        let mut header = TopHeaderBar::new_home();
        let sess_a = AuthSession {
            server_id: "srv-alpha".to_string(),
            server_url: "https://alpha.example.com".to_string(),
            server_name: "Alpha".to_string(),
            user_id: "u-1".to_string(),
            username: "Alice".to_string(),
            primary_image_tag: Some("av-1".to_string()),
            ..Default::default()
        };
        header.set_session(Some(&sess_a));
        assert_eq!(header.username(), "Alice");
        assert_eq!(header.server_name(), Some("Alpha"));
        assert_eq!(
            header.user_avatar_cache_key().as_deref(),
            Some("user:srv-alpha:u-1:Primary:av-1:w96")
        );
        let reqs_a = header.take_pending_image_requests();
        assert_eq!(reqs_a.len(), 1);
        assert!(header.take_pending_image_requests().is_empty());

        let sess_b = AuthSession {
            server_id: "srv-beta".to_string(),
            server_url: "https://beta.example.com".to_string(),
            server_name: "Beta".to_string(),
            user_id: "u-1".to_string(),
            username: "Alice".to_string(),
            primary_image_tag: Some("av-1".to_string()),
            ..Default::default()
        };
        header.set_session(Some(&sess_b));
        assert_eq!(
            header.user_avatar_cache_key().as_deref(),
            Some("user:srv-beta:u-1:Primary:av-1:w96")
        );
        assert_eq!(header.take_pending_image_requests().len(), 1);

        let avatar_rect = header.avatar_rect(0.0).expect("avatar slot");
        let (ax, ay) = avatar_rect.center();
        assert_eq!(
            header.handle_input(
                &InputEvent::PointerDown {
                    x: ax,
                    y: ay,
                    button: PointerButton::Primary,
                },
                0.0,
            ),
            HeaderEvent::OpenUserMenu
        );
    }
}
