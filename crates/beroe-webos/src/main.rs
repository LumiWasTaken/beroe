use std::process::ExitCode;
use std::sync::Arc;
use std::time::{Duration, Instant};

use beroe_backend::{
    BackendResult, GlFboTarget, InputEvent, LogLevel, NullVideoPlayerBackend, PlatformServices,
    PlayerEvent, RenderMode, VideoPlayerBackend, VideoRect,
};
use beroe_core::CoreRuntime;
use beroe_models::{AppAction, CoreEvent, PlaybackPlan, UserSettings};
use beroe_ui::{
    FrameConfig, GlApi, UiApp, UiRenderer, LOGICAL_CANVAS_HEIGHT, LOGICAL_CANVAS_WIDTH,
    PLAYBACK_TEXTURE_FLOOR_BYTES, TV_TEXTURE_VRAM_BUDGET_BYTES,
};
use beroe_webos::{
    ensure_webos_app_id_env, PmLogLogger, WebOsInputTranslator, WebOsNdlBackend,
    WebOsPlatformServices, WebOsSdlWindow, WebOsWindowConfig, DEFAULT_WEBOS_APP_ID,
};

struct WebOsVideoPlayer {
    inner: Box<dyn VideoPlayerBackend>,
    media_active: bool,
}

impl WebOsVideoPlayer {
    fn open(exported_window_id: Option<String>, services: &WebOsPlatformServices) -> Self {
        let inner: Box<dyn VideoPlayerBackend> = match WebOsNdlBackend::new(exported_window_id) {
            Ok(ndl) => {
                services.log(LogLevel::Info, "player", "libNDL_media.so.1 backend ready");
                Box::new(ndl)
            }
            Err(err) => {
                services.log(
                    LogLevel::Warn,
                    "player",
                    &format!("libNDL_media.so.1 unavailable ({err}); using null backend"),
                );
                Box::new(NullVideoPlayerBackend::new(
                    RenderMode::HardwareOverlayPunchThrough,
                ))
            }
        };
        Self {
            inner,
            media_active: false,
        }
    }

    const fn has_active_media(&self) -> bool {
        self.media_active
    }
}

impl VideoPlayerBackend for WebOsVideoPlayer {
    fn render_mode(&self) -> RenderMode {
        self.inner.render_mode()
    }
    fn load(&mut self, plan: &PlaybackPlan) -> BackendResult<()> {
        self.media_active = false;
        self.inner.load(plan)?;
        self.media_active = true;
        Ok(())
    }
    fn play(&mut self) -> BackendResult<()> {
        self.inner.play()
    }
    fn pause(&mut self) -> BackendResult<()> {
        self.inner.pause()
    }
    fn seek_ms(&mut self, position_ms: u64) -> BackendResult<()> {
        self.inner.seek_ms(position_ms)
    }
    fn position_ms(&self) -> u64 {
        self.inner.position_ms()
    }
    fn duration_ms(&self) -> Option<u64> {
        self.inner.duration_ms()
    }
    fn is_paused(&self) -> bool {
        self.inner.is_paused()
    }
    fn set_volume(&mut self, volume_percent: u8) -> BackendResult<()> {
        self.inner.set_volume(volume_percent)
    }
    fn set_muted(&mut self, muted: bool) -> BackendResult<()> {
        self.inner.set_muted(muted)
    }
    fn is_muted(&self) -> bool {
        self.inner.is_muted()
    }
    fn is_seekable(&self) -> bool {
        self.inner.is_seekable()
    }
    fn stop(&mut self) -> BackendResult<()> {
        self.media_active = false;
        self.inner.stop()
    }
    fn poll_event(&mut self) -> Option<PlayerEvent> {
        self.inner.poll_event()
    }
    fn render_gl_frame(&mut self, target: GlFboTarget) -> BackendResult<bool> {
        self.inner.render_gl_frame(target)
    }
    fn report_gl_swap(&mut self) {
        self.inner.report_gl_swap();
    }
    fn set_display_rect(&mut self, rect: VideoRect) -> BackendResult<()> {
        self.inner.set_display_rect(rect)
    }
    fn select_audio_track(&mut self, stream_index: u32) -> BackendResult<()> {
        self.inner.select_audio_track(stream_index)
    }
    fn select_subtitle_track(&mut self, stream_index: Option<u32>) -> BackendResult<()> {
        self.inner.select_subtitle_track(stream_index)
    }
    fn set_playback_rate(&mut self, rate: f32) -> BackendResult<()> {
        self.inner.set_playback_rate(rate)
    }
    fn exported_window_id(&self) -> Option<&str> {
        self.inner.exported_window_id()
    }
}

