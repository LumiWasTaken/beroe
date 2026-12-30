use std::collections::VecDeque;
use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use beroe_backend::{
    AudioCapabilities, CodecCapabilities, LogLevel, NullVideoPlayerBackend, PlatformServices,
    PlayerEvent, RenderMode, VideoPlayerBackend,
};
use beroe_models::{
    AppAction, AuthSession, CollectionType, CoreEvent, ImageType, LibraryQuery, MediaItem,
    MediaItemKind, PlaybackPlan, PlaybackProgressReport, PlaybackReportEvent, QuickConnectStage,
    SavedAccountsState, ServerEndpoint, SubtitleDelivery, SubtitleTrackData, UserSettings,
};

use crate::auth::{AuthError, QuickConnectStateMachine};
use crate::catalog::{
    ImageFormat, ImageUrlParams, DEFAULT_BACKDROP_QUALITY, DEFAULT_IMAGE_QUALITY,
};
use crate::discovery::{connect_and_verify_server, DEFAULT_DISCOVERY_TIMEOUT};
use crate::http::ClientIdentity;
use crate::playback::{
    build_progress_report, subtitle_stream_prefers_native_embed,
    subtitle_switch_requires_renegotiation, PlaybackError, PlaybackRequest, SubtitleSelection,
};
use crate::store::ConfigStore;
use crate::subtitles::fetch_subtitle_track_data;
use crate::{CoreError, CoreResult, ImageCache, JellyfinClient};

pub const DEFAULT_PLAYBACK_HEARTBEAT_INTERVAL: Duration = Duration::from_secs(10);
pub const TV_PLAYBACK_RAM_CACHE_FLOOR_BYTES: usize = 4 * 1024 * 1024;

const FALLBACK_BOOTSTRAP_URL: &str = "http://127.0.0.1:8096";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RuntimeConfig {
    pub heartbeat_interval: Duration,
    pub discovery_timeout: Duration,
    pub image_workers: usize,
    pub image_queue_capacity: usize,
    pub playback_ram_cache_floor_bytes: usize,
    pub shrink_cache_during_playback: bool,
    pub auto_bootstrap: bool,
}

impl Default for RuntimeConfig {
    fn default() -> Self {
        Self {
            heartbeat_interval: DEFAULT_PLAYBACK_HEARTBEAT_INTERVAL,
            discovery_timeout: DEFAULT_DISCOVERY_TIMEOUT,
            image_workers: 2,
            image_queue_capacity: 64,
            playback_ram_cache_floor_bytes: TV_PLAYBACK_RAM_CACHE_FLOOR_BYTES,
            shrink_cache_during_playback: true,
            auto_bootstrap: true,
        }
    }
}

impl RuntimeConfig {
    pub fn from_platform(platform: &dyn PlatformServices) -> Self {
        Self {
            shrink_cache_during_playback: platform.is_low_memory_device(),
            ..Self::default()
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RuntimeStep {
    pub core_events: Vec<CoreEvent>,
    pub player_events: Vec<PlayerEvent>,
    pub frame_ready: bool,
    pub should_exit: bool,
    pub text_input_request: Option<(String, String, bool)>,
}

struct ImageJob {
    cache_key: String,
    item_id: String,
    image_type: ImageType,
    tag: Option<String>,
    max_width: u32,
    max_height: Option<u32>,
}

struct ImageWorkQueue {
    state: Mutex<(VecDeque<ImageJob>, usize, bool)>,
    wake: Condvar,
}

impl ImageWorkQueue {
    fn new(capacity: usize) -> Self {
        let cap = capacity.max(1);
        Self {
            state: Mutex::new((VecDeque::with_capacity(cap), cap, false)),
            wake: Condvar::new(),
        }
    }

    fn push(&self, job: ImageJob) {
        let mut g = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if g.2 || g.0.iter().any(|j| j.cache_key == job.cache_key) {
            return;
        }
        while g.0.len() >= g.1 {
            g.0.pop_front();
        }
        g.0.push_back(job);
        drop(g);
        self.wake.notify_one();
    }

    fn pop(&self) -> Option<ImageJob> {
        let mut g = self.state.lock().unwrap_or_else(|p| p.into_inner());
        loop {
            if let Some(job) = g.0.pop_front() {
                return Some(job);
            }
            if g.2 {
                return None;
            }
            g = self.wake.wait(g).unwrap_or_else(|p| p.into_inner());
        }
    }

    fn close(&self) {
        let mut g = self.state.lock().unwrap_or_else(|p| p.into_inner());
        g.2 = true;
        g.0.clear();
        drop(g);
        self.wake.notify_all();
    }
}

enum ControlCommand {
    StartupBootstrap(Option<AuthSession>),
    Action(AppAction),
    ClearSession,
    Search {
        query: String,
        generation: u64,
    },
    StartPlayback {
        request_id: u64,
        item_id: String,
        media_source_id: Option<String>,
        start_position_ms: Option<u64>,
        audio_stream_index: Option<u32>,
        subtitle_selection: SubtitleSelection,
        disable_av1: bool,
    },
    FetchSubtitleTrack {
        plan: Box<PlaybackPlan>,
        stream_index: u32,
    },
    ReportPlaying(PlaybackProgressReport),
    ReportProgress(PlaybackProgressReport),
    StopSession {
        plan: Box<PlaybackPlan>,
        position_ms: u64,
        failed: bool,
    },
    StopActiveEncodings(String),
    FinishAndAutoplay {
        plan: Box<PlaybackPlan>,
        position_ms: u64,
        autoplay_request_id: Option<u64>,
    },
    Shutdown,
}

enum WorkerOutput {
    Event(CoreEvent),
    StartupAuthenticated(AuthSession),
    AccountsUpdated(SavedAccountsState),
    PlaybackNegotiated {
        request_id: u64,
        plan: Box<PlaybackPlan>,
        external_subtitles: Option<SubtitleTrackData>,
    },
    AutoplayExhausted {
        request_id: Option<u64>,
        finished_item_id: String,
    },
}

#[derive(Clone, Debug)]
struct PlayingItemContext {
    item_id: String,
    kind: MediaItemKind,
    series_id: Option<String>,
    parent_index_number: Option<u32>,
}

pub struct CoreRuntime {
    client: Arc<JellyfinClient>,
    platform: Option<Arc<dyn PlatformServices>>,
    codecs: CodecCapabilities,
    audio: AudioCapabilities,
    config: RuntimeConfig,
    settings: UserSettings,
    saved_accounts: SavedAccountsState,
    active_plan: Option<PlaybackPlan>,
    last_position_ms: u64,
    volume_percent: u8,
    last_heartbeat_at: Option<Instant>,
    playback_request_seq: u64,
    pending_playback_req: Option<u64>,
    av1_fallback_item_id: Option<String>,
    should_exit: bool,
    pending_text_input: Option<(String, String, bool)>,
    pending_local_events: Vec<CoreEvent>,
    search_generation: Arc<AtomicU64>,
    startup_discovery_busy: Arc<AtomicBool>,
    startup_resume_key: Option<(String, String, Instant)>,
    deduped_bootstrap_resume: bool,
    skip_next_bootstrap_home: Option<Instant>,
    control_tx: Option<Sender<ControlCommand>>,
    output_rx: Receiver<WorkerOutput>,
    image_queue: Arc<ImageWorkQueue>,
    control_handle: Option<JoinHandle<()>>,
    image_handles: Vec<JoinHandle<()>>,
}

impl fmt::Debug for CoreRuntime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CoreRuntime")
            .field("config", &self.config)
            .field("has_active_plan", &self.active_plan.is_some())
            .field("should_exit", &self.should_exit)
            .finish()
    }
}

impl CoreRuntime {
    pub fn from_platform(platform: Arc<dyn PlatformServices>) -> CoreResult<Self> {
        let cfg = RuntimeConfig::from_platform(platform.as_ref());
        Self::from_platform_with_config(platform, cfg)
    }

    pub fn from_platform_with_config(
        platform: Arc<dyn PlatformServices>,
        config: RuntimeConfig,
    ) -> CoreResult<Self> {
        let store = ConfigStore::from_platform(platform.as_ref());
        let saved_accounts = store.load_accounts()?;
        let settings = store.load_settings()?;
        let initial_url = saved_accounts
            .active_session()
            .map(|s| s.server_url.as_str())
            .filter(|u| !u.trim().is_empty())
            .or_else(|| {
                saved_accounts
                    .active_server()
                    .map(|s| s.base_url.as_str())
                    .filter(|u| !u.trim().is_empty())
            })
            .unwrap_or(FALLBACK_BOOTSTRAP_URL);
        let identity =
            ClientIdentity::from_platform(platform.as_ref(), saved_accounts.device_id.clone());
        let cache = ImageCache::from_platform(platform.as_ref(), &settings);
        let client =
            Arc::new(JellyfinClient::with_cache(initial_url, identity, cache)?.with_store(store));
        let codecs = platform.codec_capabilities();
        let audio = platform.audio_capabilities();
        Ok(Self::spawn_workers(
            client,
            Some(platform),
            codecs,
            audio,
            settings,
            saved_accounts,
            config,
        ))
    }

