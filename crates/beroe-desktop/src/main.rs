#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]
#![forbid(unsafe_code)]

use std::collections::VecDeque;
use std::env;
use std::ffi::OsString;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::{Duration, Instant};

use beroe_backend::{
    InputEvent, KeyCode, LogLevel, NullVideoPlayerBackend, PlatformServices, PlayerEvent,
    RenderMode, VideoPlayerBackend,
};
use beroe_core::{CoreRuntime, RuntimeConfig};
use beroe_desktop::{
    ensure_c_numeric_locale, DesktopInputTranslator, DesktopMpvBackend, DesktopPlatformServices,
    DesktopVideoPlayer, DesktopWindow, DesktopWindowConfig, GlContextProfile,
    LOGICAL_CANVAS_HEIGHT_F32, LOGICAL_CANVAS_WIDTH_F32,
};
use beroe_models::{AppAction, CoreEvent};
use beroe_ui::{FrameConfig, GlApi, UiApp, UiRenderer, TV_TEXTURE_VRAM_BUDGET_BYTES};

const TARGET_FRAME_DURATION: Duration = Duration::from_nanos(16_666_667);
const VSYNC_SPIN_GUARD: Duration = Duration::from_millis(2);

#[derive(Clone, Debug, Default, PartialEq)]
struct CliOptions {
    show_help: bool,
    show_version: bool,
    check_mpv: bool,
    fullscreen: bool,
    scale: Option<f32>,
    server_url: Option<String>,
    gl_profile: Option<GlContextProfile>,
}

impl CliOptions {
    fn parse() -> Result<Self, String> {
        Self::parse_from(env::args_os().skip(1))
    }

    fn parse_from<I: IntoIterator<Item = OsString>>(iter: I) -> Result<Self, String> {
        let mut opts = Self::default();
        let mut args = iter.into_iter();
        while let Some(raw_os) = args.next() {
            let arg = raw_os
                .into_string()
                .map_err(|b| format!("non-utf-8 argument '{}'", b.to_string_lossy()))?;
            if let Some(v) = arg.strip_prefix("--server=") {
                opts.server_url = Some(parse_server_arg(v)?);
                continue;
            }
            if let Some(v) = arg.strip_prefix("--scale=") {
                opts.scale = Some(parse_scale_arg(v)?);
                continue;
            }
            if let Some(v) = arg.strip_prefix("--gl-profile=") {
                opts.gl_profile = Some(parse_profile_arg(v)?);
                continue;
            }
            match arg.as_str() {
                "-h" | "--help" => opts.show_help = true,
                "-V" | "--version" => opts.show_version = true,
                "--check-mpv" => opts.check_mpv = true,
                "-f" | "--fullscreen" => opts.fullscreen = true,
                "-w" | "--windowed" => opts.fullscreen = false,
                "-s" | "--server" => {
                    opts.server_url = Some(parse_server_arg(&next_utf8(&mut args, "--server")?)?);
                }
                "--scale" => {
                    opts.scale = Some(parse_scale_arg(&next_utf8(&mut args, "--scale")?)?);
                }
                "--gl-profile" => {
                    opts.gl_profile =
                        Some(parse_profile_arg(&next_utf8(&mut args, "--gl-profile")?)?);
                }
                other => return Err(format!("unknown option '{other}'")),
            }
        }
        Ok(opts)
    }
}

fn next_utf8(it: &mut impl Iterator<Item = OsString>, flag: &str) -> Result<String, String> {
    it.next()
        .ok_or_else(|| format!("missing value for {flag}"))?
        .into_string()
        .map_err(|b| format!("non-utf-8 value for {flag}: '{}'", b.to_string_lossy()))
}

fn parse_server_arg(raw: &str) -> Result<String, String> {
    let s = raw.trim();
    if s.is_empty() {
        Err("empty server url".into())
    } else {
        Ok(s.into())
    }
}

fn parse_scale_arg(raw: &str) -> Result<f32, String> {
    let s = raw
        .trim()
        .parse::<f32>()
        .map_err(|_| format!("invalid --scale '{raw}'"))?;
    if !s.is_finite() || !(0.25..=4.0).contains(&s) {
        return Err(format!("--scale out of range (0.25..=4.0): '{raw}'"));
    }
    Ok(s)
}