fn trim_ui_textures(ui: &mut UiApp, target_bytes: usize) {
    let renderer = ui.renderer_mut();
    let _ = renderer.textures.trim_to_bytes(&renderer.gl, target_bytes);
}

fn main() -> ExitCode {
    let app_id = ensure_webos_app_id_env(DEFAULT_WEBOS_APP_ID);

    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "-h" || a == "--help") {
        println!(
            "Beroe webOS {}\nUsage: beroe-webos [--probe | --headless-check | --version]",
            env!("CARGO_PKG_VERSION")
        );
        return ExitCode::SUCCESS;
    }
    if args.iter().any(|a| {
        matches!(
            a.as_str(),
            "--probe" | "--headless-check" | "--version" | "-V"
        )
    }) {
        let services = WebOsPlatformServices::new(&app_id);
        let settings = UserSettings::default_tv();
        let (audio_caps, codec_caps) =
            (services.audio_capabilities(), services.codec_capabilities());
        println!(
            "beroe-webos ready (app_id={}, device={}, audio_output={:?}, max_channels={}, profile={}, max_bitrate_bps={})",
            services.app_id(),
            services.device_name(),
            audio_caps.output_kind,
            audio_caps.max_channels,
            codec_caps.profile_name,
            settings.max_bitrate_bps
        );
        return ExitCode::SUCCESS;
    }

    let window_cfg = WebOsWindowConfig {
        width: LOGICAL_CANVAS_WIDTH,
        height: LOGICAL_CANVAS_HEIGHT,
        ..WebOsWindowConfig::default()
    };
    let mut window = match WebOsSdlWindow::open(&window_cfg) {
        Ok(win) => win,
        Err(err) => {
            PmLogLogger::default().log(
                LogLevel::Error,
                "window",
                &format!("sdl2 open failed: {err}"),
            );
            return ExitCode::from(1);
        }
    };
    if let Err(err) = window.make_gl_current() {
        PmLogLogger::default().log(
            LogLevel::Error,
            "window",
            &format!("gl make_current failed: {err}"),
        );
        drop(window);
        return ExitCode::from(1);
    }

    let services = Arc::new(WebOsPlatformServices::new(&app_id));
    let exported_id = window.exported_window_id().map(str::to_owned);
    services.log(
        LogLevel::Info,
        "window",
        &format!(
            "gles2 surface {:?} (alpha_bits={}, back_hint={}, webos_sdl={}, exported_window_id={:?})",
            window.drawable_size(),
            window.alpha_bits(),
            window.back_hint_applied(),
            window.is_webos_sdl(),
            exported_id
        ),
    );

    let mut player = WebOsVideoPlayer::open(exported_id, &services);

    let ui_renderer = match GlApi::load_with(|sym| window.gl_get_proc_address(sym))
        .and_then(|gl| UiRenderer::new(gl, TV_TEXTURE_VRAM_BUDGET_BYTES))
    {
        Ok(renderer) => renderer,
        Err(err) => {
            services.log(
                LogLevel::Error,
                "ui",
                &format!("ui renderer init failed: {err}"),
            );
            drop(player);
            drop(window);
            return ExitCode::from(1);
        }
    };

    let platform: Arc<dyn PlatformServices> = Arc::clone(&services) as Arc<dyn PlatformServices>;
    let mut runtime = match CoreRuntime::from_platform(platform) {
        Ok(rt) => rt,
        Err(err) => {
            services.log(
                LogLevel::Error,
                "runtime",
                &format!("core runtime init failed: {err}"),
            );
            let mut renderer = ui_renderer;
            renderer.destroy();
            drop(renderer);
            drop(player);
            drop(window);
            return ExitCode::from(1);
        }
    };

    let mut ui = UiApp::new(ui_renderer, runtime.settings().clone());
    ui.set_render_mode(player.render_mode());
    ui.bootstrap_saved_accounts(runtime.saved_accounts());

    let (init_w, init_h) = window.drawable_size();
    let mut input_translator = WebOsInputTranslator::new(init_w, init_h);
    let mut input_events = Vec::with_capacity(32);
    let mut text_input_active = ui.is_text_input_active();
    if text_input_active {
        window.set_text_input_active(true);
    }
    let mut cursor_visible: Option<bool> = None;
    let mut last_tick = Instant::now();

    loop {
        let now = Instant::now();
        let dt_sec = now
            .saturating_duration_since(last_tick)
            .as_secs_f32()
            .min(0.1);
        last_tick = now;

        input_events.clear();
        window.poll_events(&mut input_translator, &mut input_events);
        if let Some(idle_ev) = input_translator.tick(dt_sec) {
            input_events.push(idle_ev);
        }

        let show_cursor = !input_translator.is_mouse_idle();
        if cursor_visible != Some(show_cursor) {
            let _ = window.set_webos_cursor_visibility(show_cursor);
            cursor_visible = Some(show_cursor);
        }

        for ev in input_events.drain(..) {
            if matches!(ev, InputEvent::AppVisibilityChanged { visible: false }) {
                let _ = input_translator.on_pointer_leave();
                let should_pause = player.has_active_media() && !player.is_paused();
                ui.handle_input(ev);
                if should_pause
                    && !ui
                        .pending_actions()
                        .iter()
                        .any(|a| matches!(a, AppAction::Pause))
                {
                    let _ = player.pause();
                    runtime.submit_actions(std::iter::once(AppAction::Pause), &mut player);
                }
            } else {
                ui.handle_input(ev);
            }
        }

        ui.tick(dt_sec);

        let actions = ui.take_actions();
        if actions
            .iter()
            .any(|a| matches!(a, AppAction::StartPlayback { .. }))
        {
            trim_ui_textures(&mut ui, PLAYBACK_TEXTURE_FLOOR_BYTES);
        }
        let step = runtime.step(actions, &mut player);

        for ev in step.core_events {
            match ev {
                CoreEvent::ImageDecoded { bitmap } => {
                    let _ = ui.enqueue_decoded_image(bitmap);
                }
                CoreEvent::PlaybackPlanReady { .. } => {
                    trim_ui_textures(&mut ui, PLAYBACK_TEXTURE_FLOOR_BYTES);
                    ui.apply_event(&ev);
                }
                CoreEvent::SignedOut => {
                    ui.clear_textures();
                    ui.apply_event(&CoreEvent::SignedOut);
                }
                other => ui.apply_event(&other),
            }
        }

        for pev in &step.player_events {
            if matches!(
                pev,
                PlayerEvent::DecodeError {
                    recoverable: true,
                    ..
                }
            ) && runtime.active_plan().is_some_and(|p| {
                p.allow_av1_fallback
                    && p.video_codec
                        .as_deref()
                        .is_some_and(|c| c.eq_ignore_ascii_case("av1"))
            }) {
                services.disable_av1_direct_play();
            }
            ui.apply_player_event(pev);
        }

        if !ui.pending_actions().is_empty() {
            let follow_up = ui.take_actions();
            if follow_up
                .iter()
                .any(|a| matches!(a, AppAction::StartPlayback { .. }))
            {
                trim_ui_textures(&mut ui, PLAYBACK_TEXTURE_FLOOR_BYTES);
            }
            runtime.submit_actions(follow_up, &mut player);
        }

        let wants_text_input = ui.is_text_input_active() || step.text_input_request.is_some();
        if wants_text_input != text_input_active {
            window.set_text_input_active(wants_text_input);
            text_input_active = wants_text_input;
        }

        if step.should_exit || runtime.should_exit() {
            break;
        }

        let video_active = player.has_active_media();
        if video_active {
            window.clear_transparent_punch_through();
        } else {
            window.clear_solid_canvas();
        }

        let (draw_w, draw_h) = window.drawable_size();
        ui.render_with_config(FrameConfig {
            logical_width: LOGICAL_CANVAS_WIDTH as f32,
            logical_height: LOGICAL_CANVAS_HEIGHT as f32,
            physical_width: draw_w.max(1),
            physical_height: draw_h.max(1),
            render_mode: player.render_mode(),
            video_active,
            video_rect: None,
            preserve_fbo_video: false,
        });
        window.swap_buffers();
        player.report_gl_swap();

        let elapsed = now.elapsed();
        if elapsed < Duration::from_millis(4) {
            std::thread::sleep(Duration::from_millis(4) - elapsed);
        }
    }

    if text_input_active {
        window.set_text_input_active(false);
    }
    runtime.shutdown();
    let _ = window.make_gl_current();
    ui.destroy();
    drop(ui);
    let _ = player.stop();
    drop(player);
    drop(runtime);
    drop(window);
    services.log(LogLevel::Info, "lifecycle", "exited");
    ExitCode::SUCCESS
}