    pub fn new(
        client: Arc<JellyfinClient>,
        codecs: CodecCapabilities,
        audio: AudioCapabilities,
        config: RuntimeConfig,
    ) -> Self {
        let (mut saved_accounts, settings) = match client.store() {
            Some(s) => (
                s.load_accounts().unwrap_or_default(),
                s.load_settings().unwrap_or_default(),
            ),
            None => (SavedAccountsState::default(), UserSettings::default()),
        };
        if saved_accounts.sessions.is_empty() {
            if let Some(sess) = client.session() {
                saved_accounts.upsert_session(sess);
            }
        }
        Self::spawn_workers(
            client,
            None,
            codecs,
            audio,
            settings,
            saved_accounts,
            config,
        )
    }

    fn spawn_workers(
        client: Arc<JellyfinClient>,
        platform: Option<Arc<dyn PlatformServices>>,
        codecs: CodecCapabilities,
        audio: AudioCapabilities,
        settings: UserSettings,
        saved_accounts: SavedAccountsState,
        config: RuntimeConfig,
    ) -> Self {
        let (control_tx, control_rx) = mpsc::channel();
        let (output_tx, output_rx) = mpsc::channel();
        let image_queue = Arc::new(ImageWorkQueue::new(config.image_queue_capacity));
        let search_generation = Arc::new(AtomicU64::new(0));
        let startup_discovery_busy = Arc::new(AtomicBool::new(false));
        let active_session = saved_accounts.active_session().cloned();
        let startup_resume_key = config
            .auto_bootstrap
            .then(|| match &active_session {
                Some(s) => Some((s.server_url.clone(), s.user_id.clone(), Instant::now())),
                None => {
                    startup_discovery_busy.store(true, Ordering::Release);
                    None
                }
            })
            .flatten();

        let prefer_rgb565 = config.shrink_cache_during_playback;
        let worker_count = config.image_workers.max(1);
        let mut image_handles = Vec::with_capacity(worker_count);
        for idx in 0..worker_count {
            let (q, c, tx) = (
                Arc::clone(&image_queue),
                Arc::clone(&client),
                output_tx.clone(),
            );
            image_handles.push(
                thread::Builder::new()
                    .name(format!("beroe-img-{idx}"))
                    .spawn(move || run_image_worker(q, c, tx, prefer_rgb565))
                    .expect("spawn image worker"),
            );
        }

        let ctrl_worker = ControlWorker {
            client: Arc::clone(&client),
            platform: platform.clone(),
            codecs: codecs.clone(),
            audio: audio.clone(),
            settings: settings.clone(),
            accounts: saved_accounts.clone(),
            qc: QuickConnectStateMachine::new(),
            playing_ctx: None,
            discovery_timeout: config.discovery_timeout,
            search_generation: Arc::clone(&search_generation),
            startup_discovery_busy: Arc::clone(&startup_discovery_busy),
            output_tx,
        };
        let control_handle = thread::Builder::new()
            .name("beroe-ctrl".into())
            .spawn(move || ctrl_worker.run(control_rx))
            .expect("spawn control worker");

        if config.auto_bootstrap {
            let _ = control_tx.send(ControlCommand::StartupBootstrap(active_session));
        }

        Self {
            client,
            platform,
            codecs,
            audio,
            config,
            settings,
            saved_accounts,
            active_plan: None,
            last_position_ms: 0,
            volume_percent: 100,
            last_heartbeat_at: None,
            playback_request_seq: 0,
            pending_playback_req: None,
            av1_fallback_item_id: None,
            should_exit: false,
            pending_text_input: None,
            pending_local_events: Vec::new(),
            search_generation,
            startup_discovery_busy,
            startup_resume_key,
            deduped_bootstrap_resume: false,
            skip_next_bootstrap_home: None,
            control_tx: Some(control_tx),
            output_rx,
            image_queue,
            control_handle: Some(control_handle),
            image_handles,
        }
    }

    pub const fn client(&self) -> &Arc<JellyfinClient> {
        &self.client
    }

    pub const fn config(&self) -> &RuntimeConfig {
        &self.config
    }

    pub const fn settings(&self) -> &UserSettings {
        &self.settings
    }

    pub const fn saved_accounts(&self) -> &SavedAccountsState {
        &self.saved_accounts
    }

    pub fn session(&self) -> Option<AuthSession> {
        self.client.session()
    }

    pub const fn active_plan(&self) -> Option<&PlaybackPlan> {
        self.active_plan.as_ref()
    }

    pub const fn volume_percent(&self) -> u8 {
        self.volume_percent
    }

    pub const fn should_exit(&self) -> bool {
        self.should_exit
    }

    pub fn step(
        &mut self,
        actions: Vec<AppAction>,
        player: &mut dyn VideoPlayerBackend,
    ) -> RuntimeStep {
        self.submit_actions(actions, player);
        let core_events = self.drain_events(player);
        let player_events = self.sync_player(player);
        let frame_ready = player_events
            .iter()
            .any(|ev| matches!(ev, PlayerEvent::FrameReady));
        RuntimeStep {
            core_events,
            player_events,
            frame_ready,
            should_exit: self.should_exit,
            text_input_request: self.pending_text_input.take(),
        }
    }

    pub fn submit_actions<I: IntoIterator<Item = AppAction>>(
        &mut self,
        actions: I,
        player: &mut dyn VideoPlayerBackend,
    ) {
        let batch: Vec<AppAction> = actions.into_iter().collect();
        let has_lib_query = batch
            .iter()
            .any(|a| matches!(a, AppAction::QueryLibraryItems { .. }));
        for action in batch {
            self.handle_action(action, has_lib_query, player);
        }
    }

    pub fn dispatch_headless(&mut self, action: AppAction) {
        let mut stub = NullVideoPlayerBackend::new(RenderMode::OpenGlFramebuffer);
        self.submit_actions(std::iter::once(action), &mut stub);
    }

    pub fn drain_events(&mut self, player: &mut dyn VideoPlayerBackend) -> Vec<CoreEvent> {
        let mut events = std::mem::take(&mut self.pending_local_events);
        while let Ok(msg) = self.output_rx.try_recv() {
            match msg {
                WorkerOutput::Event(ev) => events.push(ev),
                WorkerOutput::StartupAuthenticated(session) => {
                    if self.deduped_bootstrap_resume {
                        self.deduped_bootstrap_resume = false;
                        self.skip_next_bootstrap_home = Some(Instant::now());
                    }
                    events.push(CoreEvent::Authenticated { session });
                }
                WorkerOutput::AccountsUpdated(state) => {
                    self.saved_accounts = state.clone();
                    events.push(CoreEvent::AccountsUpdated { accounts: state });
                }
                WorkerOutput::PlaybackNegotiated {
                    request_id,
                    plan,
                    external_subtitles,
                } => {
                    if self.pending_playback_req != Some(request_id) {
                        if plan.requires_active_encoding_cleanup() {
                            self.send_ctrl(ControlCommand::StopActiveEncodings(
                                plan.play_session_id,
                            ));
                        }
                        continue;
                    }
                    self.pending_playback_req = None;
                    if let Err(err) = player.load(&plan) {
                        self.active_plan = Some((*plan).clone());
                        if let Some(err_ev) = self.recover_or_fail_playback(err.to_string(), player)
                        {
                            events.push(err_ev);
                        }
                        continue;
                    }
                    let _ = player.set_volume(self.volume_percent);
                    self.last_position_ms = plan.start_position_ms;
                    self.last_heartbeat_at = Some(Instant::now());
                    let r = build_progress_report(
                        &plan,
                        plan.start_position_ms,
                        player.is_paused(),
                        self.volume_percent,
                        player.is_muted(),
                        PlaybackReportEvent::TimeUpdate,
                    );
                    self.send_ctrl(ControlCommand::ReportPlaying(r));
                    if let Some(prev) = self.active_plan.replace((*plan).clone()) {
                        if prev.play_session_id != plan.play_session_id
                            && prev.requires_active_encoding_cleanup()
                        {
                            self.send_ctrl(ControlCommand::StopSession {
                                plan: Box::new(prev),
                                position_ms: self.last_position_ms,
                                failed: false,
                            });
                        }
                    }
                    events.push(CoreEvent::PlaybackPlanReady {
                        plan,
                        external_subtitles,
                    });
                }
                WorkerOutput::AutoplayExhausted {
                    request_id,
                    finished_item_id,
                } => {
                    if request_id.is_some() && self.pending_playback_req == request_id {
                        self.pending_playback_req = None;
                    }
                    if !finished_item_id.is_empty() {
                        events.push(CoreEvent::ItemUserDataUpdated {
                            item_id: finished_item_id,
                            played: Some(true),
                            favorite: None,
                        });
                    }
                }
            }
        }
        events
    }

    pub fn sync_player(&mut self, player: &mut dyn VideoPlayerBackend) -> Vec<PlayerEvent> {
        let mut out = Vec::new();
        while let Some(ev) = player.poll_event() {
            if let PlayerEvent::PositionUpdated { position_ms }
            | PlayerEvent::SeekCompleted { position_ms } = &ev
            {
                self.last_position_ms = *position_ms;
            }
            out.push(ev);
        }
        if self.active_plan.is_some() {
            self.last_position_ms = player.position_ms();
            if self
                .last_heartbeat_at
                .is_none_or(|t| t.elapsed() >= self.config.heartbeat_interval)
            {
                self.emit_progress_from_player(player, PlaybackReportEvent::TimeUpdate);
            }
        }
        out
    }