fn parse_profile_arg(raw: &str) -> Result<GlContextProfile, String> {
    GlContextProfile::parse_str(raw)
        .ok_or_else(|| format!("invalid --gl-profile '{raw}' (expected auto, gl33, gles2)"))
}

fn print_help() {
    println!(
        "Beroe Desktop {}\nUsage: beroe [OPTIONS]\n\nOptions:\n\
         \x20 -s, --server <URL>          Connect directly to a Jellyfin server URL\n\
         \x20 -f, --fullscreen            Start in borderless fullscreen mode (toggle with F11)\n\
         \x20 -w, --windowed              Start in resizable windowed mode (default: 1280x720)\n\
         \x20     --scale <FACTOR>        Scale initial logical window size (0.25..=4.0)\n\
         \x20     --gl-profile <PROFILE>  OpenGL profile: auto, gl33, or gles2\n\
         \x20     --check-mpv             Probe runtime libmpv availability and exit\n\
         \x20 -h, --help                  Print this help text\n\
         \x20 -V, --version               Print application version",
        env!("CARGO_PKG_VERSION")
    );
}

fn init_video_player(
    window: &DesktopWindow,
    services: &DesktopPlatformServices,
) -> DesktopVideoPlayer {
    let _ = window.make_gl_current();
    match DesktopMpvBackend::new_headless().and_then(|mut mpv| {
        mpv.attach_opengl_context(DesktopWindow::gl_proc_address)?;
        Ok(mpv)
    }) {
        Ok(mpv) => {
            services.log(
                LogLevel::Info,
                "mpv",
                &format!("loaded '{}' with GL FBO context", mpv.loaded_library_name()),
            );
            DesktopVideoPlayer::Mpv(mpv)
        }
        Err(error) => {
            services.log(
                LogLevel::Warn,
                "mpv",
                &format!("playback unavailable: {error}"),
            );
            DesktopVideoPlayer::Unavailable {
                error,
                fallback: NullVideoPlayerBackend::new(RenderMode::OpenGlFramebuffer),
                pending_events: VecDeque::new(),
            }
        }
    }
}

