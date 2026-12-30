use beroe_backend::{InputEvent, KeyCode, PointerButton};
use beroe_models::{
    AppAction, AuthSession, CardAspect, CoreEvent, DiscoveredServer, ImageType, PublicUser,
    QuickConnectStage, SavedAccountsState, ServerEndpoint,
};

use super::header::paint_beroe_brand_mark;
use super::keyboard::{
    ease_out_cubic, exp_smooth, paint_checkmark_glyph, paint_media_card, paint_tv_button,
    step_focus_progress, FontWeight, KeyboardEvent, KeyboardPurpose, MediaCardSpec,
    OnScreenKeyboard, QuadStyle, RequestedImageTracker, ScreenCanvas, TextAlign, TextStyle,
    TvColors, UiColor, UiRect, LOGICAL_HEIGHT, LOGICAL_WIDTH,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OnboardingStep {
    #[default]
    ServerSelect,
    AddServer,
    PublicUsers,
    QuickConnect,
    ManualLogin,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerCardEntry {
    pub endpoint: ServerEndpoint,
    pub is_saved: bool,
    pub is_lan_discovered: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ServerSelectFocus {
    Card(usize),
    AddServerBtn,
    ScanNetworkBtn,
    ForgetSavedBtn,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AddServerFocus {
    UrlBox,
    ConnectBtn,
    CancelBtn,
    Keyboard,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PublicUsersFocus {
    Avatar(usize),
    ManualLoginBtn,
    QuickConnectBtn,
    ChangeServerBtn,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum QuickConnectFocus {
    RetryBtn,
    CancelBtn,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ManualLoginFocus {
    UsernameField,
    PasswordField,
    RememberMeToggle,
    SignInBtn,
    QuickConnectBtn,
    CancelBtn,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ActiveKeyboardTarget {
    Username,
    Password,
}

#[derive(Clone, Debug)]
pub struct OnboardingScreen {
    step: OnboardingStep,
    saved_accounts: SavedAccountsState,
    saved_servers: Vec<ServerEndpoint>,
    discovered_servers: Vec<DiscoveredServer>,
    merged_servers: Vec<ServerCardEntry>,
    active_server: Option<ServerEndpoint>,
    public_users: Vec<PublicUser>,

    is_discovering: bool,
    is_connecting: bool,
    is_authenticating: bool,
    status_error: Option<String>,
    resuming_session_user: Option<(String, String)>,

    server_focus: ServerSelectFocus,
    last_focused_card_idx: usize,
    scroll_y: f32,
    target_scroll_y: f32,

    add_focus: AddServerFocus,
    url_input: String,
    url_keyboard: OnScreenKeyboard,

    users_focus: PublicUsersFocus,

    qc_stage: QuickConnectStage,
    qc_focus: QuickConnectFocus,
    qc_poll_elapsed_sec: f32,

    login_focus: ManualLoginFocus,
    manual_username: String,
    manual_password: String,
    remember_me: bool,
    modal_keyboard: Option<(ActiveKeyboardTarget, OnScreenKeyboard)>,

    focus_anim: f32,
    pulse_sec: f32,
    suppress_next_text_digit: Option<char>,
    suppress_next_keydown_digit: Option<char>,
    digit_dedup_ttl_sec: f32,
    requested_images: RequestedImageTracker,
}

impl Default for OnboardingScreen {
    fn default() -> Self {
        Self::new()
    }
}

impl OnboardingScreen {
    pub fn new() -> Self {
        let mut url_kb = OnScreenKeyboard::new(
            KeyboardPurpose::ServerUrl,
            "http://192.168.1.50:8096 or https://jellyfin.example.com",
            UiRect::new(280.0, 410.0, 1360.0, 560.0),
        );
        url_kb.set_trap_vertical_focus(false);
        url_kb.set_show_preview_bar(false);

        Self {
            step: OnboardingStep::ServerSelect,
            saved_accounts: SavedAccountsState::default(),
            saved_servers: Vec::new(),
            discovered_servers: Vec::new(),
            merged_servers: Vec::new(),
            active_server: None,
            public_users: Vec::new(),
            is_discovering: false,
            is_connecting: false,
            is_authenticating: false,
            status_error: None,
            resuming_session_user: None,
            server_focus: ServerSelectFocus::AddServerBtn,
            last_focused_card_idx: 0,
            scroll_y: 0.0,
            target_scroll_y: 0.0,
            add_focus: AddServerFocus::Keyboard,
            url_input: String::new(),
            url_keyboard: url_kb,
            users_focus: PublicUsersFocus::ManualLoginBtn,
            qc_stage: QuickConnectStage::Idle,
            qc_focus: QuickConnectFocus::CancelBtn,
            qc_poll_elapsed_sec: 0.0,
            login_focus: ManualLoginFocus::UsernameField,
            manual_username: String::new(),
            manual_password: String::new(),
            remember_me: true,
            modal_keyboard: None,
            focus_anim: 1.0,
            pulse_sec: 0.0,
            suppress_next_text_digit: None,
            suppress_next_keydown_digit: None,
            digit_dedup_ttl_sec: 0.0,
            requested_images: RequestedImageTracker::with_capacity(64),
        }
    }

    pub fn bootstrap_from_saved(&mut self, saved: &SavedAccountsState) -> Vec<AppAction> {
        self.saved_accounts = saved.clone();
        self.saved_servers = saved.servers.clone();
        self.last_focused_card_idx = 0;
        self.scroll_y = 0.0;
        self.target_scroll_y = 0.0;
        if self.active_server.is_none() {
            if let Some(sess) = saved.active_session() {
                if !sess.server_url.trim().is_empty() {
                    let mut ep =
                        ServerEndpoint::new(sess.server_name.clone(), sess.server_url.clone());
                    ep.id = (!sess.server_id.trim().is_empty()).then(|| sess.server_id.clone());
                    self.active_server = Some(ep);
                }
            } else if let Some(srv) = saved.active_server().cloned() {
                self.active_server = Some(srv);
            }
        }
        self.rebuild_merged_servers();
        self.server_focus = if self.merged_servers.is_empty() {
            ServerSelectFocus::AddServerBtn
        } else {
            ServerSelectFocus::Card(0)
        };
        if saved.active_session().is_some() {
            self.is_discovering = false;
            Vec::new()
        } else {
            self.is_discovering = true;
            vec![AppAction::DiscoverServers]
        }
    }

    pub fn set_discovering(&mut self, discovering: bool) {
        self.is_discovering = discovering;
    }

    pub fn refresh_discovery(&mut self) -> Vec<AppAction> {
        self.status_error = None;
        self.is_discovering = true;
        vec![AppAction::DiscoverServers]
    }

    pub const fn step(&self) -> OnboardingStep {
        self.step
    }

    pub fn set_step(&mut self, step: OnboardingStep) {
        self.step = step;
        self.modal_keyboard = None;
        self.status_error = None;
        self.scroll_y = 0.0;
        self.target_scroll_y = 0.0;
        self.focus_anim = 0.35;
    }

    pub fn active_server(&self) -> Option<&ServerEndpoint> {
        self.active_server.as_ref()
    }

    pub fn server_cards(&self) -> &[ServerCardEntry] {
        &self.merged_servers
    }

    pub fn public_users(&self) -> &[PublicUser] {
        &self.public_users
    }

    pub fn quick_connect_stage(&self) -> &QuickConnectStage {
        &self.qc_stage
    }

    pub fn error_message(&self) -> Option<&str> {
        self.status_error.as_deref()
    }

    pub fn clear_requested_images(&mut self) {
        self.requested_images.clear();
    }

    pub fn sync_resident_images<F: FnMut(&str) -> bool>(&mut self, keep: F) {
        self.requested_images.retain(keep);
    }

    pub const fn is_text_input_active(&self) -> bool {
        matches!(
            self.step,
            OnboardingStep::AddServer | OnboardingStep::ManualLogin
        )
    }

    #[inline]
    pub fn is_scrolling(&self) -> bool {
        (self.scroll_y - self.target_scroll_y).abs() > 0.2
    }

    #[inline]
    pub fn is_animating(&self) -> bool {
        self.is_scrolling()
            || (self.focus_anim - 1.0).abs() > 0.005
            || self.is_discovering
            || self.is_connecting
            || self.is_authenticating
            || self.is_text_input_active()
            || self.step == OnboardingStep::QuickConnect
    }

    #[inline]
    pub fn has_visual_activity(&self) -> bool {
        self.is_animating()
    }

    fn rebuild_merged_servers(&mut self) {
        let mut list: Vec<ServerCardEntry> = self
            .saved_servers
            .iter()
            .cloned()
            .map(|endpoint| ServerCardEntry {
                endpoint,
                is_saved: true,
                is_lan_discovered: false,
            })
            .collect();

        for disc in &self.discovered_servers {
            let ep = disc.to_endpoint();
            if let Some(existing) = list.iter_mut().find(|entry| {
                (entry.endpoint.id.is_some() && entry.endpoint.id == ep.id)
                    || entry.endpoint.base_url.eq_ignore_ascii_case(&ep.base_url)
            }) {
                existing.is_lan_discovered = true;
                if existing.endpoint.name.is_empty() && !ep.name.is_empty() {
                    existing.endpoint.name = ep.name;
                }
                if existing.endpoint.version.is_none() && ep.version.is_some() {
                    existing.endpoint.version = ep.version;
                }
                if existing.endpoint.id.is_none() && ep.id.is_some() {
                    existing.endpoint.id = ep.id;
                }
            } else {
                list.push(ServerCardEntry {
                    endpoint: ep,
                    is_saved: false,
                    is_lan_discovered: true,
                });
            }
        }

        self.merged_servers = list;
        if self.last_focused_card_idx >= self.merged_servers.len() {
            self.last_focused_card_idx = self.merged_servers.len().saturating_sub(1);
        }
        match self.server_focus {
            ServerSelectFocus::Card(idx) => {
                if self.merged_servers.is_empty() {
                    self.server_focus = ServerSelectFocus::AddServerBtn;
                } else if idx >= self.merged_servers.len() {
                    let clamped = self.merged_servers.len() - 1;
                    self.server_focus = ServerSelectFocus::Card(clamped);
                    self.last_focused_card_idx = clamped;
                }
            }
            ServerSelectFocus::ForgetSavedBtn
                if !self.merged_servers.iter().any(|s| s.is_saved) =>
            {
                self.server_focus = ServerSelectFocus::AddServerBtn;
            }
            _ => {}
        }
    }

    fn saved_sessions_for_endpoint(&self, ep: &ServerEndpoint) -> Vec<AuthSession> {
        let ep_id = ep.id.as_deref().map(str::trim).filter(|s| !s.is_empty());
        let ep_url = ep.base_url.trim().trim_end_matches('/');
        self.saved_accounts
            .sessions
            .iter()
            .filter(|s| {
                if s.access_token.trim().is_empty() {
                    return false;
                }
                let id_match = ep_id.is_some_and(|id| !s.server_id.is_empty() && s.server_id == id);
                let url_match = !ep_url.is_empty()
                    && s.server_url
                        .trim()
                        .trim_end_matches('/')
                        .eq_ignore_ascii_case(ep_url);
                id_match || url_match
            })
            .cloned()
            .collect()
    }

    fn saved_session_for_user(&self, ep: &ServerEndpoint, user_id: &str) -> Option<AuthSession> {
        if user_id.trim().is_empty() {
            return None;
        }
        self.saved_sessions_for_endpoint(ep)
            .into_iter()
            .find(|s| s.user_id == user_id)
    }

    fn collect_public_user_image_requests(&mut self, actions: &mut Vec<AppAction>) {
        let keys_and_users: Vec<(String, String, String)> = self
            .public_users
            .iter()
            .filter_map(|u| {
                let tag = u.primary_image_tag.as_ref().filter(|t| !t.is_empty())?;
                Some((
                    self.public_user_avatar_key(&u.id, tag),
                    u.id.clone(),
                    tag.clone(),
                ))
            })
            .collect();
        for (cache_key, item_id, tag) in keys_and_users {
            if self.requested_images.mark_if_new(&cache_key) {
                actions.push(AppAction::RequestImage {
                    cache_key,
                    item_id,
                    image_type: ImageType::Primary,
                    tag: Some(tag),
                    max_width: 300,
                    max_height: Some(300),
                });
            }
        }
    }

    pub fn apply_event(&mut self, event: &CoreEvent) -> Vec<AppAction> {
        let mut actions = Vec::new();
        match event {
            CoreEvent::ServersDiscovered { servers } => {
                self.is_discovering = false;
                self.discovered_servers = servers.clone();
                let was_empty = self.merged_servers.is_empty();
                self.rebuild_merged_servers();
                if was_empty
                    && !self.merged_servers.is_empty()
                    && self.step == OnboardingStep::ServerSelect
                {
                    self.server_focus = ServerSelectFocus::Card(0);
                }
            }
            CoreEvent::ServerConnected { server } => {
                self.is_connecting = false;
                self.status_error = None;
                self.active_server = Some(server.clone());
                if !self.saved_servers.iter().any(|s| {
                    (s.id.is_some() && s.id == server.id)
                        || s.base_url.eq_ignore_ascii_case(&server.base_url)
                }) {
                    self.saved_servers.push(server.clone());
                    self.rebuild_merged_servers();
                }
                actions.push(AppAction::LoadPublicUsers {
                    server_url: server.base_url.clone(),
                });
            }
            CoreEvent::PublicUsersLoaded { server_url, users } => {
                if self
                    .active_server
                    .as_ref()
                    .map(|s| s.base_url.eq_ignore_ascii_case(server_url))
                    .unwrap_or(true)
                {
                    self.is_connecting = false;
                    self.public_users = users.clone();
                    self.status_error = None;
                    self.scroll_y = 0.0;
                    self.target_scroll_y = 0.0;
                    if self.public_users.is_empty() {
                        // Servers with hidden public users skip directly to manual login.
                        self.step = OnboardingStep::ManualLogin;
                        if let Some(srv) = &self.active_server {
                            if let Some(sess) =
                                self.saved_sessions_for_endpoint(srv).into_iter().next()
                            {
                                if self.manual_username.is_empty() {
                                    self.manual_username = sess.username;
                                }
                            }
                        }
                        self.login_focus = ManualLoginFocus::UsernameField;
                    } else {
                        self.step = OnboardingStep::PublicUsers;
                        self.users_focus = PublicUsersFocus::Avatar(0);
                        self.collect_public_user_image_requests(&mut actions);
                    }
                    self.focus_anim = 0.35;
                }
            }
            CoreEvent::QuickConnectUpdated { stage } => {
                self.qc_stage = stage.clone();
                self.qc_poll_elapsed_sec = 0.0;
                self.qc_focus = if matches!(stage, QuickConnectStage::Failed { .. }) {
                    QuickConnectFocus::RetryBtn
                } else {
                    QuickConnectFocus::CancelBtn
                };
            }
            CoreEvent::AccountsUpdated { accounts } => {
                self.saved_accounts = accounts.clone();
                self.saved_servers = accounts.servers.clone();
                self.rebuild_merged_servers();
                self.sync_scroll();
            }
            CoreEvent::Authenticated { session } => {
                self.resuming_session_user = None;
                if self.remember_me {
                    self.saved_accounts.upsert_session(session.clone());
                }
                if self.active_server.is_none() && !session.server_url.trim().is_empty() {
                    let mut ep = ServerEndpoint::new(
                        session.server_name.clone(),
                        session.server_url.clone(),
                    );
                    ep.id =
                        (!session.server_id.trim().is_empty()).then(|| session.server_id.clone());
                    self.active_server = Some(ep.clone());
                    if !self.saved_servers.iter().any(|s| {
                        (s.id.is_some() && s.id == ep.id)
                            || s.base_url.eq_ignore_ascii_case(&ep.base_url)
                    }) {
                        self.saved_servers.push(ep);
                        self.rebuild_merged_servers();
                    }
                }
                self.is_discovering = false;
                self.is_connecting = false;
                self.is_authenticating = false;
                self.modal_keyboard = None;
                self.manual_password.clear();
                self.status_error = None;
            }
            CoreEvent::SignedOut => {
                self.is_connecting = false;
                self.is_authenticating = false;
                if let Some((srv_ref, uid)) = self.resuming_session_user.take() {
                    self.saved_accounts.remove_session(&srv_ref, &uid);
                    if let Some(srv) = &self.active_server {
                        actions.push(AppAction::LoadPublicUsers {
                            server_url: srv.base_url.clone(),
                        });
                    }
                }
            }
            CoreEvent::Error { message, .. } => {
                self.is_discovering = false;
                self.is_connecting = false;
                self.is_authenticating = false;
                if let Some((srv_ref, uid)) = self.resuming_session_user.take() {
                    self.saved_accounts.remove_session(&srv_ref, &uid);
                }
                self.status_error = Some(message.clone());
            }
            _ => {}
        }
        actions
    }

    pub fn tick(&mut self, dt_sec: f32) -> Vec<AppAction> {
        let mut actions = Vec::new();
        if dt_sec <= 0.0 {
            return actions;
        }
        self.focus_anim = step_focus_progress(self.focus_anim, true, dt_sec);
        self.scroll_y = exp_smooth(self.scroll_y, self.target_scroll_y, 16.0, dt_sec);
        self.pulse_sec = (self.pulse_sec + dt_sec) % 2.4;
        if self.step == OnboardingStep::PublicUsers {
            self.collect_public_user_image_requests(&mut actions);
        }
        if self.digit_dedup_ttl_sec > 0.0 {
            self.digit_dedup_ttl_sec = (self.digit_dedup_ttl_sec - dt_sec).max(0.0);
            if self.digit_dedup_ttl_sec == 0.0 {
                self.suppress_next_text_digit = None;
                self.suppress_next_keydown_digit = None;
            }
        }

        if self.step == OnboardingStep::AddServer {
            self.url_keyboard.tick(dt_sec);
        }
        if let Some((_, kb)) = &mut self.modal_keyboard {
            kb.tick(dt_sec);
        }

        if self.step == OnboardingStep::QuickConnect {
            if let (
                Some(server),
                QuickConnectStage::WaitingForApproval {
                    secret,
                    poll_interval_ms,
                    ..
                },
            ) = (&self.active_server, &self.qc_stage)
            {
                let interval_sec = (*poll_interval_ms as f32 / 1000.0).max(1.0);
                self.qc_poll_elapsed_sec += dt_sec;
                if self.qc_poll_elapsed_sec >= interval_sec {
                    self.qc_poll_elapsed_sec = 0.0;
                    actions.push(AppAction::PollQuickConnect {
                        server_url: server.base_url.clone(),
                        secret: secret.clone(),
                    });
                }
            }
        }
        actions
    }

    fn public_user_avatar_key(&self, user_id: &str, tag: &str) -> String {
        let raw_scope = self
            .active_server
            .as_ref()
            .and_then(|srv| {
                srv.id
                    .as_deref()
                    .map(str::trim)
                    .filter(|id| !id.is_empty())
                    .or_else(|| {
                        let u = srv.base_url.trim().trim_end_matches('/');
                        (!u.is_empty()).then_some(u)
                    })
            })
            .unwrap_or("local");
        let safe_scope: String = raw_scope
            .chars()
            .map(|c| if c == ':' { '_' } else { c })
            .collect();
        format!("user:{safe_scope}:{user_id}:Primary:{tag}:w300")
    }

    fn content_total_height(&self) -> f32 {
        match self.step {
            OnboardingStep::ServerSelect => self
                .server_action_buttons()
                .last()
                .map_or(LOGICAL_HEIGHT, |(_, _, r)| r.bottom() + 64.0),
            OnboardingStep::PublicUsers => self
                .public_users_block_buttons()
                .last()
                .map_or(LOGICAL_HEIGHT, |(_, _, r)| r.bottom() + 64.0),
            _ => LOGICAL_HEIGHT,
        }
    }

    fn sync_scroll(&mut self) {
        let total_h = self.content_total_height();
        let max_scroll = (total_h - LOGICAL_HEIGHT).max(0.0);
        if max_scroll <= 1.0 {
            self.target_scroll_y = 0.0;
            return;
        }
        let target_rect = match self.step {
            OnboardingStep::ServerSelect => match self.server_focus {
                ServerSelectFocus::Card(i) => self.server_card_rects().get(i).copied(),
                other => self
                    .server_action_buttons()
                    .into_iter()
                    .find(|(f, _, _)| *f == other)
                    .map(|(_, _, r)| r),
            },
            OnboardingStep::PublicUsers => match self.users_focus {
                PublicUsersFocus::Avatar(i) => self
                    .public_user_avatar_rects()
                    .get(i)
                    .map(|r| UiRect::new(r.x, r.y, r.w, r.h + 56.0)),
                other => self
                    .public_users_block_buttons()
                    .into_iter()
                    .find(|(f, _, _)| *f == other)
                    .map(|(_, _, r)| r),
            },
            _ => None,
        };
        let Some(rect) = target_rect else {
            self.target_scroll_y = self.target_scroll_y.clamp(0.0, max_scroll);
            return;
        };
        let (safe_top, safe_bottom) = (232.0, LOGICAL_HEIGHT - 72.0);
        let mut next = self.target_scroll_y;
        if rect.y - next < safe_top {
            next = rect.y - safe_top;
        } else if rect.bottom() - next > safe_bottom {
            next = rect.bottom() - safe_bottom;
        }
        self.target_scroll_y = next.clamp(0.0, max_scroll);
    }

    fn server_card_rects(&self) -> Vec<UiRect> {
        let count = self.merged_servers.len();
        if count == 0 {
            return Vec::new();
        }
        let cols = count.min(3);
        let card_w = 460.0;
        let card_h = 172.0;
        let gap_x = 32.0;
        let gap_y = 28.0;
        let row_w = (cols as f32) * card_w + ((cols - 1) as f32) * gap_x;
        let start_x = (LOGICAL_WIDTH - row_w) * 0.5;
        let start_y = 280.0;

        (0..count)
            .map(|i| {
                let r = i / 3;
                let c = i % 3;
                let items_in_row = (count - r * 3).min(3);
                let this_row_w =
                    (items_in_row as f32) * card_w + ((items_in_row - 1) as f32) * gap_x;
                let rx = if items_in_row < cols {
                    (LOGICAL_WIDTH - this_row_w) * 0.5
                } else {
                    start_x
                };
                UiRect::new(
                    rx + (c as f32) * (card_w + gap_x),
                    start_y + (r as f32) * (card_h + gap_y),
                    card_w,
                    card_h,
                )
            })
            .collect()
    }

    fn server_action_buttons(&self) -> Vec<(ServerSelectFocus, &'static str, UiRect)> {
        let rows = self.merged_servers.len().div_ceil(3);
        let base_y = if rows == 0 {
            430.0
        } else {
            280.0 + (rows as f32) * 200.0 + 36.0
        };
        let mut defs: Vec<(ServerSelectFocus, &'static str, f32)> = vec![
            (ServerSelectFocus::AddServerBtn, "Add Server", 250.0),
            (ServerSelectFocus::ScanNetworkBtn, "Scan Network", 250.0),
        ];
        if self.merged_servers.iter().any(|s| s.is_saved) {
            defs.push((ServerSelectFocus::ForgetSavedBtn, "Remove Saved", 250.0));
        }
        let gap = 24.0;
        let total_w: f32 = defs.iter().map(|d| d.2).sum::<f32>() + gap * ((defs.len() - 1) as f32);
        let mut x = (LOGICAL_WIDTH - total_w) * 0.5;
        let mut out = Vec::with_capacity(defs.len());
        for (focus, label, w) in defs {
            out.push((focus, label, UiRect::new(x, base_y, w, 58.0)));
            x += w + gap;
        }
        out
    }

    fn add_server_controls(&self) -> (UiRect, UiRect, UiRect) {
        (
            UiRect::new(280.0, 232.0, 1360.0, 68.0),
            UiRect::new(690.0, 322.0, 260.0, 56.0),
            UiRect::new(970.0, 322.0, 260.0, 56.0),
        )
    }

    fn public_user_avatar_rects(&self) -> Vec<UiRect> {
        let count = self.public_users.len();
        if count == 0 {
            return Vec::new();
        }
        let max_cols = 5usize;
        let card_s = 204.0;
        let gap_x = 38.0;
        let gap_y = 76.0;
        let start_y = 240.0;

        (0..count)
            .map(|i| {
                let r = i / max_cols;
                let c = i % max_cols;
                let in_row = (count - r * max_cols).min(max_cols);
                let row_w = (in_row as f32) * card_s + ((in_row - 1) as f32) * gap_x;
                let rx = (LOGICAL_WIDTH - row_w) * 0.5;
                UiRect::new(
                    rx + (c as f32) * (card_s + gap_x),
                    start_y + (r as f32) * (card_s + gap_y),
                    card_s,
                    card_s,
                )
            })
            .collect()
    }

    fn public_users_block_buttons(&self) -> [(PublicUsersFocus, &'static str, UiRect); 3] {
        let rows = self.public_users.len().div_ceil(5);
        let top_y = if rows == 0 {
            340.0
        } else {
            240.0 + (rows as f32) * 284.0 + 36.0
        };
        let btn_w = 460.0;
        let btn_h = 56.0;
        let gap = 16.0;
        let x = (LOGICAL_WIDTH - btn_w) * 0.5;
        [
            (
                PublicUsersFocus::ManualLoginBtn,
                "Manual Login",
                UiRect::new(x, top_y, btn_w, btn_h),
            ),
            (
                PublicUsersFocus::QuickConnectBtn,
                "Use Quick Connect",
                UiRect::new(x, top_y + (btn_h + gap), btn_w, btn_h),
            ),
            (
                PublicUsersFocus::ChangeServerBtn,
                "Change Server",
                UiRect::new(x, top_y + 2.0 * (btn_h + gap), btn_w, btn_h),
            ),
        ]
    }

    fn manual_login_rects(&self) -> [(ManualLoginFocus, UiRect); 6] {
        let panel_top = if self.modal_keyboard.is_some() {
            64.0
        } else {
            190.0
        };
        let field_x = (LOGICAL_WIDTH - 640.0) * 0.5 + 48.0;
        let field_w = 544.0;
        [
            (
                ManualLoginFocus::UsernameField,
                UiRect::new(field_x, panel_top + 132.0, field_w, 60.0),
            ),
            (
                ManualLoginFocus::PasswordField,
                UiRect::new(field_x, panel_top + 232.0, field_w, 60.0),
            ),
            (
                ManualLoginFocus::RememberMeToggle,
                UiRect::new(field_x, panel_top + 312.0, 260.0, 42.0),
            ),
            (
                ManualLoginFocus::SignInBtn,
                UiRect::new(field_x, panel_top + 374.0, field_w, 56.0),
            ),
            (
                ManualLoginFocus::QuickConnectBtn,
                UiRect::new(field_x, panel_top + 444.0, 264.0, 52.0),
            ),
            (
                ManualLoginFocus::CancelBtn,
                UiRect::new(field_x + 280.0, panel_top + 444.0, 264.0, 52.0),
            ),
        ]
    }

    fn quick_connect_buttons(&self) -> Vec<(QuickConnectFocus, &'static str, UiRect)> {
        let y = 706.0;
        if matches!(self.qc_stage, QuickConnectStage::Failed { .. }) {
            vec![
                (
                    QuickConnectFocus::RetryBtn,
                    "Try Again",
                    UiRect::new(690.0, y, 250.0, 56.0),
                ),
                (
                    QuickConnectFocus::CancelBtn,
                    "Cancel",
                    UiRect::new(980.0, y, 250.0, 56.0),
                ),
            ]
        } else {
            vec![(
                QuickConnectFocus::CancelBtn,
                "Cancel",
                UiRect::new(820.0, y, 280.0, 56.0),
            )]
        }
    }

    pub fn handle_input(&mut self, event: &InputEvent) -> Vec<AppAction> {
        let normalized_back;
        let event = if matches!(
            event,
            InputEvent::PointerDown {
                button: PointerButton::Back,
                ..
            }
        ) {
            normalized_back = InputEvent::KeyDown {
                key: KeyCode::Back,
                repeat: false,
            };
            &normalized_back
        } else {
            event
        };
        match self.step {
            OnboardingStep::ServerSelect => self.handle_server_select_input(event),
            OnboardingStep::AddServer => self.handle_add_server_input(event),
            OnboardingStep::PublicUsers => self.handle_public_users_input(event),
            OnboardingStep::QuickConnect => self.handle_quick_connect_input(event),
            OnboardingStep::ManualLogin => self.handle_manual_login_input(event),
        }
    }

    fn remove_saved_endpoint(&mut self, endpoint: ServerEndpoint) -> Vec<AppAction> {
        let ep_id = endpoint.id.as_deref().filter(|id| !id.is_empty());
        let ep_url = endpoint.base_url.as_str();
        let persisted_key = self
            .saved_servers
            .iter()
            .find(|s| {
                let s_id = s.id.as_deref().filter(|id| !id.is_empty());
                (ep_id.is_some() && s_id == ep_id) || s.base_url.eq_ignore_ascii_case(ep_url)
            })
            .map(|s| {
                s.id.clone()
                    .filter(|id| !id.is_empty())
                    .unwrap_or_else(|| s.base_url.clone())
            });
        let predicate = |s: &ServerEndpoint| -> bool {
            let s_id = s.id.as_deref().filter(|id| !id.is_empty());
            let id_match = ep_id.is_some() && s_id == ep_id;
            let url_match = s.base_url.eq_ignore_ascii_case(ep_url);
            !id_match && !url_match
        };
        self.saved_servers.retain(predicate);
        self.saved_accounts.servers.retain(predicate);
        self.saved_accounts.sessions.retain(|sess| {
            let id_match =
                ep_id.is_some_and(|id| !sess.server_id.is_empty() && sess.server_id == id);
            let url_match = sess.server_url.eq_ignore_ascii_case(ep_url);
            !id_match && !url_match
        });
        let remove_id = persisted_key.unwrap_or_else(|| {
            endpoint
                .id
                .filter(|id| !id.is_empty())
                .unwrap_or(endpoint.base_url)
        });
        self.rebuild_merged_servers();
        self.sync_scroll();
        vec![AppAction::RemoveServer {
            server_id: remove_id,
        }]
    }

    fn activate_server_select(&mut self, target: ServerSelectFocus) -> Vec<AppAction> {
        let mut actions = Vec::new();
        match target {
            ServerSelectFocus::Card(idx) => {
                if let Some(entry) = self.merged_servers.get(idx).cloned() {
                    self.last_focused_card_idx = idx;
                    self.status_error = None;
                    self.active_server = Some(entry.endpoint.clone());
                    let saved_sessions = self.saved_sessions_for_endpoint(&entry.endpoint);
                    if let [sess] = saved_sessions.as_slice() {
                        let sess = sess.clone();
                        let srv_ref = entry
                            .endpoint
                            .id
                            .clone()
                            .filter(|id| !id.is_empty())
                            .unwrap_or_else(|| entry.endpoint.base_url.clone());
                        self.is_authenticating = true;
                        self.resuming_session_user = Some((srv_ref, sess.user_id.clone()));
                        actions.push(AppAction::ResumeSession { session: sess });
                    } else {
                        self.is_connecting = true;
                        actions.push(AppAction::SelectServer {
                            server: entry.endpoint.clone(),
                        });
                        actions.push(AppAction::LoadPublicUsers {
                            server_url: entry.endpoint.base_url,
                        });
                    }
                }
            }
            ServerSelectFocus::AddServerBtn => {
                self.status_error = None;
                self.step = OnboardingStep::AddServer;
                self.add_focus = AddServerFocus::Keyboard;
                self.url_keyboard.configure(
                    KeyboardPurpose::ServerUrl,
                    "http://192.168.1.50:8096 or https://jellyfin.example.com",
                    &self.url_input,
                );
                self.focus_anim = 0.35;
            }
            ServerSelectFocus::ScanNetworkBtn => {
                self.status_error = None;
                self.is_discovering = true;
                actions.push(AppAction::DiscoverServers);
            }
            ServerSelectFocus::ForgetSavedBtn => {
                let target_ep = self
                    .merged_servers
                    .get(self.last_focused_card_idx)
                    .filter(|e| e.is_saved)
                    .map(|e| e.endpoint.clone())
                    .or_else(|| {
                        let active = self.active_server.as_ref()?;
                        self.saved_servers
                            .iter()
                            .find(|s| {
                                (s.id.is_some() && s.id == active.id)
                                    || s.base_url.eq_ignore_ascii_case(&active.base_url)
                            })
                            .cloned()
                    })
                    .or_else(|| self.saved_servers.last().cloned());
                if let Some(saved) = target_ep {
                    return self.remove_saved_endpoint(saved);
                }
            }
        }
        actions
    }

    fn handle_server_select_input(&mut self, event: &InputEvent) -> Vec<AppAction> {
        let cards = self.server_card_rects();
        let btns = self.server_action_buttons();

        match event {
            InputEvent::KeyDown { key, .. } => match key {
                KeyCode::Left => {
                    match self.server_focus {
                        ServerSelectFocus::Card(i) if i > 0 => {
                            self.server_focus = ServerSelectFocus::Card(i - 1);
                            self.last_focused_card_idx = i - 1;
                            self.focus_anim = 0.25;
                            self.sync_scroll();
                        }
                        other => {
                            if let Some(pos) = btns.iter().position(|b| b.0 == other) {
                                if pos > 0 {
                                    self.server_focus = btns[pos - 1].0;
                                    self.focus_anim = 0.25;
                                    self.sync_scroll();
                                }
                            }
                        }
                    }
                    Vec::new()
                }
                KeyCode::Right => {
                    match self.server_focus {
                        ServerSelectFocus::Card(i) if i + 1 < cards.len() => {
                            self.server_focus = ServerSelectFocus::Card(i + 1);
                            self.last_focused_card_idx = i + 1;
                            self.focus_anim = 0.25;
                            self.sync_scroll();
                        }
                        other => {
                            if let Some(pos) = btns.iter().position(|b| b.0 == other) {
                                if pos + 1 < btns.len() {
                                    self.server_focus = btns[pos + 1].0;
                                    self.focus_anim = 0.25;
                                    self.sync_scroll();
                                }
                            }
                        }
                    }
                    Vec::new()
                }
                KeyCode::Down => {
                    if let ServerSelectFocus::Card(i) = self.server_focus {
                        if i + 3 < cards.len() {
                            self.server_focus = ServerSelectFocus::Card(i + 3);
                            self.last_focused_card_idx = i + 3;
                        } else if let Some(first_btn) = btns.first() {
                            self.server_focus = first_btn.0;
                        }
                        self.focus_anim = 0.25;
                        self.sync_scroll();
                    }
                    Vec::new()
                }
                KeyCode::Up => {
                    match self.server_focus {
                        ServerSelectFocus::Card(i) if i >= 3 => {
                            self.server_focus = ServerSelectFocus::Card(i - 3);
                            self.last_focused_card_idx = i - 3;
                            self.focus_anim = 0.25;
                            self.sync_scroll();
                        }
                        other if btns.iter().any(|b| b.0 == other) && !cards.is_empty() => {
                            let target_idx = cards.len() - 1;
                            self.server_focus = ServerSelectFocus::Card(target_idx);
                            self.last_focused_card_idx = target_idx;
                            self.focus_anim = 0.25;
                            self.sync_scroll();
                        }
                        _ => {}
                    }
                    Vec::new()
                }
                KeyCode::Menu => {
                    if let ServerSelectFocus::Card(idx) = self.server_focus {
                        if let Some(entry) = self.merged_servers.get(idx).cloned() {
                            if entry.is_saved {
                                return self.remove_saved_endpoint(entry.endpoint);
                            }
                        }
                    }
                    Vec::new()
                }
                KeyCode::Ok => self.activate_server_select(self.server_focus),
                KeyCode::Back => vec![AppAction::ExitApp],
                _ => Vec::new(),
            },
            InputEvent::PointerWheel { delta_y, .. } => {
                if delta_y.abs() > 0.01 {
                    let max_scroll = (self.content_total_height() - LOGICAL_HEIGHT).max(0.0);
                    self.target_scroll_y =
                        (self.target_scroll_y - delta_y * 120.0).clamp(0.0, max_scroll);
                }
                Vec::new()
            }
            InputEvent::PointerMove { x, y, .. } => {
                if *y < 216.0 {
                    return Vec::new();
                }
                let cy = *y + self.scroll_y;
                for (i, r) in cards.iter().enumerate() {
                    if r.contains(*x, cy) {
                        if self.server_focus != ServerSelectFocus::Card(i) {
                            self.server_focus = ServerSelectFocus::Card(i);
                            self.last_focused_card_idx = i;
                            self.focus_anim = 0.35;
                        }
                        return Vec::new();
                    }
                }
                for (f, _, r) in &btns {
                    if r.contains(*x, cy) {
                        if self.server_focus != *f {
                            self.server_focus = *f;
                            self.focus_anim = 0.35;
                        }
                        return Vec::new();
                    }
                }
                Vec::new()
            }
            InputEvent::PointerDown {
                x,
                y,
                button: PointerButton::Primary,
            } => {
                if *y < 216.0 {
                    return Vec::new();
                }
                let cy = *y + self.scroll_y;
                for (i, r) in cards.iter().enumerate() {
                    if r.contains(*x, cy) {
                        self.server_focus = ServerSelectFocus::Card(i);
                        self.last_focused_card_idx = i;
                        self.focus_anim = 1.0;
                        return self.activate_server_select(ServerSelectFocus::Card(i));
                    }
                }
                for (f, _, r) in &btns {
                    if r.contains(*x, cy) {
                        self.server_focus = *f;
                        self.focus_anim = 1.0;
                        return self.activate_server_select(*f);
                    }
                }
                Vec::new()
            }
            _ => Vec::new(),
        }
    }

    fn submit_add_server_url(&mut self) -> Vec<AppAction> {
        let trimmed = self.url_input.trim().to_string();
        if trimmed.is_empty() {
            self.status_error = Some("server url required".to_string());
            return Vec::new();
        }
        self.status_error = None;
        self.is_connecting = true;
        vec![AppAction::ConnectToServer { url: trimmed }]
    }

    fn handle_add_server_input(&mut self, event: &InputEvent) -> Vec<AppAction> {
        let (url_box, connect_btn, cancel_btn) = self.add_server_controls();

        if let InputEvent::PointerDown {
            x,
            y,
            button: PointerButton::Primary,
        } = event
        {
            if connect_btn.contains(*x, *y) {
                self.add_focus = AddServerFocus::ConnectBtn;
                return self.submit_add_server_url();
            }
            if cancel_btn.contains(*x, *y) {
                self.step = OnboardingStep::ServerSelect;
                self.status_error = None;
                return Vec::new();
            }
            if url_box.contains(*x, *y) {
                self.add_focus = AddServerFocus::Keyboard;
                return Vec::new();
            }
        }
        if let InputEvent::PointerMove { x, y, .. } = event {
            if connect_btn.contains(*x, *y) {
                self.add_focus = AddServerFocus::ConnectBtn;
                return Vec::new();
            }
            if cancel_btn.contains(*x, *y) {
                self.add_focus = AddServerFocus::CancelBtn;
                return Vec::new();
            }
            if self.url_keyboard.bounds().contains(*x, *y) {
                self.add_focus = AddServerFocus::Keyboard;
            }
        }

        if self.add_focus == AddServerFocus::Keyboard {
            match self.url_keyboard.handle_input(event) {
                KeyboardEvent::Changed(next) => {
                    self.url_input = next;
                    return Vec::new();
                }
                KeyboardEvent::Submitted(final_url) => {
                    self.url_input = final_url;
                    return self.submit_add_server_url();
                }
                KeyboardEvent::Cancelled => {
                    self.step = OnboardingStep::ServerSelect;
                    self.status_error = None;
                    return Vec::new();
                }
                KeyboardEvent::RequestPlatformInput {
                    initial_text,
                    hint,
                    secret,
                } => {
                    return vec![AppAction::RequestPlatformTextInput {
                        initial_text,
                        hint,
                        secret,
                    }];
                }
                KeyboardEvent::FocusExitedTop => {
                    self.add_focus = AddServerFocus::ConnectBtn;
                    self.focus_anim = 0.25;
                    return Vec::new();
                }
                KeyboardEvent::Consumed
                | KeyboardEvent::FocusExitedBottom
                | KeyboardEvent::Ignored => {
                    return Vec::new();
                }
            }
        }

        match event {
            InputEvent::KeyDown { key, .. } => match key {
                KeyCode::Back => {
                    self.step = OnboardingStep::ServerSelect;
                    self.status_error = None;
                    Vec::new()
                }
                KeyCode::Left => {
                    if self.add_focus == AddServerFocus::CancelBtn {
                        self.add_focus = AddServerFocus::ConnectBtn;
                        self.focus_anim = 0.25;
                    }
                    Vec::new()
                }
                KeyCode::Right => {
                    if self.add_focus == AddServerFocus::ConnectBtn {
                        self.add_focus = AddServerFocus::CancelBtn;
                        self.focus_anim = 0.25;
                    }
                    Vec::new()
                }
                KeyCode::Up => {
                    if matches!(
                        self.add_focus,
                        AddServerFocus::ConnectBtn | AddServerFocus::CancelBtn
                    ) {
                        self.add_focus = AddServerFocus::UrlBox;
                        self.focus_anim = 0.25;
                    }
                    Vec::new()
                }
                KeyCode::Down => {
                    self.add_focus = match self.add_focus {
                        AddServerFocus::UrlBox => AddServerFocus::ConnectBtn,
                        AddServerFocus::ConnectBtn
                        | AddServerFocus::CancelBtn
                        | AddServerFocus::Keyboard => AddServerFocus::Keyboard,
                    };
                    self.focus_anim = 0.25;
                    Vec::new()
                }
                KeyCode::Backspace => {
                    if self.url_keyboard.backspace() {
                        self.url_input = self.url_keyboard.text().to_string();
                    }
                    Vec::new()
                }
                k if self.add_focus == AddServerFocus::UrlBox
                    && (k.digit_value().is_some() || *k == KeyCode::Delete) =>
                {
                    if let KeyboardEvent::Changed(next) = self.url_keyboard.handle_input(event) {
                        self.url_input = next;
                    }
                    Vec::new()
                }
                KeyCode::Ok => match self.add_focus {
                    AddServerFocus::UrlBox => {
                        self.add_focus = AddServerFocus::Keyboard;
                        Vec::new()
                    }
                    AddServerFocus::ConnectBtn => self.submit_add_server_url(),
                    AddServerFocus::CancelBtn => {
                        self.step = OnboardingStep::ServerSelect;
                        self.status_error = None;
                        Vec::new()
                    }
                    AddServerFocus::Keyboard => Vec::new(),
                },
                _ => Vec::new(),
            },
            InputEvent::TextInput { .. } => {
                if let KeyboardEvent::Changed(next) = self.url_keyboard.handle_input(event) {
                    self.url_input = next;
                }
                Vec::new()
            }
            _ => Vec::new(),
        }
    }

    fn activate_public_users_target(&mut self, target: PublicUsersFocus) -> Vec<AppAction> {
        let Some(server) = self.active_server.clone() else {
            self.step = OnboardingStep::ServerSelect;
            return vec![AppAction::DiscoverServers];
        };

        match target {
            PublicUsersFocus::Avatar(idx) => {
                let Some(user) = self.public_users.get(idx).cloned() else {
                    return Vec::new();
                };
                self.status_error = None;
                if let Some(saved_sess) = self.saved_session_for_user(&server, &user.id) {
                    let srv_ref = server
                        .id
                        .clone()
                        .filter(|id| !id.is_empty())
                        .unwrap_or_else(|| server.base_url.clone());
                    self.is_authenticating = true;
                    self.resuming_session_user = Some((srv_ref, user.id));
                    return vec![AppAction::ResumeSession {
                        session: saved_sess,
                    }];
                }
                if user.has_password || user.has_configured_password {
                    self.manual_username = user.name;
                    self.manual_password.clear();
                    self.step = OnboardingStep::ManualLogin;
                    self.login_focus = ManualLoginFocus::PasswordField;
                    self.focus_anim = 0.35;
                    Vec::new()
                } else {
                    self.is_authenticating = true;
                    vec![AppAction::AuthenticateByName {
                        server_url: server.base_url,
                        username: user.name,
                        password: String::new(),
                        remember_me: true,
                    }]
                }
            }
            PublicUsersFocus::ManualLoginBtn => {
                self.status_error = None;
                self.step = OnboardingStep::ManualLogin;
                self.login_focus = if self.manual_username.is_empty() {
                    ManualLoginFocus::UsernameField
                } else {
                    ManualLoginFocus::PasswordField
                };
                self.focus_anim = 0.35;
                Vec::new()
            }
            PublicUsersFocus::QuickConnectBtn => {
                self.status_error = None;
                self.qc_stage = QuickConnectStage::Initiating;
                self.qc_poll_elapsed_sec = 0.0;
                self.qc_focus = QuickConnectFocus::CancelBtn;
                self.step = OnboardingStep::QuickConnect;
                self.focus_anim = 0.35;
                vec![AppAction::StartQuickConnect {
                    server_url: server.base_url,
                }]
            }
            PublicUsersFocus::ChangeServerBtn => {
                self.status_error = None;
                self.step = OnboardingStep::ServerSelect;
                self.is_discovering = true;
                self.focus_anim = 0.35;
                vec![AppAction::SwitchServer, AppAction::DiscoverServers]
            }
        }
    }

    fn handle_public_users_input(&mut self, event: &InputEvent) -> Vec<AppAction> {
        let avatars = self.public_user_avatar_rects();
        let btns = self.public_users_block_buttons();

        match event {
            InputEvent::KeyDown { key, .. } => match key {
                KeyCode::Back => {
                    self.set_step(OnboardingStep::ServerSelect);
                    Vec::new()
                }
                KeyCode::Left => {
                    if let PublicUsersFocus::Avatar(i) = self.users_focus {
                        if i > 0 {
                            self.users_focus = PublicUsersFocus::Avatar(i - 1);
                            self.focus_anim = 0.25;
                            self.sync_scroll();
                        }
                    }
                    Vec::new()
                }
                KeyCode::Right => {
                    if let PublicUsersFocus::Avatar(i) = self.users_focus {
                        if i + 1 < avatars.len() {
                            self.users_focus = PublicUsersFocus::Avatar(i + 1);
                            self.focus_anim = 0.25;
                            self.sync_scroll();
                        }
                    }
                    Vec::new()
                }
                KeyCode::Down => {
                    match self.users_focus {
                        PublicUsersFocus::Avatar(i) => {
                            self.users_focus = if i + 5 < avatars.len() {
                                PublicUsersFocus::Avatar(i + 5)
                            } else {
                                PublicUsersFocus::ManualLoginBtn
                            };
                            self.focus_anim = 0.25;
                            self.sync_scroll();
                        }
                        PublicUsersFocus::ManualLoginBtn => {
                            self.users_focus = PublicUsersFocus::QuickConnectBtn;
                            self.focus_anim = 0.25;
                            self.sync_scroll();
                        }
                        PublicUsersFocus::QuickConnectBtn => {
                            self.users_focus = PublicUsersFocus::ChangeServerBtn;
                            self.focus_anim = 0.25;
                            self.sync_scroll();
                        }
                        PublicUsersFocus::ChangeServerBtn => {}
                    }
                    Vec::new()
                }
                KeyCode::Up => {
                    match self.users_focus {
                        PublicUsersFocus::Avatar(i) if i >= 5 => {
                            self.users_focus = PublicUsersFocus::Avatar(i - 5);
                            self.focus_anim = 0.25;
                            self.sync_scroll();
                        }
                        PublicUsersFocus::ManualLoginBtn if !avatars.is_empty() => {
                            self.users_focus = PublicUsersFocus::Avatar(avatars.len() - 1);
                            self.focus_anim = 0.25;
                            self.sync_scroll();
                        }
                        PublicUsersFocus::QuickConnectBtn => {
                            self.users_focus = PublicUsersFocus::ManualLoginBtn;
                            self.focus_anim = 0.25;
                            self.sync_scroll();
                        }
                        PublicUsersFocus::ChangeServerBtn => {
                            self.users_focus = PublicUsersFocus::QuickConnectBtn;
                            self.focus_anim = 0.25;
                            self.sync_scroll();
                        }
                        _ => {}
                    }
                    Vec::new()
                }
                KeyCode::Ok => self.activate_public_users_target(self.users_focus),
                _ => Vec::new(),
            },
            InputEvent::PointerWheel { delta_y, .. } => {
                if delta_y.abs() > 0.01 {
                    let max_scroll = (self.content_total_height() - LOGICAL_HEIGHT).max(0.0);
                    self.target_scroll_y =
                        (self.target_scroll_y - delta_y * 120.0).clamp(0.0, max_scroll);
                }
                Vec::new()
            }
            InputEvent::PointerMove { x, y, .. } => {
                if *y < 216.0 {
                    return Vec::new();
                }
                let cy = *y + self.scroll_y;
                for (i, r) in avatars.iter().enumerate() {
                    if r.expand(8.0, 22.0).contains(*x, cy) {
                        if self.users_focus != PublicUsersFocus::Avatar(i) {
                            self.users_focus = PublicUsersFocus::Avatar(i);
                            self.focus_anim = 0.35;
                        }
                        return Vec::new();
                    }
                }
                for (f, _, r) in &btns {
                    if r.contains(*x, cy) {
                        if self.users_focus != *f {
                            self.users_focus = *f;
                            self.focus_anim = 0.35;
                        }
                        return Vec::new();
                    }
                }
                Vec::new()
            }
            InputEvent::PointerDown {
                x,
                y,
                button: PointerButton::Primary,
            } => {
                if *y < 216.0 {
                    return Vec::new();
                }
                let cy = *y + self.scroll_y;
                for (i, r) in avatars.iter().enumerate() {
                    if r.expand(8.0, 22.0).contains(*x, cy) {
                        self.users_focus = PublicUsersFocus::Avatar(i);
                        self.focus_anim = 1.0;
                        return self.activate_public_users_target(PublicUsersFocus::Avatar(i));
                    }
                }
                for (f, _, r) in &btns {
                    if r.contains(*x, cy) {
                        self.users_focus = *f;
                        self.focus_anim = 1.0;
                        return self.activate_public_users_target(*f);
                    }
                }
                Vec::new()
            }
            _ => Vec::new(),
        }
    }

    fn cancel_quick_connect(&mut self) -> Vec<AppAction> {
        self.qc_stage = QuickConnectStage::Idle;
        self.step = if self.public_users.is_empty() {
            OnboardingStep::ManualLogin
        } else {
            OnboardingStep::PublicUsers
        };
        self.focus_anim = 0.35;
        vec![AppAction::CancelQuickConnect]
    }

    fn activate_quick_connect(&mut self, target: QuickConnectFocus) -> Vec<AppAction> {
        match target {
            QuickConnectFocus::RetryBtn => {
                if let Some(server) = &self.active_server {
                    self.qc_stage = QuickConnectStage::Initiating;
                    self.qc_poll_elapsed_sec = 0.0;
                    vec![AppAction::StartQuickConnect {
                        server_url: server.base_url.clone(),
                    }]
                } else {
                    self.cancel_quick_connect()
                }
            }
            QuickConnectFocus::CancelBtn => self.cancel_quick_connect(),
        }
    }

    fn handle_quick_connect_input(&mut self, event: &InputEvent) -> Vec<AppAction> {
        let btns = self.quick_connect_buttons();
        match event {
            InputEvent::KeyDown { key, .. } => match key {
                KeyCode::Back => self.cancel_quick_connect(),
                KeyCode::Left if btns.len() > 1 => {
                    self.qc_focus = QuickConnectFocus::RetryBtn;
                    self.focus_anim = 0.25;
                    Vec::new()
                }
                KeyCode::Right if btns.len() > 1 => {
                    self.qc_focus = QuickConnectFocus::CancelBtn;
                    self.focus_anim = 0.25;
                    Vec::new()
                }
                KeyCode::Ok => self.activate_quick_connect(self.qc_focus),
                _ => Vec::new(),
            },
            InputEvent::PointerMove { x, y, .. } => {
                for (f, _, r) in &btns {
                    if r.contains(*x, *y) {
                        self.qc_focus = *f;
                        break;
                    }
                }
                Vec::new()
            }
            InputEvent::PointerDown {
                x,
                y,
                button: PointerButton::Primary,
            } => {
                for (f, _, r) in &btns {
                    if r.contains(*x, *y) {
                        self.qc_focus = *f;
                        return self.activate_quick_connect(*f);
                    }
                }
                Vec::new()
            }
            _ => Vec::new(),
        }
    }

    fn open_login_keyboard(&mut self, target: ActiveKeyboardTarget) {
        let (purpose, hint, initial) = match target {
            ActiveKeyboardTarget::Username => (
                KeyboardPurpose::Username,
                "Enter Jellyfin username",
                self.manual_username.as_str(),
            ),
            ActiveKeyboardTarget::Password => (
                KeyboardPurpose::Password,
                "Enter account password",
                self.manual_password.as_str(),
            ),
        };
        let mut kb = OnScreenKeyboard::new(purpose, hint, UiRect::new(300.0, 586.0, 1320.0, 446.0));
        kb.set_text(initial);
        self.modal_keyboard = Some((target, kb));
    }

    fn submit_manual_login(&mut self) -> Vec<AppAction> {
        let username = self.manual_username.trim().to_string();
        if username.is_empty() {
            self.status_error = Some("username required".to_string());
            self.login_focus = ManualLoginFocus::UsernameField;
            return Vec::new();
        }
        let Some(server) = &self.active_server else {
            self.step = OnboardingStep::ServerSelect;
            return vec![AppAction::DiscoverServers];
        };
        self.status_error = None;
        self.is_authenticating = true;
        vec![AppAction::AuthenticateByName {
            server_url: server.base_url.clone(),
            username,
            password: self.manual_password.clone(),
            remember_me: self.remember_me,
        }]
    }

    fn activate_manual_login_control(&mut self, ctrl: ManualLoginFocus) -> Vec<AppAction> {
        match ctrl {
            ManualLoginFocus::UsernameField => {
                self.open_login_keyboard(ActiveKeyboardTarget::Username);
                Vec::new()
            }
            ManualLoginFocus::PasswordField => {
                self.open_login_keyboard(ActiveKeyboardTarget::Password);
                Vec::new()
            }
            ManualLoginFocus::RememberMeToggle => {
                self.remember_me = !self.remember_me;
                Vec::new()
            }
            ManualLoginFocus::SignInBtn => self.submit_manual_login(),
            ManualLoginFocus::QuickConnectBtn => {
                if let Some(server) = &self.active_server {
                    self.status_error = None;
                    self.qc_stage = QuickConnectStage::Initiating;
                    self.qc_poll_elapsed_sec = 0.0;
                    self.step = OnboardingStep::QuickConnect;
                    vec![AppAction::StartQuickConnect {
                        server_url: server.base_url.clone(),
                    }]
                } else {
                    Vec::new()
                }
            }
            ManualLoginFocus::CancelBtn => {
                self.status_error = None;
                self.step = if self.public_users.is_empty() {
                    OnboardingStep::ServerSelect
                } else {
                    OnboardingStep::PublicUsers
                };
                self.focus_anim = 0.35;
                Vec::new()
            }
        }
    }

    fn handle_manual_login_input(&mut self, event: &InputEvent) -> Vec<AppAction> {
        if let Some((target, mut kb)) = self.modal_keyboard.take() {
            match kb.handle_input(event) {
                KeyboardEvent::Changed(next) => {
                    match target {
                        ActiveKeyboardTarget::Username => self.manual_username = next,
                        ActiveKeyboardTarget::Password => self.manual_password = next,
                    }
                    self.modal_keyboard = Some((target, kb));
                    return Vec::new();
                }
                KeyboardEvent::Submitted(final_val) => match target {
                    ActiveKeyboardTarget::Username => {
                        self.manual_username = final_val;
                        self.login_focus = ManualLoginFocus::PasswordField;
                        self.open_login_keyboard(ActiveKeyboardTarget::Password);
                        return Vec::new();
                    }
                    ActiveKeyboardTarget::Password => {
                        self.manual_password = final_val;
                        self.login_focus = ManualLoginFocus::SignInBtn;
                        return self.submit_manual_login();
                    }
                },
                KeyboardEvent::Cancelled => return Vec::new(),
                KeyboardEvent::RequestPlatformInput {
                    initial_text,
                    hint,
                    secret,
                } => {
                    self.modal_keyboard = Some((target, kb));
                    return vec![AppAction::RequestPlatformTextInput {
                        initial_text,
                        hint,
                        secret,
                    }];
                }
                _ => {
                    self.modal_keyboard = Some((target, kb));
                    return Vec::new();
                }
            }
        }

        let controls = self.manual_login_rects();
        match event {
            InputEvent::KeyDown { key, .. } => {
                // Deduplicate paired KeyDown(Digit) + SDL_TEXTINPUT events from webOS/desktop remotes.
                if let Some(digit) = key.digit_value() {
                    if matches!(
                        self.login_focus,
                        ManualLoginFocus::UsernameField | ManualLoginFocus::PasswordField
                    ) {
                        let ch = char::from(b'0' + digit);
                        if self.suppress_next_keydown_digit.take() == Some(ch) {
                            self.digit_dedup_ttl_sec = 0.0;
                            return Vec::new();
                        }
                        self.suppress_next_text_digit = Some(ch);
                        self.digit_dedup_ttl_sec = 0.10;
                        match self.login_focus {
                            ManualLoginFocus::UsernameField => self.manual_username.push(ch),
                            ManualLoginFocus::PasswordField => self.manual_password.push(ch),
                            _ => {}
                        }
                    }
                    return Vec::new();
                }
                self.suppress_next_text_digit = None;
                self.suppress_next_keydown_digit = None;
                self.digit_dedup_ttl_sec = 0.0;

                match key {
                    KeyCode::Back => {
                        self.activate_manual_login_control(ManualLoginFocus::CancelBtn)
                    }
                    KeyCode::Down => {
                        self.login_focus = match self.login_focus {
                            ManualLoginFocus::UsernameField => ManualLoginFocus::PasswordField,
                            ManualLoginFocus::PasswordField => ManualLoginFocus::RememberMeToggle,
                            ManualLoginFocus::RememberMeToggle => ManualLoginFocus::SignInBtn,
                            ManualLoginFocus::SignInBtn => ManualLoginFocus::QuickConnectBtn,
                            other => other,
                        };
                        self.focus_anim = 0.25;
                        Vec::new()
                    }
                    KeyCode::Up => {
                        self.login_focus = match self.login_focus {
                            ManualLoginFocus::PasswordField => ManualLoginFocus::UsernameField,
                            ManualLoginFocus::RememberMeToggle => ManualLoginFocus::PasswordField,
                            ManualLoginFocus::SignInBtn => ManualLoginFocus::RememberMeToggle,
                            ManualLoginFocus::QuickConnectBtn | ManualLoginFocus::CancelBtn => {
                                ManualLoginFocus::SignInBtn
                            }
                            other => other,
                        };
                        self.focus_anim = 0.25;
                        Vec::new()
                    }
                    KeyCode::Left => {
                        if self.login_focus == ManualLoginFocus::CancelBtn {
                            self.login_focus = ManualLoginFocus::QuickConnectBtn;
                            self.focus_anim = 0.25;
                        }
                        Vec::new()
                    }
                    KeyCode::Right => {
                        if self.login_focus == ManualLoginFocus::QuickConnectBtn {
                            self.login_focus = ManualLoginFocus::CancelBtn;
                            self.focus_anim = 0.25;
                        }
                        Vec::new()
                    }
                    KeyCode::Backspace => {
                        match self.login_focus {
                            ManualLoginFocus::UsernameField => {
                                let _ = self.manual_username.pop();
                            }
                            ManualLoginFocus::PasswordField => {
                                let _ = self.manual_password.pop();
                            }
                            _ => {}
                        }
                        Vec::new()
                    }
                    KeyCode::Ok => self.activate_manual_login_control(self.login_focus),
                    _ => Vec::new(),
                }
            }
            InputEvent::TextInput { text } => {
                let clean: String = text.chars().filter(|c| !c.is_control()).collect();
                if !clean.is_empty()
                    && matches!(
                        self.login_focus,
                        ManualLoginFocus::UsernameField | ManualLoginFocus::PasswordField
                    )
                {
                    let mut chars = clean.chars();
                    if let (Some(ch), None) = (chars.next(), chars.next()) {
                        if ch.is_ascii_digit() {
                            if self.suppress_next_text_digit.take() == Some(ch) {
                                self.digit_dedup_ttl_sec = 0.0;
                                return Vec::new();
                            }
                            self.suppress_next_keydown_digit = Some(ch);
                            self.digit_dedup_ttl_sec = 0.10;
                        } else {
                            self.suppress_next_text_digit = None;
                            self.suppress_next_keydown_digit = None;
                            self.digit_dedup_ttl_sec = 0.0;
                        }
                    } else {
                        self.suppress_next_text_digit = None;
                        self.suppress_next_keydown_digit = None;
                        self.digit_dedup_ttl_sec = 0.0;
                    }
                    match self.login_focus {
                        ManualLoginFocus::UsernameField => self.manual_username.push_str(&clean),
                        ManualLoginFocus::PasswordField => self.manual_password.push_str(&clean),
                        _ => {}
                    }
                }
                Vec::new()
            }
            InputEvent::PointerMove { x, y, .. } => {
                for (ctrl, rect) in &controls {
                    if rect.contains(*x, *y) {
                        if self.login_focus != *ctrl {
                            self.login_focus = *ctrl;
                            self.focus_anim = 0.35;
                        }
                        break;
                    }
                }
                Vec::new()
            }
            InputEvent::PointerDown {
                x,
                y,
                button: PointerButton::Primary,
            } => {
                for (ctrl, rect) in &controls {
                    if rect.contains(*x, *y) {
                        self.login_focus = *ctrl;
                        self.focus_anim = 1.0;
                        return self.activate_manual_login_control(*ctrl);
                    }
                }
                Vec::new()
            }
            _ => Vec::new(),
        }
    }

    pub fn render(&self, canvas: &mut dyn ScreenCanvas) {
        canvas.draw_quad(
            UiRect::new(0.0, 0.0, LOGICAL_WIDTH, LOGICAL_HEIGHT),
            QuadStyle::solid(TvColors::BG_CANVAS, 0.0),
        );
        canvas.draw_gradient(
            UiRect::new(0.0, 0.0, LOGICAL_WIDTH, 320.0),
            UiColor::rgba(0, 164, 220, 18),
            UiColor::TRANSPARENT,
            true,
            0.0,
        );

        match self.step {
            OnboardingStep::ServerSelect => self.render_server_select(canvas),
            OnboardingStep::AddServer => self.render_add_server(canvas),
            OnboardingStep::PublicUsers => self.render_public_users(canvas),
            OnboardingStep::QuickConnect => self.render_quick_connect(canvas),
            OnboardingStep::ManualLogin => self.render_manual_login(canvas),
        }

        if let Some(err) = &self.status_error {
            let banner = UiRect::new(420.0, LOGICAL_HEIGHT - 86.0, 1080.0, 54.0);
            canvas.draw_quad(
                banner,
                QuadStyle::solid(TvColors::ERROR_MAIN.with_alpha(0.92), 6.0)
                    .with_shadow(10.0, TvColors::CARD_SHADOW),
            );
            canvas.draw_text(
                (banner.center().0, banner.y + 15.0),
                err,
                TextStyle::new(18.0, TvColors::TEXT_PRIMARY, FontWeight::Medium)
                    .with_align(TextAlign::Center)
                    .with_max_width(1030.0),
            );
        }
    }

    fn render_brand_lockup(&self, canvas: &mut dyn ScreenCanvas, top_y: f32) {
        let mark_size = 46.0;
        let gap = 14.0;
        let word_w = canvas.measure_text("Beroe", 32.0, FontWeight::Bold);
        let start_x = (LOGICAL_WIDTH - (mark_size + gap + word_w)) * 0.5;
        let mark_rect = UiRect::new(start_x, top_y, mark_size, mark_size);
        paint_beroe_brand_mark(canvas, mark_rect);
        canvas.draw_text(
            (mark_rect.right() + gap, top_y + 6.0),
            "Beroe",
            TextStyle::new(32.0, TvColors::TEXT_PRIMARY, FontWeight::Bold),
        );
    }

    fn render_server_select(&self, canvas: &mut dyn ScreenCanvas) {
        self.render_brand_lockup(canvas, 68.0);
        canvas.draw_text(
            (LOGICAL_WIDTH * 0.5, 142.0),
            "Select Server",
            TextStyle::new(34.0, TvColors::TEXT_PRIMARY, FontWeight::Bold)
                .with_align(TextAlign::Center),
        );
        let focused_saved_card = matches!(
            self.server_focus,
            ServerSelectFocus::Card(i) if self.merged_servers.get(i).is_some_and(|s| s.is_saved)
        );
        let subtitle = if self.is_connecting || self.is_authenticating {
            "Connecting to Jellyfin server..."
        } else if self.is_discovering && self.merged_servers.is_empty() {
            "Scanning local network for Jellyfin servers (UDP 7359)..."
        } else if focused_saved_card {
            "Press OK to connect, or press Menu to remove this saved server"
        } else {
            "Choose a discovered server below or add a server URL manually"
        };
        canvas.draw_text(
            (LOGICAL_WIDTH * 0.5, 192.0),
            subtitle,
            TextStyle::new(18.0, TvColors::TEXT_SECONDARY, FontWeight::Regular)
                .with_align(TextAlign::Center),
        );

        let cards = self.server_card_rects();
        let eased = ease_out_cubic(self.focus_anim);
        let need_clip = self.scroll_y > 0.5 || self.content_total_height() > LOGICAL_HEIGHT;
        if need_clip {
            canvas.push_clip(UiRect::new(
                0.0,
                222.0,
                LOGICAL_WIDTH,
                LOGICAL_HEIGHT - 222.0,
            ));
        }

        if cards.is_empty() {
            let empty_box = UiRect::new(560.0, 274.0 - self.scroll_y, 800.0, 122.0);
            canvas.draw_quad(
                empty_box,
                QuadStyle::solid(TvColors::BG_SURFACE, 8.0).with_border(1.0, TvColors::DIVIDER),
            );
            let msg = if self.is_discovering {
                "Searching LAN..."
            } else {
                "No local Jellyfin servers found yet. Select Add Server to enter your URL."
            };
            canvas.draw_text(
                (empty_box.center().0, empty_box.y + 48.0),
                msg,
                TextStyle::new(18.5, TvColors::TEXT_SECONDARY, FontWeight::Regular)
                    .with_align(TextAlign::Center)
                    .with_max_width(740.0),
            );
        }

        for (idx, (entry, raw_rect)) in self.merged_servers.iter().zip(cards.iter()).enumerate() {
            let rect = UiRect::new(
                raw_rect.x,
                raw_rect.y - self.scroll_y,
                raw_rect.w,
                raw_rect.h,
            );
            if rect.bottom() < 200.0 || rect.y > LOGICAL_HEIGHT + 40.0 {
                continue;
            }
            let focused = self.server_focus == ServerSelectFocus::Card(idx);
            let f_prog = if focused { eased } else { 0.0 };
            let draw_rect = rect.scaled_from_center(1.0 + 0.05 * f_prog);

            if focused {
                canvas.draw_quad(
                    draw_rect.expand(6.0, 6.0),
                    QuadStyle::solid(UiColor::TRANSPARENT, 13.0)
                        .with_border(4.0, TvColors::ACCENT.with_alpha(f_prog))
                        .with_shadow(12.0 * f_prog, TvColors::ACCENT.with_alpha(0.30)),
                );
            }

            let fill = if focused {
                TvColors::BG_CARD
            } else {
                TvColors::BG_PAPER
            };
            canvas.draw_quad(
                draw_rect,
                QuadStyle::solid(fill, 6.0)
                    .with_border(1.0, TvColors::DIVIDER)
                    .with_shadow(6.0, TvColors::CARD_SHADOW),
            );

            let badge = UiRect::new(draw_rect.x + 22.0, draw_rect.y + 24.0, 44.0, 44.0);
            paint_beroe_brand_mark(canvas, badge);

            let display_name = if entry.endpoint.name.is_empty() {
                "Jellyfin Server"
            } else {
                &entry.endpoint.name
            };
            canvas.draw_text(
                (badge.right() + 16.0, draw_rect.y + 26.0),
                display_name,
                TextStyle::new(22.0, TvColors::TEXT_PRIMARY, FontWeight::Bold)
                    .with_max_width(draw_rect.w - 104.0),
            );
            canvas.draw_text(
                (draw_rect.x + 24.0, draw_rect.y + 86.0),
                &entry.endpoint.base_url,
                TextStyle::new(16.5, TvColors::TEXT_SECONDARY, FontWeight::Regular)
                    .with_max_width(draw_rect.w - 48.0),
            );

            let pill_y = draw_rect.bottom() - 38.0;
            let mut pill_x = draw_rect.x + 24.0;
            if entry.is_lan_discovered {
                let p = UiRect::new(pill_x, pill_y, 64.0, 24.0);
                canvas.draw_quad(p, QuadStyle::solid(TvColors::ACCENT, 12.0));
                canvas.draw_text(
                    (p.center().0, p.y + 4.0),
                    "LAN",
                    TextStyle::new(13.5, TvColors::ACCENT_CONTRAST, FontWeight::Bold)
                        .with_align(TextAlign::Center),
                );
                pill_x += 74.0;
            }
            if entry.is_saved {
                let p = UiRect::new(pill_x, pill_y, 74.0, 24.0);
                canvas.draw_quad(p, QuadStyle::solid(TvColors::BG_RAISED_BUTTON, 12.0));
                canvas.draw_text(
                    (p.center().0, p.y + 4.0),
                    "Saved",
                    TextStyle::new(13.5, TvColors::TEXT_PRIMARY, FontWeight::Medium)
                        .with_align(TextAlign::Center),
                );
                pill_x += 84.0;
            }
            if let Some(ver) = entry.endpoint.version.as_deref().filter(|v| !v.is_empty()) {
                canvas.draw_text(
                    (pill_x + 4.0, pill_y + 3.5),
                    &format!("v{ver}"),
                    TextStyle::new(14.5, TvColors::TEXT_MUTED, FontWeight::Regular),
                );
            }
        }

        for (focus, label, raw_rect) in self.server_action_buttons() {
            let rect = UiRect::new(
                raw_rect.x,
                raw_rect.y - self.scroll_y,
                raw_rect.w,
                raw_rect.h,
            );
            if rect.bottom() < 200.0 || rect.y > LOGICAL_HEIGHT + 40.0 {
                continue;
            }
            let f_prog = if self.server_focus == focus {
                self.focus_anim
            } else {
                0.0
            };
            paint_tv_button(
                canvas,
                rect,
                label,
                f_prog,
                focus == ServerSelectFocus::AddServerBtn,
                6.0,
            );
        }

        if need_clip {
            canvas.pop_clip();
        }
    }

    fn render_add_server(&self, canvas: &mut dyn ScreenCanvas) {
        self.render_brand_lockup(canvas, 54.0);
        canvas.draw_text(
            (LOGICAL_WIDTH * 0.5, 122.0),
            "Connect to Server",
            TextStyle::new(32.0, TvColors::TEXT_PRIMARY, FontWeight::Bold)
                .with_align(TextAlign::Center),
        );
        canvas.draw_text(
            (LOGICAL_WIDTH * 0.5, 168.0),
            "Enter your Jellyfin server URL (HTTP, HTTPS, custom port, or subpath)",
            TextStyle::new(17.5, TvColors::TEXT_SECONDARY, FontWeight::Regular)
                .with_align(TextAlign::Center),
        );

        let (url_box, connect_btn, cancel_btn) = self.add_server_controls();
        let url_focused = matches!(
            self.add_focus,
            AddServerFocus::UrlBox | AddServerFocus::Keyboard
        );
        canvas.draw_quad(
            url_box,
            QuadStyle::solid(TvColors::BG_SURFACE, 6.0).with_border(
                if url_focused { 2.5 } else { 1.5 },
                if url_focused {
                    TvColors::ACCENT
                } else {
                    TvColors::DIVIDER
                },
            ),
        );

        if self.url_input.is_empty() {
            canvas.draw_text(
                (url_box.x + 22.0, url_box.y + 20.0),
                "https://jellyfin.example.com or http://192.168.1.50:8096",
                TextStyle::new(21.0, TvColors::TEXT_MUTED, FontWeight::Regular)
                    .with_max_width(url_box.w - 44.0),
            );
        } else {
            canvas.draw_text(
                (url_box.x + 22.0, url_box.y + 20.0),
                &self.url_input,
                TextStyle::new(22.0, TvColors::TEXT_PRIMARY, FontWeight::Medium)
                    .with_max_width(url_box.w - 44.0),
            );
        }

        paint_tv_button(
            canvas,
            connect_btn,
            if self.is_connecting {
                "Connecting..."
            } else {
                "Connect"
            },
            if self.add_focus == AddServerFocus::ConnectBtn {
                self.focus_anim
            } else {
                0.0
            },
            true,
            6.0,
        );
        paint_tv_button(
            canvas,
            cancel_btn,
            "Cancel",
            if self.add_focus == AddServerFocus::CancelBtn {
                self.focus_anim
            } else {
                0.0
            },
            false,
            6.0,
        );

        self.url_keyboard
            .render(canvas, self.add_focus == AddServerFocus::Keyboard);
    }

    fn render_public_users(&self, canvas: &mut dyn ScreenCanvas) {
        self.render_brand_lockup(canvas, 56.0);
        canvas.draw_text(
            (LOGICAL_WIDTH * 0.5, 126.0),
            "Sign In",
            TextStyle::new(34.0, TvColors::TEXT_PRIMARY, FontWeight::Bold)
                .with_align(TextAlign::Center),
        );
        if let Some(srv) = &self.active_server {
            let srv_label = if srv.name.is_empty() {
                srv.base_url.clone()
            } else {
                format!("{} ({})", srv.name, srv.base_url)
            };
            canvas.draw_text(
                (LOGICAL_WIDTH * 0.5, 174.0),
                &srv_label,
                TextStyle::new(17.5, TvColors::TEXT_SECONDARY, FontWeight::Regular)
                    .with_align(TextAlign::Center),
            );
        }

        let avatars = self.public_user_avatar_rects();
        let need_clip = self.scroll_y > 0.5 || self.content_total_height() > LOGICAL_HEIGHT;
        if need_clip {
            canvas.push_clip(UiRect::new(
                0.0,
                212.0,
                LOGICAL_WIDTH,
                LOGICAL_HEIGHT - 212.0,
            ));
        }

        for (idx, (user, raw_rect)) in self.public_users.iter().zip(avatars.iter()).enumerate() {
            let rect = UiRect::new(
                raw_rect.x,
                raw_rect.y - self.scroll_y,
                raw_rect.w,
                raw_rect.h,
            );
            if rect.bottom() + 64.0 < 200.0 || rect.y > LOGICAL_HEIGHT + 40.0 {
                continue;
            }
            let focused = self.users_focus == PublicUsersFocus::Avatar(idx);
            let cache_key = user
                .primary_image_tag
                .as_deref()
                .filter(|t| !t.is_empty())
                .map(|t| self.public_user_avatar_key(&user.id, t));
            let has_saved_token = self
                .active_server
                .as_ref()
                .is_some_and(|srv| self.saved_session_for_user(srv, &user.id).is_some());
            let secondary = if has_saved_token {
                Some("Saved session")
            } else if user.has_password || user.has_configured_password {
                Some("Password protected")
            } else {
                None
            };

            paint_media_card(
                canvas,
                &MediaCardSpec {
                    image_rect: rect,
                    aspect: CardAspect::Square1x1,
                    image_cache_key: cache_key.as_deref(),
                    fallback_seed: &user.id,
                    primary_text: &user.name,
                    secondary_text: secondary,
                    progress_ratio: 0.0,
                    played: false,
                    unplayed_count: None,
                    focus_progress: if focused { self.focus_anim } else { 0.0 },
                    overlay_center_label: false,
                },
            );
        }

        for (focus, label, raw_rect) in self.public_users_block_buttons() {
            let rect = UiRect::new(
                raw_rect.x,
                raw_rect.y - self.scroll_y,
                raw_rect.w,
                raw_rect.h,
            );
            if rect.bottom() < 200.0 || rect.y > LOGICAL_HEIGHT + 40.0 {
                continue;
            }
            let f_prog = if self.users_focus == focus {
                self.focus_anim
            } else {
                0.0
            };
            paint_tv_button(canvas, rect, label, f_prog, false, 6.0);
        }

        if need_clip {
            canvas.pop_clip();
        }
    }

    fn render_quick_connect(&self, canvas: &mut dyn ScreenCanvas) {
        canvas.draw_quad(
            UiRect::new(0.0, 0.0, LOGICAL_WIDTH, LOGICAL_HEIGHT),
            QuadStyle::solid(TvColors::BACKDROP_SCRIM, 0.0),
        );

        let modal = UiRect::new(560.0, 210.0, 800.0, 580.0);
        canvas.draw_quad(
            modal,
            QuadStyle::solid(TvColors::BG_PAPER, 10.0)
                .with_border(1.5, TvColors::DIVIDER)
                .with_shadow(24.0, UiColor::rgba(0, 0, 0, 165)),
        );

        canvas.draw_text(
            (modal.center().0, modal.y + 42.0),
            "Quick Connect",
            TextStyle::new(32.0, TvColors::TEXT_PRIMARY, FontWeight::Bold)
                .with_align(TextAlign::Center),
        );
        canvas.draw_text(
            (modal.center().0, modal.y + 100.0),
            "1. Open Jellyfin on your phone, tablet, or computer",
            TextStyle::new(18.5, TvColors::TEXT_SECONDARY, FontWeight::Regular)
                .with_align(TextAlign::Center),
        );
        canvas.draw_text(
            (modal.center().0, modal.y + 132.0),
            "2. Open User Menu -> Quick Connect and enter the 6-digit code below:",
            TextStyle::new(18.5, TvColors::TEXT_SECONDARY, FontWeight::Regular)
                .with_align(TextAlign::Center),
        );

        match &self.qc_stage {
            QuickConnectStage::WaitingForApproval { code, .. } => {
                let chars: Vec<char> = code.chars().collect();
                let count = chars.len().max(6);
                let tile_w = 82.0;
                let tile_h = 104.0;
                let gap = 16.0;
                let total_w = (count as f32) * tile_w + ((count - 1) as f32) * gap;
                let start_x = modal.center().0 - total_w * 0.5;
                let tile_y = modal.y + 206.0;

                for i in 0..count {
                    let ch = chars.get(i).copied().unwrap_or('-');
                    let tile = UiRect::new(
                        start_x + (i as f32) * (tile_w + gap),
                        tile_y,
                        tile_w,
                        tile_h,
                    );
                    canvas.draw_quad(
                        tile,
                        QuadStyle::solid(TvColors::BG_CARD, 8.0)
                            .with_border(2.5, TvColors::ACCENT)
                            .with_shadow(8.0, TvColors::ACCENT.with_alpha(0.22)),
                    );
                    let mut buf = [0u8; 4];
                    let s = ch.encode_utf8(&mut buf);
                    canvas.draw_text(
                        (tile.center().0, tile.y + 22.0),
                        s,
                        TextStyle::new(48.0, TvColors::TEXT_PRIMARY, FontWeight::Bold)
                            .with_align(TextAlign::Center),
                    );
                }

                let pulse_alpha =
                    0.55 + 0.45 * ((self.pulse_sec * std::f32::consts::PI).sin().abs());
                canvas.draw_text(
                    (modal.center().0, tile_y + tile_h + 36.0),
                    "Waiting for approval on your other device...",
                    TextStyle::new(
                        18.0,
                        TvColors::ACCENT.with_alpha(pulse_alpha),
                        FontWeight::Medium,
                    )
                    .with_align(TextAlign::Center),
                );
            }
            QuickConnectStage::Initiating | QuickConnectStage::Idle => {
                canvas.draw_text(
                    (modal.center().0, modal.y + 258.0),
                    "Requesting Quick Connect code...",
                    TextStyle::new(22.0, TvColors::TEXT_PRIMARY, FontWeight::Medium)
                        .with_align(TextAlign::Center),
                );
            }
            QuickConnectStage::ExchangingSecret { .. } | QuickConnectStage::Authenticated(_) => {
                canvas.draw_text(
                    (modal.center().0, modal.y + 258.0),
                    "Authorized. Completing sign-in...",
                    TextStyle::new(22.0, TvColors::ACCENT, FontWeight::Bold)
                        .with_align(TextAlign::Center),
                );
            }
            QuickConnectStage::Disabled => {
                canvas.draw_text(
                    (modal.center().0, modal.y + 258.0),
                    "Quick Connect is disabled on this server. Use Manual Login.",
                    TextStyle::new(20.0, TvColors::ERROR_MAIN, FontWeight::Medium)
                        .with_align(TextAlign::Center)
                        .with_max_width(700.0),
                );
            }
            QuickConnectStage::Failed { message } => {
                canvas.draw_text(
                    (modal.center().0, modal.y + 258.0),
                    message,
                    TextStyle::new(20.0, TvColors::ERROR_MAIN, FontWeight::Medium)
                        .with_align(TextAlign::Center)
                        .with_max_width(700.0),
                );
            }
        }

        for (focus, label, rect) in self.quick_connect_buttons() {
            let f_prog = if self.qc_focus == focus {
                self.focus_anim
            } else {
                0.0
            };
            paint_tv_button(
                canvas,
                rect,
                label,
                f_prog,
                focus == QuickConnectFocus::RetryBtn,
                6.0,
            );
        }
    }

    fn render_manual_login(&self, canvas: &mut dyn ScreenCanvas) {
        let panel_top = if self.modal_keyboard.is_some() {
            64.0
        } else {
            190.0
        };
        let panel = UiRect::new((LOGICAL_WIDTH - 640.0) * 0.5, panel_top, 640.0, 526.0);
        canvas.draw_quad(
            panel,
            QuadStyle::solid(TvColors::BG_PAPER, 10.0)
                .with_border(1.5, TvColors::DIVIDER)
                .with_shadow(20.0, TvColors::CARD_SHADOW),
        );

        canvas.draw_text(
            (panel.center().0, panel.y + 34.0),
            "Manual Sign In",
            TextStyle::new(30.0, TvColors::TEXT_PRIMARY, FontWeight::Bold)
                .with_align(TextAlign::Center),
        );
        if let Some(srv) = &self.active_server {
            canvas.draw_text(
                (panel.center().0, panel.y + 76.0),
                &srv.base_url,
                TextStyle::new(16.5, TvColors::TEXT_SECONDARY, FontWeight::Regular)
                    .with_align(TextAlign::Center)
                    .with_max_width(560.0),
            );
        }

        let controls = self.manual_login_rects();
        let username_rect = controls[0].1;
        let password_rect = controls[1].1;
        let remember_rect = controls[2].1;
        let signin_rect = controls[3].1;
        let qc_rect = controls[4].1;
        let cancel_rect = controls[5].1;

        canvas.draw_text(
            (username_rect.x, username_rect.y - 26.0),
            "Username",
            TextStyle::new(16.0, TvColors::TEXT_SECONDARY, FontWeight::Medium),
        );
        let u_focus =
            self.modal_keyboard.is_none() && self.login_focus == ManualLoginFocus::UsernameField;
        canvas.draw_quad(
            username_rect,
            QuadStyle::solid(TvColors::BG_CANVAS, 6.0).with_border(
                if u_focus { 2.5 } else { 1.5 },
                if u_focus {
                    TvColors::ACCENT
                } else {
                    TvColors::DIVIDER
                },
            ),
        );
        if self.manual_username.is_empty() {
            canvas.draw_text(
                (username_rect.x + 18.0, username_rect.y + 18.0),
                "Press OK to enter username",
                TextStyle::new(18.5, TvColors::TEXT_MUTED, FontWeight::Regular),
            );
        } else {
            canvas.draw_text(
                (username_rect.x + 18.0, username_rect.y + 18.0),
                &self.manual_username,
                TextStyle::new(19.5, TvColors::TEXT_PRIMARY, FontWeight::Medium)
                    .with_max_width(username_rect.w - 36.0),
            );
        }

        canvas.draw_text(
            (password_rect.x, password_rect.y - 26.0),
            "Password",
            TextStyle::new(16.0, TvColors::TEXT_SECONDARY, FontWeight::Medium),
        );
        let p_focus =
            self.modal_keyboard.is_none() && self.login_focus == ManualLoginFocus::PasswordField;
        canvas.draw_quad(
            password_rect,
            QuadStyle::solid(TvColors::BG_CANVAS, 6.0).with_border(
                if p_focus { 2.5 } else { 1.5 },
                if p_focus {
                    TvColors::ACCENT
                } else {
                    TvColors::DIVIDER
                },
            ),
        );
        if self.manual_password.is_empty() {
            canvas.draw_text(
                (password_rect.x + 18.0, password_rect.y + 18.0),
                "Press OK to enter password (leave blank if none)",
                TextStyle::new(18.0, TvColors::TEXT_MUTED, FontWeight::Regular)
                    .with_max_width(password_rect.w - 36.0),
            );
        } else {
            let masked = "*".repeat(self.manual_password.chars().count());
            canvas.draw_text(
                (password_rect.x + 18.0, password_rect.y + 18.0),
                &masked,
                TextStyle::new(20.0, TvColors::TEXT_PRIMARY, FontWeight::Bold)
                    .with_max_width(password_rect.w - 36.0),
            );
        }

        let r_focus =
            self.modal_keyboard.is_none() && self.login_focus == ManualLoginFocus::RememberMeToggle;
        let box_rect = UiRect::new(remember_rect.x, remember_rect.y + 7.0, 28.0, 28.0);
        canvas.draw_quad(
            box_rect,
            QuadStyle::solid(
                if self.remember_me {
                    TvColors::ACCENT
                } else {
                    TvColors::BG_CANVAS
                },
                5.0,
            )
            .with_border(
                2.0,
                if r_focus {
                    TvColors::ACCENT
                } else {
                    TvColors::DIVIDER
                },
            ),
        );
        if self.remember_me {
            paint_checkmark_glyph(
                canvas,
                box_rect.center().0 - 1.0,
                box_rect.center().1 + 0.5,
                14.0,
                TvColors::ACCENT_CONTRAST,
            );
        }
        canvas.draw_text(
            (box_rect.right() + 14.0, remember_rect.y + 9.0),
            "Remember me",
            TextStyle::new(
                18.0,
                if r_focus {
                    TvColors::ACCENT
                } else {
                    TvColors::TEXT_PRIMARY
                },
                FontWeight::Medium,
            ),
        );

        let active_btn = |ctrl: ManualLoginFocus| -> f32 {
            if self.modal_keyboard.is_none() && self.login_focus == ctrl {
                self.focus_anim
            } else {
                0.0
            }
        };

        paint_tv_button(
            canvas,
            signin_rect,
            if self.is_authenticating {
                "Signing In..."
            } else {
                "Sign In"
            },
            active_btn(ManualLoginFocus::SignInBtn),
            true,
            6.0,
        );
        paint_tv_button(
            canvas,
            qc_rect,
            "Quick Connect",
            active_btn(ManualLoginFocus::QuickConnectBtn),
            false,
            6.0,
        );
        paint_tv_button(
            canvas,
            cancel_rect,
            "Cancel",
            active_btn(ManualLoginFocus::CancelBtn),
            false,
            6.0,
        );

        if let Some((_, kb)) = &self.modal_keyboard {
            kb.render(canvas, true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn key_down(key: KeyCode) -> InputEvent {
        InputEvent::KeyDown { key, repeat: false }
    }

    #[test]
    fn onboarding_flows_through_discovery_public_users_and_quick_connect_polling() {
        let mut screen = OnboardingScreen::new();
        let boot = screen.bootstrap_from_saved(&SavedAccountsState::default());
        assert_eq!(boot, vec![AppAction::DiscoverServers]);
        assert_eq!(screen.step(), OnboardingStep::ServerSelect);

        let disc = DiscoveredServer {
            id: "srv-1".to_string(),
            name: "Cinema".to_string(),
            address: "https://jellyfin.example.org".to_string(),
            endpoint_address: None,
            version: Some("10.9.11".to_string()),
        };
        let _ = screen.apply_event(&CoreEvent::ServersDiscovered {
            servers: vec![disc],
        });
        assert_eq!(screen.server_cards().len(), 1);

        let connect_actions = screen.handle_input(&key_down(KeyCode::Ok));
        assert_eq!(connect_actions.len(), 2);
        assert!(matches!(
            &connect_actions[1],
            AppAction::LoadPublicUsers { .. }
        ));

        let _ = screen.apply_event(&CoreEvent::PublicUsersLoaded {
            server_url: "https://jellyfin.example.org".to_string(),
            users: vec![
                PublicUser {
                    id: "u-guest".to_string(),
                    name: "LivingRoom".to_string(),
                    has_password: false,
                    ..Default::default()
                },
                PublicUser {
                    id: "u-admin".to_string(),
                    name: "Admin".to_string(),
                    has_password: true,
                    ..Default::default()
                },
            ],
        });
        assert_eq!(screen.step(), OnboardingStep::PublicUsers);

        let guest_auth = screen.handle_input(&key_down(KeyCode::Ok));
        assert_eq!(
            guest_auth,
            vec![AppAction::AuthenticateByName {
                server_url: "https://jellyfin.example.org".to_string(),
                username: "LivingRoom".to_string(),
                password: String::new(),
                remember_me: true,
            }]
        );

        let _ = screen.handle_input(&key_down(KeyCode::Right));
        let _ = screen.handle_input(&key_down(KeyCode::Ok));
        assert_eq!(screen.step(), OnboardingStep::ManualLogin);

        screen.set_step(OnboardingStep::QuickConnect);
        let _ = screen.apply_event(&CoreEvent::QuickConnectUpdated {
            stage: QuickConnectStage::WaitingForApproval {
                code: "482910".to_string(),
                secret: "sec-xyz".to_string(),
                poll_interval_ms: 3000,
            },
        });
        assert!(screen.tick(2.0).is_empty());
        assert_eq!(
            screen.tick(1.1),
            vec![AppAction::PollQuickConnect {
                server_url: "https://jellyfin.example.org".to_string(),
                secret: "sec-xyz".to_string(),
            }]
        );
    }

    #[test]
    fn onboarding_forgets_saved_server_and_accepts_remote_digits() {
        let mut screen = OnboardingScreen::new();
        let saved = SavedAccountsState {
            servers: vec![ServerEndpoint::new(
                "LAN Server",
                "http://192.168.1.50:8096",
            )],
            ..Default::default()
        };
        let _ = screen.bootstrap_from_saved(&saved);

        let _ = screen.apply_event(&CoreEvent::ServersDiscovered {
            servers: vec![DiscoveredServer {
                id: "srv-lan-1".to_string(),
                name: "LAN Server".to_string(),
                address: "http://192.168.1.50:8096".to_string(),
                endpoint_address: None,
                version: Some("10.9.11".to_string()),
            }],
        });
        assert!(screen.server_cards()[0].is_saved);
        let menu_remove = screen.handle_input(&key_down(KeyCode::Menu));
        assert_eq!(
            menu_remove,
            vec![AppAction::RemoveServer {
                server_id: "http://192.168.1.50:8096".to_string(),
            }]
        );
        assert!(!screen.server_cards()[0].is_saved);

        let _ = screen.bootstrap_from_saved(&saved);
        for key in [KeyCode::Down, KeyCode::Right, KeyCode::Right] {
            let _ = screen.handle_input(&key_down(key));
        }
        let forget_actions = screen.handle_input(&key_down(KeyCode::Ok));
        assert_eq!(
            forget_actions,
            vec![AppAction::RemoveServer {
                server_id: "http://192.168.1.50:8096".to_string(),
            }]
        );
        let _ = screen.handle_input(&key_down(KeyCode::Ok));
        assert_eq!(screen.step(), OnboardingStep::AddServer);
        let _ = screen.handle_input(&InputEvent::PointerDown {
            x: 20.0,
            y: 20.0,
            button: PointerButton::Back,
        });
        assert_eq!(screen.step(), OnboardingStep::ServerSelect);

        let _ = screen.apply_event(&CoreEvent::ServerConnected {
            server: ServerEndpoint::new("Jellyfin", "https://jellyfin.example.org"),
        });
        let _ = screen.apply_event(&CoreEvent::PublicUsersLoaded {
            server_url: "https://jellyfin.example.org".to_string(),
            users: Vec::new(),
        });
        assert_eq!(screen.step(), OnboardingStep::ManualLogin);
        for key in [
            KeyCode::Digit4,
            KeyCode::Digit2,
            KeyCode::Down,
            KeyCode::Digit9,
            KeyCode::Digit0,
            KeyCode::Down,
            KeyCode::Down,
        ] {
            let _ = screen.handle_input(&key_down(key));
        }
        let login = screen.handle_input(&key_down(KeyCode::Ok));
        assert_eq!(
            login,
            vec![AppAction::AuthenticateByName {
                server_url: "https://jellyfin.example.org".to_string(),
                username: "42".to_string(),
                password: "90".to_string(),
                remember_me: true,
            }]
        );
    }

    #[test]
    fn onboarding_resumes_saved_tokens_scopes_avatar_keys_and_re_requests_evicted_avatars() {
        let mut screen = OnboardingScreen::new();
        let mut ep_a = ServerEndpoint::new("Server A", "https://a.example.org");
        ep_a.id = Some("srv-a".to_string());
        let mut ep_b = ServerEndpoint::new("Server B", "https://b.example.org");
        ep_b.id = Some("srv-b".to_string());
        let sess_b = AuthSession {
            server_id: "srv-b".to_string(),
            server_url: "https://b.example.org".to_string(),
            server_name: "Server B".to_string(),
            user_id: "u-bob".to_string(),
            username: "Bob".to_string(),
            access_token: "tok-b".to_string(),
            device_id: "dev-1".to_string(),
            primary_image_tag: Some("tag-bob".to_string()),
            last_used_unix_ms: None,
        };
        let _ = screen.bootstrap_from_saved(&SavedAccountsState {
            servers: vec![ep_a.clone(), ep_b.clone()],
            sessions: vec![sess_b.clone()],
            ..Default::default()
        });

        // Move to card 1 (Server B) -> single saved session resumes directly.
        let _ = screen.handle_input(&key_down(KeyCode::Right));
        assert_eq!(
            screen.handle_input(&key_down(KeyCode::Ok)),
            vec![AppAction::ResumeSession { session: sess_b }]
        );

        // Public users avatar keys are server-scoped and re-requested on tick after eviction.
        let reqs = screen.apply_event(&CoreEvent::PublicUsersLoaded {
            server_url: "https://b.example.org".to_string(),
            users: vec![PublicUser {
                id: "u-bob".to_string(),
                name: "Bob".to_string(),
                has_password: true,
                primary_image_tag: Some("tag-bob".to_string()),
                ..Default::default()
            }],
        });
        assert_eq!(reqs.len(), 1);
        assert!(matches!(
            &reqs[0],
            AppAction::RequestImage { cache_key, .. }
                if cache_key == "user:srv-b:u-bob:Primary:tag-bob:w300"
        ));
        assert!(screen.tick(0.05).is_empty());
        screen.sync_resident_images(|_| false);
        let re_req = screen.tick(0.05);
        assert_eq!(re_req, reqs);
    }
}