    pub fn clear_image_cache(&self) {
        self.client.cache().clear();
    }

    pub fn clear_ram_image_cache(&self) {
        self.client.cache().clear_ram();
    }

    pub fn shutdown(&mut self) {
        self.pending_playback_req = None;
        if let Some(plan) = self.active_plan.take() {
            self.send_ctrl(ControlCommand::StopSession {
                plan: Box::new(plan),
                position_ms: self.last_position_ms,
                failed: false,
            });
        }
        self.image_queue.close();
        if let Some(tx) = self.control_tx.take() {
            let _ = tx.send(ControlCommand::Shutdown);
        }
        if let Some(h) = self.control_handle.take() {
            let _ = h.join();
        }
        for h in self.image_handles.drain(..) {
            let _ = h.join();
        }
    }

    fn send_ctrl(&self, cmd: ControlCommand) {
        if let Some(ref tx) = self.control_tx {
            let _ = tx.send(cmd);
        }
    }

    fn next_playback_request_id(&mut self) -> u64 {
        self.playback_request_seq = self.playback_request_seq.wrapping_add(1).max(1);
        self.pending_playback_req = Some(self.playback_request_seq);
        self.playback_request_seq
    }

    fn effective_capabilities(&self) -> (CodecCapabilities, AudioCapabilities) {
        self.platform.as_ref().map_or_else(
            || (self.codecs.clone(), self.audio.clone()),
            |p| (p.codec_capabilities(), p.audio_capabilities()),
        )
    }

    fn emit_progress_from_player(
        &mut self,
        player: &dyn VideoPlayerBackend,
        event: PlaybackReportEvent,
    ) {
        let Some(ref plan) = self.active_plan else {
            return;
        };
        let pos = player.position_ms();
        self.last_position_ms = pos;
        self.last_heartbeat_at = Some(Instant::now());
        let report = build_progress_report(
            plan,
            pos,
            player.is_paused(),
            self.volume_percent,
            player.is_muted(),
            event,
        );
        self.send_ctrl(ControlCommand::ReportProgress(report));
    }

    fn stop_active_playback(
        &mut self,
        player: &mut dyn VideoPlayerBackend,
        pos_override: Option<u64>,
        failed: bool,
    ) {
        self.pending_playback_req = None;
        let fallback_pos = player.position_ms().max(self.last_position_ms);
        let _ = player.stop();
        self.last_heartbeat_at = None;
        if let Some(plan) = self.active_plan.take() {
            let position_ms = pos_override.unwrap_or(fallback_pos);
            self.send_ctrl(ControlCommand::StopSession {
                plan: Box::new(plan),
                position_ms,
                failed,
            });
        }
    }

    fn renegotiate_plan(
        &mut self,
        player: &mut dyn VideoPlayerBackend,
        plan: PlaybackPlan,
        position_ms: u64,
        audio_stream_index: Option<u32>,
        subtitle_selection: SubtitleSelection,
    ) {
        let disable_av1 = self.av1_fallback_item_id.as_deref() == Some(plan.item_id.as_str());
        self.stop_active_playback(player, Some(position_ms), false);
        let request_id = self.next_playback_request_id();
        self.send_ctrl(ControlCommand::StartPlayback {
            request_id,
            item_id: plan.item_id,
            media_source_id: (!plan.media_source_id.is_empty()).then_some(plan.media_source_id),
            start_position_ms: Some(position_ms),
            audio_stream_index,
            subtitle_selection,
            disable_av1,
        });
    }

    // Some webOS SoCs advertise AV1 decode in capability queries yet fail pipeline setup on 10-bit/high-tier streams.
    fn recover_or_fail_playback(
        &mut self,
        message: String,
        player: &mut dyn VideoPlayerBackend,
    ) -> Option<CoreEvent> {
        let cur_pos = player.position_ms().max(self.last_position_ms);
        let _ = player.stop();
        self.last_heartbeat_at = None;
        let Some(plan) = self.active_plan.take() else {
            return Some(CoreEvent::Error {
                context: "playback".into(),
                message,
            });
        };
        self.send_ctrl(ControlCommand::StopSession {
            plan: Box::new(plan.clone()),
            position_ms: cur_pos,
            failed: true,
        });
        let is_av1 = plan
            .video_codec
            .as_deref()
            .is_some_and(|c| c.eq_ignore_ascii_case("av1"));
        if plan.allow_av1_fallback
            && is_av1
            && self.av1_fallback_item_id.as_deref() != Some(plan.item_id.as_str())
        {
            self.av1_fallback_item_id = Some(plan.item_id.clone());
            let request_id = self.next_playback_request_id();
            let sub_sel = plan
                .selected_subtitle_stream_index
                .map_or(SubtitleSelection::Off, SubtitleSelection::Track);
            self.send_ctrl(ControlCommand::StartPlayback {
                request_id,
                item_id: plan.item_id,
                media_source_id: (!plan.media_source_id.is_empty()).then_some(plan.media_source_id),
                start_position_ms: Some(cur_pos),
                audio_stream_index: plan.selected_audio_stream_index,
                subtitle_selection: sub_sel,
                disable_av1: true,
            });
            None
        } else {
            if let Some(ref p) = self.platform {
                p.log(LogLevel::Error, "playback", &message);
            }
            Some(CoreEvent::Error {
                context: "playback".into(),
                message,
            })
        }
    }

    fn clamp_seek(&self, player: &dyn VideoPlayerBackend, target_ms: u64) -> u64 {
        self.active_plan
            .as_ref()
            .and_then(|p| p.duration_ms)
            .or_else(|| player.duration_ms())
            .filter(|&d| d > 0)
            .map_or(target_ms, |d| target_ms.min(d))
    }