fn main() -> ExitCode {
    ensure_c_numeric_locale();

    let cli = match CliOptions::parse() {
        Ok(opts) => opts,
        Err(err) => {
            eprintln!("error: {err}");
            return ExitCode::from(2);
        }
    };
    if cli.show_help {
        print_help();
        return ExitCode::SUCCESS;
    }
    if cli.show_version {
        println!("beroe {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }

    let services = Arc::new(DesktopPlatformServices::new());
    if let Err(err) = services.ensure_directories() {
        services.log(LogLevel::Warn, "services", &err.to_string());
    }
    if cli.check_mpv {
        return match DesktopMpvBackend::probe_library() {
            Ok(p) => {
                services.log(
                    LogLevel::Info,
                    "mpv",
                    &format!(
                        "loaded '{}' (API {}.{})",
                        p.library_name, p.client_api_major, p.client_api_minor
                    ),
                );
                ExitCode::SUCCESS
            }
            Err(err) => {
                services.log(LogLevel::Error, "mpv", &err.to_string());
                ExitCode::from(1)
            }
        };
    }

    let mut win_cfg = DesktopWindowConfig {
        fullscreen: cli.fullscreen,
        ..DesktopWindowConfig::default()
    };
    if let Some(scale) = cli.scale {
        win_cfg.width =
            ((win_cfg.width as f32 * scale).round() as u32).clamp(win_cfg.min_width, 7680);
        win_cfg.height =
            ((win_cfg.height as f32 * scale).round() as u32).clamp(win_cfg.min_height, 4320);
    }
    if let Some(profile) = cli.gl_profile {
        win_cfg.gl_profile = profile;
    }

    let mut window = match DesktopWindow::new(&win_cfg) {
        Ok(win) => win,
        Err(err) => {
            services.log(LogLevel::Error, "window", &err.to_string());
            return ExitCode::from(1);
        }
    };
    let mut translator = DesktopInputTranslator::new(window.logical_size(), window.drawable_size());
    if let Some(ctrl) = window.controller_subsystem() {
        translator.open_initial_controllers(ctrl);
    }
    let mut player = init_video_player(&window, &services);

    let platform_dyn: Arc<dyn PlatformServices> =
        Arc::clone(&services) as Arc<dyn PlatformServices>;
    let mut rt_cfg = RuntimeConfig::from_platform(platform_dyn.as_ref());
    if cli.server_url.is_some() {
        rt_cfg.auto_bootstrap = false;
    }
    let mut runtime = match CoreRuntime::from_platform_with_config(platform_dyn, rt_cfg) {
        Ok(rt) => rt,
        Err(err) => {
            services.log(LogLevel::Error, "runtime", &err.to_string());
            let _ = window.make_gl_current();
            player.detach_opengl_context();
            return ExitCode::from(1);
        }
    };

    let settings = runtime.settings().clone();
    let vram_budget = settings
        .texture_cache_max_bytes
        .min(TV_TEXTURE_VRAM_BUDGET_BYTES);
    let ui_renderer = match GlApi::load_with(|sym| window.get_gl_proc_address(sym))
        .and_then(|gl| UiRenderer::new(gl, vram_budget))
    {
        Ok(r) => r,
        Err(err) => {
            services.log(LogLevel::Error, "gl_ui", &err.to_string());
            runtime.shutdown();
            let _ = window.make_gl_current();
            player.detach_opengl_context();
            return ExitCode::from(1);
        }
    };

    let mut ui = UiApp::new(ui_renderer, settings);
    ui.set_render_mode(player.render_mode());
    if let Some(server_url) = cli.server_url {
        let _ = ui
            .onboarding_mut()
            .bootstrap_from_saved(runtime.saved_accounts());
        let norm = server_url.trim().trim_end_matches('/');
        let saved_sess = runtime
            .saved_accounts()
            .sessions
            .iter()
            .find(|s| {
                s.server_url
                    .trim_end_matches('/')
                    .eq_ignore_ascii_case(norm)
            })
            .cloned();
        let action = saved_sess.map_or(AppAction::ConnectToServer { url: server_url }, |session| {
            AppAction::ResumeSession { session }
        });
        runtime.submit_actions(std::iter::once(action), &mut player);
    } else {
        ui.bootstrap_saved_accounts(runtime.saved_accounts());
    }

    let (mut input_batch, mut extra_actions) = (Vec::with_capacity(16), Vec::new());
    let (mut window_focused, mut window_visible, mut running) = (true, true, true);
    let mut last_tick = Instant::now();

    while running {
        let frame_start = Instant::now();
        let dt = frame_start.saturating_duration_since(last_tick);
        last_tick = frame_start;

        let text_active = ui.is_text_input_active();
        translator.set_text_input_active(text_active);
        window.set_text_input_enabled(text_active);

        input_batch.clear();
        window.poll_input_events(&mut translator, &mut input_batch);
        translator.tick(dt, &mut input_batch);
        window.sync_cursor_visibility(translator.is_cursor_visible());

        extra_actions.clear();
        let mut next_vol = runtime.volume_percent();
        for event in input_batch.drain(..) {
            match event {
                InputEvent::KeyDown {
                    key: KeyCode::ToggleFullscreen,
                    repeat: false,
                } => {
                    if let Err(err) = window.toggle_fullscreen() {
                        services.log(LogLevel::Warn, "window", &err.to_string());
                    }
                }
                InputEvent::KeyDown {
                    key: KeyCode::Mute,
                    repeat: false,
                } => {
                    let _ = player.set_muted(!player.is_muted());
                }
                InputEvent::KeyDown {
                    key: KeyCode::VolumeUp,
                    ..
                } => {
                    next_vol = next_vol.saturating_add(5).min(100);
                    extra_actions.push(AppAction::SetVolume {
                        volume_percent: next_vol,
                    });
                }
                InputEvent::KeyDown {
                    key: KeyCode::VolumeDown,
                    ..
                } => {
                    next_vol = next_vol.saturating_sub(5);
                    extra_actions.push(AppAction::SetVolume {
                        volume_percent: next_vol,
                    });
                }
                InputEvent::FocusChanged { focused } => {
                    window_focused = focused;
                    ui.handle_input(event);
                }
                InputEvent::AppVisibilityChanged { visible } => {
                    window_visible = visible;
                    ui.handle_input(event);
                }
                other => ui.handle_input(other),
            }
        }

        ui.tick(dt.as_secs_f32().min(0.1));
        let mut actions = ui.take_actions();
        actions.append(&mut extra_actions);

        let step = runtime.step(actions, &mut player);
        for event in step.core_events {
            match event {
                CoreEvent::ImageDecoded { bitmap } => {
                    let _ = ui.enqueue_decoded_image(bitmap);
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
                services.set_av1_disabled(true);
            }
            ui.apply_player_event(pev);
        }
        if !ui.pending_actions().is_empty() {
            let follow_up = ui.take_actions();
            runtime.submit_actions(follow_up, &mut player);
        }

        let text_active_after = ui.is_text_input_active();
        translator.set_text_input_active(text_active_after);
        window.set_text_input_enabled(text_active_after);

        let playing_unpaused =
            runtime.active_plan().is_some() && player.is_mpv_ready() && !player.is_paused();
        window.set_screensaver_enabled(!playing_unpaused);
        if step.should_exit || runtime.should_exit() {
            running = false;
        }

        let (dw, dh) = window.drawable_size();
        let (dw, dh) = (dw.max(1), dh.max(1));
        if ui.active_player().is_some() && runtime.active_plan().is_some() && player.is_mpv_ready()
        {
            window.clear(0.0, 0.0, 0.0, 1.0);
            if let Err(err) = player.render_gl_frame(window.default_fbo_target()) {
                services.log(LogLevel::Warn, "mpv_gl", &err.to_string());
            }
            ui.renderer().gl.bind_framebuffer(0);
            ui.renderer().gl.active_texture_unit(0);
            let _ = ui.render_with_config(FrameConfig {
                logical_width: LOGICAL_CANVAS_WIDTH_F32,
                logical_height: LOGICAL_CANVAS_HEIGHT_F32,
                physical_width: dw,
                physical_height: dh,
                render_mode: player.render_mode(),
                video_active: true,
                video_rect: None,
                preserve_fbo_video: true,
            });
        } else {
            if ui.active_player().is_some() {
                window.clear(0.0, 0.0, 0.0, 1.0);
            }
            ui.renderer().gl.bind_framebuffer(0);
            ui.renderer().gl.active_texture_unit(0);
            let _ = ui.render(dw, dh);
        }
        window.swap_buffers();
        player.report_gl_swap();

        let elapsed = frame_start.elapsed();
        if (!window_focused || !window_visible || elapsed < VSYNC_SPIN_GUARD)
            && elapsed < TARGET_FRAME_DURATION
        {
            std::thread::sleep(TARGET_FRAME_DURATION - elapsed);
        }
    }

    runtime.shutdown();
    let _ = player.stop();
    if let Err(err) = window.make_gl_current() {
        services.log(LogLevel::Warn, "window", &err.to_string());
    }
    player.detach_opengl_context();
    ui.destroy();
    drop(ui);
    drop(player);
    drop(runtime);
    drop(translator);
    drop(window);
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_strs(args: &[&str]) -> Result<CliOptions, String> {
        CliOptions::parse_from(args.iter().map(OsString::from))
    }

    #[test]
    fn cli_parses_flags_and_window_mode_overrides() {
        let opts = parse_strs(&[
            "--fullscreen",
            "--windowed",
            "--scale=1.5",
            "--server",
            "http://192.168.1.50:8096",
        ])
        .unwrap();
        assert!(!opts.fullscreen);
        assert_eq!(opts.scale, Some(1.5));
        assert_eq!(opts.server_url.as_deref(), Some("http://192.168.1.50:8096"));

        let fs = parse_strs(&["--windowed", "-f", "--gl-profile=gles2"]).unwrap();
        assert!(fs.fullscreen);
        assert_eq!(fs.gl_profile, Some(GlContextProfile::OpenGlEs20));
    }

    #[test]
    fn cli_rejects_invalid_scale_and_unknown_flags() {
        for bad in [
            &["--scale", "0.0"][..],
            &["--server", "   "],
            &["--unknown"],
        ] {
            assert!(parse_strs(bad).is_err());
        }
    }
}