    fn handle_action(
        &mut self,
        action: AppAction,
        has_lib_query: bool,
        player: &mut dyn VideoPlayerBackend,
    ) {
        match action {
            AppAction::DiscoverServers => {
                if !self.startup_discovery_busy.load(Ordering::Acquire) {
                    self.send_ctrl(ControlCommand::Action(AppAction::DiscoverServers));
                }
            }
            AppAction::ResumeSession { session } => {
                if self.startup_resume_key.as_ref().is_some_and(|(u, id, t)| {
                    t.elapsed() < Duration::from_secs(3)
                        && u == &session.server_url
                        && id == &session.user_id
                }) {
                    self.startup_resume_key = None;
                    self.deduped_bootstrap_resume = true;
                } else {
                    self.startup_resume_key = None;
                    self.send_ctrl(ControlCommand::Action(AppAction::ResumeSession { session }));
                }
            }
            AppAction::SwitchUser | AppAction::SwitchServer => {
                self.stop_active_playback(player, None, false);
                self.send_ctrl(ControlCommand::ClearSession);
            }
            AppAction::SignOut => {
                self.stop_active_playback(player, None, false);
                self.send_ctrl(ControlCommand::Action(AppAction::SignOut));
            }
            AppAction::LoadHome => {
                if !self
                    .skip_next_bootstrap_home
                    .take()
                    .is_some_and(|t| t.elapsed() < Duration::from_secs(2))
                {
                    self.send_ctrl(ControlCommand::Action(AppAction::LoadHome));
                }
            }
            AppAction::OpenLibrary { view } => {
                if !has_lib_query && !view.id.trim().is_empty() {
                    let is_folder = matches!(view.collection_type, CollectionType::Folders);
                    let is_boxset = matches!(
                        &view.collection_type,
                        CollectionType::Other(s) if s.eq_ignore_ascii_case("boxset")
                    );
                    let query = LibraryQuery {
                        parent_id: Some(view.id),
                        recursive: !(is_folder || is_boxset),
                        folder_first: is_folder,
                        ..LibraryQuery::default()
                    };
                    self.send_ctrl(ControlCommand::Action(AppAction::QueryLibraryItems {
                        query,
                    }));
                }
            }
            AppAction::OpenFilteredLibrary {
                parent_id,
                genre,
                tag,
                include_item_types,
                ..
            } => {
                if !has_lib_query {
                    let query = LibraryQuery {
                        parent_id: parent_id.filter(|s| !s.trim().is_empty()),
                        include_item_types,
                        genres: genre.filter(|s| !s.trim().is_empty()).into_iter().collect(),
                        tags: tag.filter(|s| !s.trim().is_empty()).into_iter().collect(),
                        recursive: true,
                        ..LibraryQuery::default()
                    };
                    self.send_ctrl(ControlCommand::Action(AppAction::QueryLibraryItems {
                        query,
                    }));
                }
            }
            AppAction::Search { query } => {
                let generation = self.search_generation.fetch_add(1, Ordering::AcqRel) + 1;
                self.send_ctrl(ControlCommand::Search { query, generation });
            }
            AppAction::RequestImage {
                cache_key,
                item_id,
                image_type,
                tag,
                max_width,
                max_height,
            } => {
                self.image_queue.push(ImageJob {
                    cache_key,
                    item_id,
                    image_type,
                    tag,
                    max_width,
                    max_height,
                });
            }
            AppAction::PlayContainer { item_id } => {
                self.stop_active_playback(player, None, false);
                if self.config.shrink_cache_during_playback {
                    self.client
                        .cache()
                        .shrink_to(self.config.playback_ram_cache_floor_bytes);
                }
                self.av1_fallback_item_id = None;
                self.last_position_ms = 0;
                let request_id = self.next_playback_request_id();
                self.send_ctrl(ControlCommand::StartPlayback {
                    request_id,
                    item_id,
                    media_source_id: None,
                    start_position_ms: None,
                    audio_stream_index: None,
                    subtitle_selection: SubtitleSelection::Auto,
                    disable_av1: false,
                });
            }
            AppAction::StartPlayback {
                item_id,
                media_source_id,
                start_position_ms,
                audio_stream_index,
                subtitle_stream_index,
            } => {
                self.stop_active_playback(player, None, false);
                if self.config.shrink_cache_during_playback {
                    self.client
                        .cache()
                        .shrink_to(self.config.playback_ram_cache_floor_bytes);
                }
                self.av1_fallback_item_id = None;
                self.last_position_ms = start_position_ms.unwrap_or(0);
                let request_id = self.next_playback_request_id();
                self.send_ctrl(ControlCommand::StartPlayback {
                    request_id,
                    item_id,
                    media_source_id,
                    start_position_ms,
                    audio_stream_index,
                    subtitle_selection: SubtitleSelection::from(subtitle_stream_index),
                    disable_av1: false,
                });
            }
            AppAction::Play => {
                let _ = player.play();
                self.emit_progress_from_player(player, PlaybackReportEvent::Unpause);
            }
            AppAction::Pause => {
                let _ = player.pause();
                self.emit_progress_from_player(player, PlaybackReportEvent::Pause);
            }
            AppAction::TogglePlayPause => {
                let ev = if player.is_paused() {
                    let _ = player.play();
                    PlaybackReportEvent::Unpause
                } else {
                    let _ = player.pause();
                    PlaybackReportEvent::Pause
                };
                self.emit_progress_from_player(player, ev);
            }
            AppAction::SeekToMs { position_ms } => {
                let c = self.clamp_seek(player, position_ms);
                let _ = player.seek_ms(c);
                self.last_position_ms = c;
                self.emit_progress_from_player(player, PlaybackReportEvent::TimeUpdate);
            }
            AppAction::SeekRelativeMs { delta_ms } => {
                let b = player.position_ms();
                let raw = if delta_ms >= 0 {
                    b.saturating_add(delta_ms as u64)
                } else {
                    b.saturating_sub(delta_ms.unsigned_abs())
                };
                let c = self.clamp_seek(player, raw);
                let _ = player.seek_ms(c);
                self.last_position_ms = c;
                self.emit_progress_from_player(player, PlaybackReportEvent::TimeUpdate);
            }
            AppAction::SkipSegment { target_ms, .. } => {
                let _ = player.seek_ms(target_ms);
                self.last_position_ms = target_ms;
                self.emit_progress_from_player(player, PlaybackReportEvent::TimeUpdate);
            }
            AppAction::SelectAudioTrack { stream_index } => {
                let Some(plan) = self.active_plan.clone() else {
                    return;
                };
                if plan.selected_audio_stream_index == Some(stream_index) {
                    return;
                }
                if !plan.requires_renegotiation_for_audio_switch()
                    && player.select_audio_track(stream_index).is_ok()
                {
                    if let Some(ref mut a) = self.active_plan {
                        a.selected_audio_stream_index = Some(stream_index);
                    }
                    self.emit_progress_from_player(player, PlaybackReportEvent::AudioTrackChange);
                } else {
                    let pos = player.position_ms().max(self.last_position_ms);
                    let sub_sel = plan
                        .selected_subtitle_stream_index
                        .map_or(SubtitleSelection::Off, SubtitleSelection::Track);
                    self.renegotiate_plan(player, plan, pos, Some(stream_index), sub_sel);
                }
            }
            AppAction::SelectSubtitleTrack { stream_index } => {
                let Some(plan) = self.active_plan.clone() else {
                    return;
                };
                if plan.selected_subtitle_stream_index == stream_index {
                    return;
                }
                let (codecs, _) = self.effective_capabilities();
                if subtitle_switch_requires_renegotiation(
                    &plan,
                    stream_index,
                    &codecs,
                    &self.settings,
                ) {
                    let pos = player.position_ms().max(self.last_position_ms);
                    let aud = plan.selected_audio_stream_index;
                    return self.renegotiate_plan(
                        player,
                        plan,
                        pos,
                        aud,
                        SubtitleSelection::from(Some(stream_index)),
                    );
                }
                match stream_index {
                    None => {
                        let _ = player.select_subtitle_track(None);
                        if let Some(ref mut a) = self.active_plan {
                            a.selected_subtitle_stream_index = None;
                            a.subtitle_delivery = SubtitleDelivery::None;
                        }
                    }
                    Some(idx)
                        if subtitle_stream_prefers_native_embed(
                            &plan,
                            idx,
                            &codecs,
                            &self.settings,
                        ) && player.select_subtitle_track(Some(idx)).is_ok() =>
                    {
                        if let Some(ref mut a) = self.active_plan {
                            a.selected_subtitle_stream_index = Some(idx);
                            if let Some(sub) = a.subtitle_tracks.iter().find(|s| s.index == idx) {
                                a.subtitle_delivery = SubtitleDelivery::Embedded {
                                    stream_index: idx,
                                    codec: sub.codec.to_ascii_lowercase(),
                                    external_url: sub.delivery_url.clone(),
                                };
                            }
                        }
                    }
                    Some(idx) => {
                        let _ = player.select_subtitle_track(None);
                        if let Some(ref mut a) = self.active_plan {
                            a.selected_subtitle_stream_index = Some(idx);
                            if let Some(sub) = a.subtitle_tracks.iter().find(|s| s.index == idx) {
                                let url = sub.delivery_url.clone().unwrap_or_else(|| {
                                    self.client
                                        .playback()
                                        .subtitle_stream_url(
                                            &plan.item_id,
                                            &plan.media_source_id,
                                            sub,
                                        )
                                        .unwrap_or_default()
                                });
                                let fmt = if matches!(
                                    sub.codec.to_ascii_lowercase().as_str(),
                                    "vtt" | "webvtt"
                                ) {
                                    "vtt".to_string()
                                } else {
                                    "srt".to_string()
                                };
                                a.subtitle_delivery = SubtitleDelivery::ExternalText {
                                    stream_index: idx,
                                    url,
                                    format: fmt,
                                };
                            }
                        }
                        self.send_ctrl(ControlCommand::FetchSubtitleTrack {
                            plan: Box::new(plan),
                            stream_index: idx,
                        });
                    }
                }
                self.emit_progress_from_player(player, PlaybackReportEvent::SubtitleTrackChange);
            }
            AppAction::SetPlaybackRate { rate } => {
                let _ = player.set_playback_rate(rate);
                self.emit_progress_from_player(player, PlaybackReportEvent::PlaybackRateChange);
            }
            AppAction::SetSubtitleOffsetMs { offset_ms } => {
                self.settings.subtitle_appearance.offset_ms = offset_ms;
                self.emit_progress_from_player(player, PlaybackReportEvent::SubtitleOffsetChange);
            }
            AppAction::SetVolume { volume_percent } => {
                self.volume_percent = volume_percent.min(100);
                let _ = player.set_volume(self.volume_percent);
                self.emit_progress_from_player(player, PlaybackReportEvent::VolumeChange);
            }
            AppAction::ReportPlaybackProgress {
                event,
                position_ms,
                is_paused,
            } => {
                if let Some(ref plan) = self.active_plan {
                    self.last_position_ms = position_ms;
                    self.last_heartbeat_at = Some(Instant::now());
                    let report = build_progress_report(
                        plan,
                        position_ms,
                        is_paused,
                        self.volume_percent,
                        player.is_muted(),
                        event,
                    );
                    self.send_ctrl(ControlCommand::ReportProgress(report));
                }
            }
            AppAction::PlaybackEnded => {
                let end_pos = self
                    .active_plan
                    .as_ref()
                    .and_then(|p| p.duration_ms)
                    .or_else(|| player.duration_ms())
                    .unwrap_or_else(|| player.position_ms().max(self.last_position_ms));
                let _ = player.stop();
                self.last_heartbeat_at = None;
                self.pending_playback_req = None;
                if let Some(plan) = self.active_plan.take() {
                    let autoplay_request_id = self
                        .settings
                        .autoplay_next_episode
                        .then(|| self.next_playback_request_id());
                    self.send_ctrl(ControlCommand::FinishAndAutoplay {
                        plan: Box::new(plan),
                        position_ms: end_pos,
                        autoplay_request_id,
                    });
                }
            }
            AppAction::PlaybackFailed { message } => {
                if let Some(err_ev) = self.recover_or_fail_playback(message, player) {
                    self.pending_local_events.push(err_ev);
                }
            }
            AppAction::StopPlayback { position_ms } => {
                self.stop_active_playback(player, Some(position_ms), false);
            }
            AppAction::SaveSettings { settings } => {
                self.client
                    .cache()
                    .set_max_bytes(settings.image_cache_max_bytes);
                self.settings = settings.clone();
                self.send_ctrl(ControlCommand::Action(AppAction::SaveSettings { settings }));
            }
            AppAction::ClearImageCache => {
                self.clear_image_cache();
            }
            AppAction::RequestPlatformTextInput {
                initial_text,
                hint,
                secret,
            } => {
                if let Some(ref p) = self.platform {
                    let _ = p.request_native_osk(&initial_text, &hint, secret);
                }
                self.pending_text_input = Some((initial_text, hint, secret));
            }
            AppAction::ExitApp => {
                self.stop_active_playback(player, None, false);
                self.should_exit = true;
            }
            other => self.send_ctrl(ControlCommand::Action(other)),
        }
    }
}

impl Drop for CoreRuntime {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn run_image_worker(
    queue: Arc<ImageWorkQueue>,
    client: Arc<JellyfinClient>,
    output_tx: Sender<WorkerOutput>,
    prefer_rgb565: bool,
) {
    while let Some(job) = queue.pop() {
        let quality = if job.image_type == ImageType::Backdrop {
            DEFAULT_BACKDROP_QUALITY
        } else {
            DEFAULT_IMAGE_QUALITY
        };
        let params = ImageUrlParams {
            tag: job.tag,
            max_width: (job.max_width > 0).then_some(job.max_width),
            max_height: job.max_height.filter(|&h| h > 0),
            quality,
            format: ImageFormat::Webp,
            image_index: job.image_type.chapter_index(),
        };
        let decoded = if job.cache_key.starts_with("user:") {
            client
                .fetch_user_avatar(&job.cache_key, &job.item_id, job.image_type, &params)
                .ok()
        } else {
            let req = client.artwork_request(&job.item_id, job.image_type, &params);
            client.fetch_artwork(&job.cache_key, &req).ok()
        };
        if let Some(mut bitmap) = decoded {
            if prefer_rgb565
                && bitmap.format == beroe_models::DecodedImageFormat::Rgba8
                && bitmap.pixels.chunks_exact(4).all(|px| px[3] == 255)
            {
                bitmap.pixels = crate::cache::rgba8_to_rgb565(&bitmap.pixels);
                bitmap.format = beroe_models::DecodedImageFormat::Rgb565;
            }
            let _ = output_tx.send(WorkerOutput::Event(CoreEvent::ImageDecoded { bitmap }));
        }
    }
}

struct ControlWorker {
    client: Arc<JellyfinClient>,
    platform: Option<Arc<dyn PlatformServices>>,
    codecs: CodecCapabilities,
    audio: AudioCapabilities,
    settings: UserSettings,
    accounts: SavedAccountsState,
    qc: QuickConnectStateMachine,
    playing_ctx: Option<PlayingItemContext>,
    discovery_timeout: Duration,
    search_generation: Arc<AtomicU64>,
    startup_discovery_busy: Arc<AtomicBool>,
    output_tx: Sender<WorkerOutput>,
}

impl ControlWorker {
    fn emit_event(&self, ev: CoreEvent) {
        let _ = self.output_tx.send(WorkerOutput::Event(ev));
    }

    fn emit_error(&self, ctx: &str, err: impl fmt::Display) {
        self.emit_event(CoreEvent::Error {
            context: ctx.into(),
            message: err.to_string(),
        });
    }

    fn emit_res<T, E: fmt::Display>(
        &self,
        ctx: &str,
        res: Result<T, E>,
        map: impl FnOnce(T) -> CoreEvent,
    ) {
        match res {
            Ok(v) => self.emit_event(map(v)),
            Err(e) => self.emit_error(ctx, e),
        }
    }

    fn sync_store(&mut self) {
        if let Some(Ok(state)) = self.client.store().map(ConfigStore::load_accounts) {
            self.accounts = state.clone();
            let _ = self.output_tx.send(WorkerOutput::AccountsUpdated(state));
        }
    }

    fn set_server_url(&self, ctx: &str, url: &str) -> bool {
        if url.trim().is_empty() {
            return true;
        }
        self.client
            .http()
            .set_base_url(url)
            .map_err(|e| self.emit_error(ctx, e))
            .is_ok()
    }

    fn persist_server(&mut self, server: ServerEndpoint) {
        if let Some(store) = self.client.store() {
            let _ = store.upsert_server(server.clone());
            let key = server
                .id
                .as_deref()
                .filter(|id| !id.is_empty())
                .unwrap_or(&server.base_url);
            let _ = store.set_active_server(key);
            self.sync_store();
        } else {
            self.accounts.upsert_server(server);
        }
    }

    fn run_lan_discovery(&self) {
        self.emit_res(
            "discovery",
            JellyfinClient::discover_lan(self.discovery_timeout),
            |servers| CoreEvent::ServersDiscovered { servers },
        );
    }

    fn server_name_for(&self, url: &str) -> Option<String> {
        let clean = url.trim().trim_end_matches('/');
        self.accounts
            .servers
            .iter()
            .find(|s| s.base_url.eq_ignore_ascii_case(clean))
            .map(|s| s.name.clone())
            .filter(|n| !n.trim().is_empty())
    }

    fn activate_qc_session(&mut self, session: AuthSession) {
        let _ = self.client.set_session(Some(session.clone()));
        if let Some(store) = self.client.store() {
            if !session.server_url.trim().is_empty() {
                let mut ep =
                    ServerEndpoint::new(session.server_name.clone(), session.server_url.clone());
                ep.id = (!session.server_id.is_empty()).then(|| session.server_id.clone());
                let _ = store.upsert_server(ep);
            }
            let _ = store.save_session(session.clone());
            self.sync_store();
        }
        self.emit_event(CoreEvent::Authenticated { session });
    }

    fn resolve_container_episode(&self, container: &MediaItem) -> Option<MediaItem> {
        let uid = self.client.user_id()?;
        let cat = self.client.catalog();
        match container.kind {
            MediaItemKind::Series => {
                if let Ok(resumes) = cat.get_resume_items(&uid, Some(20)) {
                    if let Some(ep) = resumes
                        .into_iter()
                        .find(|e| e.series_id.as_deref() == Some(container.id.as_str()))
                    {
                        return Some(ep);
                    }
                }
                if let Ok(mut next) = cat.get_next_up(&uid, Some(&container.id), Some(1)) {
                    if let Some(ep) = next.pop() {
                        return Some(ep);
                    }
                }
                let eps = cat.get_episodes(&uid, &container.id, None).ok()?;
                eps.iter()
                    .find(|e| e.is_resumable())
                    .or_else(|| {
                        eps.iter()
                            .find(|e| !e.user_data.played && e.parent_index_number != Some(0))
                    })
                    .or_else(|| eps.iter().find(|e| e.parent_index_number != Some(0)))
                    .or_else(|| eps.first())
                    .cloned()
            }
            MediaItemKind::Season => {
                let series_id = container
                    .series_id
                    .as_deref()
                    .or(container.parent_id.as_deref())?;
                let eps = cat
                    .get_episodes(&uid, series_id, Some(&container.id))
                    .ok()?;
                eps.iter()
                    .find(|e| e.is_resumable())
                    .or_else(|| eps.iter().find(|e| !e.user_data.played))
                    .or_else(|| eps.first())
                    .cloned()
            }
            MediaItemKind::BoxSet => {
                let page = cat
                    .get_library_items(
                        &uid,
                        &LibraryQuery {
                            parent_id: Some(container.id.clone()),
                            recursive: false,
                            ..LibraryQuery::default()
                        },
                    )
                    .ok()?;
                let picked = page
                    .items
                    .iter()
                    .find(|i| i.is_resumable())
                    .or_else(|| page.items.iter().find(|i| !i.user_data.played))
                    .or_else(|| page.items.first())?
                    .clone();
                if matches!(picked.kind, MediaItemKind::Series | MediaItemKind::Season) {
                    self.resolve_container_episode(&picked)
                } else {
                    Some(picked)
                }
            }
            _ => None,
        }
    }

    fn resolve_adjacent_episode_ids(
        &self,
        ep_id: &str,
        series_id: Option<&str>,
        parent_index_number: Option<u32>,
    ) -> (Option<String>, Option<String>) {
        let (Some(uid), Some(sid)) = (self.client.user_id(), series_id.filter(|s| !s.is_empty()))
        else {
            return (None, None);
        };
        let Ok(eps) = self.client.catalog().get_episodes(&uid, sid, None) else {
            return (None, None);
        };
        let Some(pos) = eps.iter().position(|e| e.id == ep_id) else {
            return (None, None);
        };
        let is_special = parent_index_number == Some(0);
        let prev = eps[..pos]
            .iter()
            .rev()
            .find(|e| is_special || e.parent_index_number != Some(0))
            .map(|e| e.id.clone());
        let next = eps[pos + 1..]
            .iter()
            .find(|e| is_special || e.parent_index_number != Some(0))
            .map(|e| e.id.clone());
        (prev, next)
    }

    fn negotiate_and_emit(
        &mut self,
        request_id: u64,
        mut req: PlaybackRequest,
        known: Option<MediaItem>,
        disable_av1: bool,
    ) {
        let mut resolved_item = known.or_else(|| self.client.item_detail(&req.item_id).ok());
        if let Some(ref container) = resolved_item {
            if matches!(
                container.kind,
                MediaItemKind::Series | MediaItemKind::Season | MediaItemKind::BoxSet
            ) {
                let container_id = container.id.clone();
                let fallback_series_title = (container.kind == MediaItemKind::Series)
                    .then(|| container.name.clone())
                    .or_else(|| container.series_name.clone());
                match self.resolve_container_episode(container) {
                    Some(target) => {
                        req.item_id = target.id.clone();
                        req.media_source_id = None;
                        req.item_title = Some(target.name.clone());
                        req.series_title = target.series_name.clone().or(fallback_series_title);
                        req.episode_code = target.episode_code();
                        req.chapters = target.chapters.clone();
                        if req.start_position_ms.is_none() && target.is_resumable() {
                            req.start_position_ms = Some(target.resume_position_ms());
                        }
                        resolved_item = Some(target);
                    }
                    None => {
                        return self.emit_error(
                            "playback",
                            PlaybackError::NoCompatibleStream {
                                item_id: container_id,
                            },
                        );
                    }
                }
            }
        }
        if let Some(item) = resolved_item {
            if req.item_title.is_none() {
                req.item_title = Some(item.name.clone());
            }
            if req.series_title.is_none() {
                req.series_title = item.series_name.clone();
            }
            if req.episode_code.is_none() {
                req.episode_code = item.episode_code();
            }
            if req.chapters.is_empty() {
                req.chapters = item.chapters.clone();
            }
            if req.start_position_ms.is_none() && item.is_resumable() {
                req.start_position_ms = Some(item.resume_position_ms());
            }
            self.playing_ctx = Some(PlayingItemContext {
                item_id: item.id,
                kind: item.kind,
                series_id: item.series_id,
                parent_index_number: item.parent_index_number,
            });
        }
        let (mut codecs, audio) = self.platform.as_ref().map_or_else(
            || (self.codecs.clone(), self.audio.clone()),
            |p| (p.codec_capabilities(), p.audio_capabilities()),
        );
        if disable_av1 {
            codecs = codecs.without_av1();
        }
        let mut plan = match self
            .client
            .negotiate_playback(&req, &codecs, &audio, &self.settings)
        {
            Ok(p) => p,
            Err(err) => return self.emit_error("playback", err),
        };
        if let Some(ref ctx) = self.playing_ctx {
            if ctx.item_id == plan.item_id
                && (ctx.kind == MediaItemKind::Episode || ctx.series_id.is_some())
            {
                let (prev_id, next_id) = self.resolve_adjacent_episode_ids(
                    &plan.item_id,
                    ctx.series_id.as_deref(),
                    ctx.parent_index_number,
                );
                plan.prev_episode_id = prev_id;
                plan.next_episode_id = next_id;
            }
        }
        let external_subtitles = match &plan.subtitle_delivery {
            SubtitleDelivery::ExternalText {
                stream_index,
                url,
                format,
            } => {
                let lang = plan
                    .subtitle_tracks
                    .iter()
                    .find(|s| s.index == *stream_index)
                    .and_then(|s| s.language.clone());
                fetch_subtitle_track_data(
                    self.client.http(),
                    *stream_index,
                    lang,
                    url,
                    Some(format.as_str()),
                )
                .ok()
            }
            _ => None,
        };
        let _ = self.output_tx.send(WorkerOutput::PlaybackNegotiated {
            request_id,
            plan: Box::new(plan),
            external_subtitles,
        });
    }

    fn resolve_next_episode(&mut self, finished: &PlaybackPlan) -> Option<MediaItem> {
        let uid = self.client.user_id()?;
        let ctx = self
            .playing_ctx
            .as_ref()
            .filter(|c| c.item_id == finished.item_id)
            .cloned()
            .or_else(|| {
                self.client
                    .item_detail(&finished.item_id)
                    .ok()
                    .map(|i| PlayingItemContext {
                        item_id: i.id,
                        kind: i.kind,
                        series_id: i.series_id,
                        parent_index_number: i.parent_index_number,
                    })
            });
        if !ctx
            .as_ref()
            .is_some_and(|c| c.kind == MediaItemKind::Episode || c.series_id.is_some())
            && finished.series_title.is_none()
        {
            return None;
        }
        let series_id = ctx.as_ref().and_then(|c| c.series_id.as_deref());
        let is_special = ctx
            .as_ref()
            .is_some_and(|c| c.parent_index_number == Some(0));
        if let Some(sid) = series_id {
            if let Ok(eps) = self.client.catalog().get_episodes(&uid, sid, None) {
                if let Some(pos) = eps.iter().position(|e| e.id == finished.item_id) {
                    if let Some(next) = eps[pos + 1..]
                        .iter()
                        .find(|e| is_special || e.parent_index_number != Some(0))
                    {
                        return Some(next.clone());
                    }
                }
            }
        }
        self.client
            .catalog()
            .get_next_up(&uid, series_id, Some(4))
            .ok()?
            .into_iter()
            .find(|e| e.id != finished.item_id)
    }

    fn handle_api_action(&mut self, action: AppAction) {
        match action {
            AppAction::DiscoverServers => self.run_lan_discovery(),
            AppAction::ConnectToServer { url } => {
                match connect_and_verify_server(&url, &self.client.http().identity(), None) {
                    Ok((ep, _)) => {
                        let _ = self.client.set_session(None);
                        let _ = self.client.http().set_base_url(&ep.base_url);
                        self.qc = QuickConnectStateMachine::new().with_server_name(ep.name.clone());
                        self.persist_server(ep.clone());
                        self.emit_event(CoreEvent::ServerConnected { server: ep });
                    }
                    Err(err) => self.emit_error("connect", err),
                }
            }
            AppAction::SelectServer { server } => {
                let _ = self.client.set_session(None);
                if self.set_server_url("server", &server.base_url) {
                    self.qc = QuickConnectStateMachine::new().with_server_name(server.name.clone());
                    self.persist_server(server);
                }
            }
            AppAction::RemoveServer { server_id } => {
                if self
                    .client
                    .session()
                    .as_ref()
                    .is_some_and(|s| s.server_id == server_id || s.server_url == server_id)
                {
                    let _ = self.client.set_session(None);
                }
                if let Some(store) = self.client.store() {
                    match store.remove_server(&server_id) {
                        Ok(state) => {
                            self.accounts = state.clone();
                            let _ = self.output_tx.send(WorkerOutput::AccountsUpdated(state));
                        }
                        Err(err) => self.emit_error("store", err),
                    }
                }
            }
            AppAction::LoadPublicUsers { server_url }
                if self.set_server_url("users", &server_url) =>
            {
                let canonical = self.client.http().base_url();
                self.emit_res("users", self.client.public_users(), |users| {
                    CoreEvent::PublicUsersLoaded {
                        server_url: canonical,
                        users,
                    }
                });
            }
            AppAction::AuthenticateByName {
                server_url,
                username,
                password,
                remember_me,
            } if self.set_server_url("auth", &server_url) => {
                let srv_name = self.server_name_for(&self.client.http().base_url());
                match self.client.authenticate_by_name(
                    &username,
                    &password,
                    srv_name.as_deref(),
                    remember_me,
                ) {
                    Ok(session) => {
                        if remember_me {
                            if let Some(store) = self.client.store() {
                                let mut ep = ServerEndpoint::new(
                                    session.server_name.clone(),
                                    session.server_url.clone(),
                                );
                                ep.id = (!session.server_id.is_empty())
                                    .then(|| session.server_id.clone());
                                let _ = store.upsert_server(ep);
                            }
                            self.sync_store();
                        }
                        self.emit_event(CoreEvent::Authenticated { session });
                    }
                    Err(err) => self.emit_error("auth", err),
                }
            }
            AppAction::StartQuickConnect { server_url }
                if self.set_server_url("quick_connect", &server_url) =>
            {
                let mut machine = QuickConnectStateMachine::new();
                if let Some(name) = self.server_name_for(&self.client.http().base_url()) {
                    machine = machine.with_server_name(name);
                }
                let tx = self.output_tx.clone();
                let res = machine.start_with_observer(self.client.http(), |st| {
                    let _ = tx.send(WorkerOutput::Event(CoreEvent::QuickConnectUpdated {
                        stage: st.clone(),
                    }));
                });
                self.qc = machine;
                if let Ok(QuickConnectStage::Authenticated(session)) = res {
                    self.activate_qc_session(session);
                }
            }
            AppAction::PollQuickConnect { server_url, secret } => {
                if !server_url.trim().is_empty() {
                    let _ = self.client.http().set_base_url(&server_url);
                }
                if !matches!(
                    self.qc.stage(),
                    QuickConnectStage::WaitingForApproval { .. }
                        | QuickConnectStage::ExchangingSecret { .. }
                ) {
                    let _ = self.qc.poll_secret(self.client.http(), &secret);
                    let st = self.qc.stage().clone();
                    self.emit_event(CoreEvent::QuickConnectUpdated { stage: st.clone() });
                    if let QuickConnectStage::Authenticated(session) = st {
                        self.activate_qc_session(session);
                    }
                    return;
                }
                let tx = self.output_tx.clone();
                if let Ok(QuickConnectStage::Authenticated(session)) =
                    self.qc.poll_with_observer(self.client.http(), |st| {
                        let _ = tx.send(WorkerOutput::Event(CoreEvent::QuickConnectUpdated {
                            stage: st.clone(),
                        }));
                    })
                {
                    self.activate_qc_session(session);
                }
            }
            AppAction::CancelQuickConnect => {
                let stage = self.qc.cancel();
                self.emit_event(CoreEvent::QuickConnectUpdated { stage });
            }
            AppAction::ResumeSession { session } => match self.client.resume_session(&session) {
                Ok(verified) => {
                    self.sync_store();
                    self.emit_event(CoreEvent::Authenticated { session: verified });
                }
                Err(err) => {
                    let _ = self.client.set_session(None);
                    self.emit_event(CoreEvent::SignedOut);
                    self.emit_error("auth", err);
                }
            },
            AppAction::SignOut => {
                let res = self.client.logout();
                self.sync_store();
                self.emit_event(CoreEvent::SignedOut);
                if let Err(err) = res {
                    self.emit_error("logout", err);
                }
            }
            AppAction::LoadHome => {
                self.emit_res("home", self.client.home_feed(), |feed| {
                    CoreEvent::HomeLoaded { feed }
                });
            }
            AppAction::LoadFavorites => {
                self.emit_res("favorites", self.client.favorites(None), |favorites| {
                    CoreEvent::FavoritesLoaded { favorites }
                });
            }
            AppAction::QueryLibraryItems { query } => {
                let parent_id = query.parent_id.clone().unwrap_or_default();
                self.emit_res("library", self.client.library_items(&query), |page| {
                    CoreEvent::LibraryPageLoaded { parent_id, page }
                });
            }
            AppAction::LoadLibraryFilters {
                parent_id,
                include_item_types,
            } => {
                let pid_ref = parent_id.as_deref();
                let res = self.client.library_filters(pid_ref, &include_item_types);
                self.emit_res("filters", res, |filters| CoreEvent::LibraryFiltersLoaded {
                    parent_id,
                    filters,
                });
            }
            AppAction::OpenItemDetail { item_id } => {
                self.emit_res("detail", self.client.item_detail_bundle(&item_id), |b| {
                    CoreEvent::ItemDetailLoaded {
                        detail: Box::new(b),
                    }
                });
            }
            AppAction::LoadSeasons { series_id } => {
                let res = self
                    .client
                    .require_user_id()
                    .and_then(|u| Ok(self.client.catalog().get_seasons(&u, &series_id)?));
                self.emit_res("seasons", res, |seasons| CoreEvent::SeasonsLoaded {
                    series_id,
                    seasons,
                });
            }
            AppAction::LoadSeasonEpisodes {
                series_id,
                season_id,
            } => {
                let res = self.client.require_user_id().and_then(|u| {
                    Ok(self
                        .client
                        .catalog()
                        .get_episodes(&u, &series_id, Some(&season_id))?)
                });
                self.emit_res("episodes", res, |episodes| {
                    CoreEvent::SeasonEpisodesLoaded {
                        series_id,
                        season_id,
                        episodes,
                    }
                });
            }
            AppAction::SetPlayed { item_id, played } => {
                self.emit_res("played", self.client.set_played(&item_id, played), |()| {
                    CoreEvent::ItemUserDataUpdated {
                        item_id,
                        played: Some(played),
                        favorite: None,
                    }
                });
            }
            AppAction::SetFavorite { item_id, favorite } => {
                self.emit_res(
                    "favorite",
                    self.client.set_favorite(&item_id, favorite),
                    |()| CoreEvent::ItemUserDataUpdated {
                        item_id,
                        played: None,
                        favorite: Some(favorite),
                    },
                );
            }
            AppAction::SaveSettings { settings } => {
                self.settings = settings.clone();
                if let Some(Err(err)) = self.client.store().map(|s| s.save_settings(&settings)) {
                    self.emit_error("settings", err);
                }
            }
            _ => {}
        }
    }

    fn run(mut self, rx: Receiver<ControlCommand>) {
        while let Ok(cmd) = rx.recv() {
            match cmd {
                ControlCommand::StartupBootstrap(active_session) => {
                    match active_session {
                        Some(sess) => match self.client.resume_session(&sess) {
                            Ok(verified) => {
                                self.sync_store();
                                let _ = self
                                    .output_tx
                                    .send(WorkerOutput::StartupAuthenticated(verified));
                                self.emit_res("home", self.client.home_feed(), |feed| {
                                    CoreEvent::HomeLoaded { feed }
                                });
                            }
                            Err(err) => {
                                let _ = self.client.set_session(None);
                                if matches!(err, CoreError::Auth(AuthError::Unauthorized { .. })) {
                                    if let Some(store) = self.client.store() {
                                        let key = if sess.server_id.trim().is_empty() {
                                            &sess.server_url
                                        } else {
                                            &sess.server_id
                                        };
                                        let _ = store.remove_session(key, &sess.user_id);
                                        self.sync_store();
                                    }
                                }
                                self.emit_event(CoreEvent::SignedOut);
                                self.emit_error("auth", err);
                                self.run_lan_discovery();
                            }
                        },
                        None => self.run_lan_discovery(),
                    }
                    self.startup_discovery_busy.store(false, Ordering::Release);
                }
                ControlCommand::Action(action) => self.handle_api_action(action),
                ControlCommand::ClearSession => {
                    let _ = self.client.set_session(None);
                    self.client.cache().clear_ram();
                }
                ControlCommand::Search { query, generation } => {
                    if self.search_generation.load(Ordering::Acquire) != generation {
                        continue;
                    }
                    match self.client.search(&query, None) {
                        Ok(results)
                            if self.search_generation.load(Ordering::Acquire) == generation =>
                        {
                            self.emit_event(CoreEvent::SearchResultsLoaded { query, results });
                        }
                        Err(err)
                            if self.search_generation.load(Ordering::Acquire) == generation =>
                        {
                            self.emit_error("search", err);
                        }
                        Ok(_) | Err(_) => {}
                    }
                }
                ControlCommand::StartPlayback {
                    request_id,
                    item_id,
                    media_source_id,
                    start_position_ms,
                    audio_stream_index,
                    subtitle_selection,
                    disable_av1,
                } => {
                    let mut req =
                        PlaybackRequest::new(item_id).with_subtitle_selection(subtitle_selection);
                    if let Some(ms_id) = media_source_id {
                        req = req.with_media_source_id(ms_id);
                    }
                    if let Some(pos) = start_position_ms {
                        req = req.with_start_position_ms(pos);
                    }
                    if let Some(a_idx) = audio_stream_index {
                        req = req.with_audio_stream(a_idx);
                    }
                    self.negotiate_and_emit(request_id, req, None, disable_av1);
                }
                ControlCommand::FetchSubtitleTrack { plan, stream_index } => {
                    self.emit_res(
                        "subtitles",
                        self.client.fetch_subtitle_track(&plan, stream_index),
                        |track| CoreEvent::ExternalSubtitlesLoaded { track },
                    );
                }
                ControlCommand::ReportPlaying(r) => {
                    let _ = self.client.playback().report_playing(&r);
                }
                ControlCommand::ReportProgress(r) => {
                    let _ = self.client.playback().report_progress(&r);
                }
                ControlCommand::StopSession {
                    plan,
                    position_ms,
                    failed,
                } => {
                    let _ = self.client.playback().stop_playback_session_with_status(
                        &plan,
                        position_ms,
                        failed,
                    );
                }
                ControlCommand::StopActiveEncodings(ps_id) => {
                    let _ = self.client.playback().stop_active_encodings(&ps_id);
                }
                ControlCommand::FinishAndAutoplay {
                    plan,
                    position_ms,
                    autoplay_request_id,
                } => {
                    let finished_item_id = plan.item_id.clone();
                    let _ = self.client.playback().stop_playback_session_with_status(
                        &plan,
                        position_ms,
                        false,
                    );
                    if let Some((req_id, next_ep)) = autoplay_request_id
                        .and_then(|id| self.resolve_next_episode(&plan).map(|ep| (id, ep)))
                    {
                        if !finished_item_id.is_empty() {
                            self.emit_event(CoreEvent::ItemUserDataUpdated {
                                item_id: finished_item_id,
                                played: Some(true),
                                favorite: None,
                            });
                        }
                        let req = PlaybackRequest::from_item(&next_ep).with_start_position_ms(0);
                        self.negotiate_and_emit(req_id, req, Some(next_ep), false);
                    } else {
                        let _ = self.output_tx.send(WorkerOutput::AutoplayExhausted {
                            request_id: autoplay_request_id,
                            finished_item_id,
                        });
                    }
                }
                ControlCommand::Shutdown => break,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    use super::*;

    type MockRequestLog = Arc<Mutex<Vec<(String, String)>>>;

    fn spawn_mock_jellyfin() -> (String, MockRequestLog) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock");
        let addr = listener.local_addr().expect("local addr");
        let log: MockRequestLog = Arc::new(Mutex::new(Vec::new()));
        let log_bg = Arc::clone(&log);
        thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                let (mut buf, mut chunk, mut hdr_end, mut clen) =
                    (Vec::with_capacity(2048), [0u8; 2048], None, 0usize);
                while let Ok(n) = stream.read(&mut chunk) {
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                    if hdr_end.is_none() {
                        if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            hdr_end = Some(p + 4);
                            for l in String::from_utf8_lossy(&buf[..p]).lines() {
                                if let Some(v) =
                                    l.to_ascii_lowercase().strip_prefix("content-length:")
                                {
                                    clen = v.trim().parse().unwrap_or(0);
                                }
                            }
                        }
                    }
                    if hdr_end.is_some_and(|end| buf.len() >= end + clen) {
                        break;
                    }
                }
                let Some(end) = hdr_end else { continue };
                let req_line = String::from_utf8_lossy(&buf[..end])
                    .lines()
                    .next()
                    .unwrap_or("")
                    .to_string();
                let body = String::from_utf8_lossy(&buf[end..end + clen]).to_string();
                log_bg
                    .lock()
                    .unwrap()
                    .push((req_line.clone(), body.clone()));
                let path = req_line.split_whitespace().nth(1).unwrap_or("");
                let (st, ct, payload): (&str, &str, &[u8]) = if path.starts_with("/Users/Me") {
                    (
                        "200 OK",
                        "application/json",
                        br#"{"Id":"u1","Name":"Alice","ServerId":"s1"}"#,
                    )
                } else if path.contains("/Views") {
                    (
                        "200 OK",
                        "application/json",
                        br#"{"Items":[{"Id":"v1","Name":"Shows","CollectionType":"tvshows"}]}"#,
                    )
                } else if path.contains("/Items/Resume") || path.contains("/Items/Latest") {
                    ("200 OK", "application/json", br#"{"Items":[]}"#)
                } else if path.starts_with("/Shows/NextUp") {
                    ("200 OK", "application/json", br#"{"Items":[{"Id":"ep2","Name":"Episode 2","Type":"Episode","SeriesId":"ser1","SeriesName":"SciFi","ParentIndexNumber":1,"IndexNumber":2}]}"#)
                } else if path.starts_with("/Shows/ser1/Episodes") {
                    ("200 OK", "application/json", br#"{"Items":[{"Id":"ep1","Name":"Episode 1","Type":"Episode","SeriesId":"ser1","SeriesName":"SciFi","ParentIndexNumber":1,"IndexNumber":1},{"Id":"ep2","Name":"Episode 2","Type":"Episode","SeriesId":"ser1","SeriesName":"SciFi","ParentIndexNumber":1,"IndexNumber":2}]}"#)
                } else if path.contains("/Items/ser1") && !path.contains("/PlaybackInfo") {
                    (
                        "200 OK",
                        "application/json",
                        br#"{"Id":"ser1","Name":"SciFi","Type":"Series"}"#,
                    )
                } else if path.contains("/Items/ep1") && !path.contains("/PlaybackInfo") {
                    ("200 OK", "application/json", br#"{"Id":"ep1","Name":"Episode 1","Type":"Episode","SeriesId":"ser1","SeriesName":"SciFi","ParentIndexNumber":1,"IndexNumber":1}"#)
                } else if path.contains("/Items/ep2") && !path.contains("/PlaybackInfo") {
                    ("200 OK", "application/json", br#"{"Id":"ep2","Name":"Episode 2","Type":"Episode","SeriesId":"ser1","SeriesName":"SciFi","ParentIndexNumber":1,"IndexNumber":2}"#)
                } else if path.contains("/PlaybackInfo")
                    && (body.contains("\"av1\"") || body.contains(",av1"))
                    && path.contains("/ep1/")
                {
                    ("200 OK", "application/json", br#"{"PlaySessionId":"ps-av1","MediaSources":[{"Id":"ms1","Name":"Ep1","Container":"mkv","Protocol":"File","RunTimeTicks":600000000,"SupportsDirectPlay":true,"SupportsDirectStream":true,"SupportsTranscoding":true,"MediaStreams":[{"Index":0,"Type":"Video","Codec":"av1","Width":1920,"Height":1080},{"Index":1,"Type":"Audio","Codec":"aac","Channels":2,"IsDefault":true},{"Index":2,"Type":"Subtitle","Codec":"srt","Language":"eng","IsDefault":true,"SupportsExternalStream":true}]}]}"#)
                } else if path.contains("/PlaybackInfo") {
                    ("200 OK", "application/json", br#"{"PlaySessionId":"ps-hls","MediaSources":[{"Id":"ms1","Name":"Ep","Container":"mkv","Protocol":"File","RunTimeTicks":600000000,"SupportsDirectPlay":false,"SupportsDirectStream":false,"SupportsTranscoding":true,"TranscodingUrl":"/Videos/ep/master.m3u8?MediaSourceId=ms1&PlaySessionId=ps-hls","TranscodingSubProtocol":"hls","TranscodingContainer":"mp4","MediaStreams":[{"Index":0,"Type":"Video","Codec":"hevc","Width":1920,"Height":1080},{"Index":1,"Type":"Audio","Codec":"aac","Channels":2,"IsDefault":true}]}]}"#)
                } else if path.starts_with("/MediaSegments/") {
                    ("200 OK", "application/json", br#"{"Items":[{"Id":"seg1","ItemId":"ep1","Type":"Intro","StartTicks":10000000,"EndTicks":50000000}]}"#)
                } else if path.contains("/Subtitles/") {
                    (
                        "200 OK",
                        "text/plain",
                        b"1\n00:00:01,000 --> 00:00:04,000\nHello Beroe\n",
                    )
                } else if path.starts_with("/Sessions/")
                    || path.starts_with("/Videos/ActiveEncodings")
                {
                    ("204 No Content", "text/plain", b"")
                } else {
                    ("404 Not Found", "text/plain", b"")
                };
                let hdr = format!(
                    "HTTP/1.1 {st}\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    payload.len()
                );
                let _ = stream
                    .write_all(hdr.as_bytes())
                    .and_then(|()| stream.write_all(payload));
            }
        });
        (format!("http://{addr}"), log)
    }

    fn wait_for_plan(
        runtime: &mut CoreRuntime,
        player: &mut dyn VideoPlayerBackend,
        action: AppAction,
    ) -> (PlaybackPlan, Option<SubtitleTrackData>) {
        let _ = runtime.step(vec![action], player);
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            for ev in runtime.step(Vec::new(), player).core_events {
                if let CoreEvent::PlaybackPlanReady {
                    plan,
                    external_subtitles,
                } = ev
                {
                    return (*plan, external_subtitles);
                }
            }
            thread::sleep(Duration::from_millis(10));
        }
        panic!("timed out waiting for PlaybackPlanReady");
    }

    #[test]
    fn runtime_bootstraps_session_recovers_av1_failure_and_autoplays_next_episode() {
        let (base_url, server_log) = spawn_mock_jellyfin();
        let session = AuthSession {
            server_id: "s1".into(),
            server_url: base_url,
            server_name: "Test".into(),
            user_id: "u1".into(),
            username: "Alice".into(),
            access_token: "tok123".into(),
            device_id: "dev-1".into(),
            primary_image_tag: None,
            last_used_unix_ms: None,
        };
        let client = Arc::new(
            JellyfinClient::from_session(session, ClientIdentity::new("TV", "dev-1")).unwrap(),
        );
        let mut player = NullVideoPlayerBackend::new(RenderMode::HardwareOverlayPunchThrough);
        let cfg = RuntimeConfig {
            heartbeat_interval: Duration::from_millis(50),
            ..RuntimeConfig::default()
        };
        let mut runtime = CoreRuntime::new(
            client,
            CodecCapabilities::webos_tv(),
            AudioCapabilities::webos_earc_passthrough(),
            cfg,
        );

        let (mut got_auth, mut got_home) = (false, false);
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline && (!got_auth || !got_home) {
            for ev in runtime.step(Vec::new(), &mut player).core_events {
                if matches!(ev, CoreEvent::Authenticated { .. }) {
                    got_auth = true;
                }
                if matches!(ev, CoreEvent::HomeLoaded { .. }) {
                    got_home = true;
                }
            }
            thread::sleep(Duration::from_millis(10));
        }
        assert!(got_auth && got_home);

        let (first_plan, subs) = wait_for_plan(
            &mut runtime,
            &mut player,
            AppAction::StartPlayback {
                item_id: "ep1".into(),
                media_source_id: None,
                start_position_ms: Some(5_000),
                audio_stream_index: None,
                subtitle_stream_index: None,
            },
        );
        assert!(first_plan.allow_av1_fallback);
        assert_eq!(subs.expect("srt cues").cues.len(), 1);

        let (fallback_plan, _) = wait_for_plan(
            &mut runtime,
            &mut player,
            AppAction::PlaybackFailed {
                message: "AV1 decode error".into(),
            },
        );
        assert_eq!(fallback_plan.play_session_id, "ps-hls");

        let (next_ep_plan, _) = wait_for_plan(&mut runtime, &mut player, AppAction::PlaybackEnded);
        assert_eq!(next_ep_plan.item_id, "ep2");
        assert_eq!(next_ep_plan.prev_episode_id.as_deref(), Some("ep1"));

        let (container_plan, _) = wait_for_plan(
            &mut runtime,
            &mut player,
            AppAction::StartPlayback {
                item_id: "ser1".into(),
                media_source_id: None,
                start_position_ms: None,
                audio_stream_index: None,
                subtitle_stream_index: None,
            },
        );
        assert_eq!(container_plan.item_id, "ep2");
        runtime.shutdown();

        let requests = server_log.lock().unwrap().clone();
        assert!(requests
            .iter()
            .any(|(r, _)| r.contains("POST /Sessions/Playing ")));
        assert!(requests.iter().any(|(r, b)| {
            r.contains("POST /Sessions/Playing/Stopped") && b.contains("\"Failed\":true")
        }));
        assert!(requests
            .iter()
            .any(|(r, _)| r.contains("DELETE /Videos/ActiveEncodings")));
    }
}
