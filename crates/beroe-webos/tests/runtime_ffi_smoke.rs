#![cfg(target_os = "linux")]

use std::path::PathBuf;
use std::process::Command;

use beroe_backend::{LogLevel, PlayerEvent, VideoPlayerBackend, VideoRect};
use beroe_models::{MediaTransportProtocol, PlayMethod, PlaybackPlan, DEFAULT_TV_MAX_BITRATE_BPS};
use beroe_webos::{
    ensure_webos_app_id_env, set_webos_app_id_env, PmLogLogger, WebOsNdlBackend,
    DEFAULT_WEBOS_APP_ID,
};

const MOCK_WEBOS_C_SRC: &str = r#"
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

typedef void (*ndl_event_cb_t)(const char*);

static ndl_event_cb_t g_cb = NULL;
static int64_t g_pos_ms = 0;
static int g_last_audio_track = -1;
static int g_pmlog_dummy_ctx = 42;
static int g_pmlog_calls = 0;

int NDL_MediaInit(void* reserved) {
    if (reserved != NULL) {
        return -1;
    }
    const char* app_id = getenv("APPID");
    if (app_id == NULL || app_id[0] == '\0') {
        return -1;
    }
    g_pos_ms = 0;
    return 0;
}

int NDL_MediaQuit(void* reserved) {
    if (reserved != NULL) {
        return -1;
    }
    g_cb = NULL;
    return 0;
}

int NDL_MediaSubscribeEvents(ndl_event_cb_t cb) {
    if (cb == NULL) {
        return -1;
    }
    g_cb = cb;
    return 0;
}

int NDL_MediaLoad(const char* url) {
    if (url == NULL || url[0] == '\0') {
        return -1;
    }
    if (g_cb != NULL) {
        g_cb("{\"sourceInfo\":{\"programInfo\":[{\"duration\":90000}]}}");
        g_cb("{\"loadCompleted\":{}}");
    }
    return 0;
}

int NDL_MediaLoadWithOption(const char* url, const char* option_json) {
    if (url == NULL || option_json == NULL || strstr(option_json, "\"option\"") == NULL) {
        return -1;
    }
    g_pos_ms = 12500;
    if (g_cb != NULL) {
        g_cb("{\"sourceInfo\":{\"programInfo\":[{\"duration\":90000}]}}");
        g_cb("{\"loadCompleted\":{}}");
    }
    return 0;
}

int NDL_MediaPlay(void) {
    if (g_cb != NULL) {
        g_cb("{\"playing\":{}}");
    }
    return 0;
}

int NDL_MediaPause(void) {
    if (g_cb != NULL) {
        g_cb("{\"paused\":{}}");
    }
    return 0;
}

int NDL_MediaSeekTo(int64_t pos_ms) {
    if (pos_ms < 0) {
        return -1;
    }
    g_pos_ms = pos_ms;
    if (g_cb != NULL) {
        g_cb("{\"seekDone\":{}}");
    }
    return 0;
}

int64_t NDL_MediaGetCurrentPosition(void) {
    return g_pos_ms;
}

int NDL_MediaSelectTrack(const char* type, int index) {
    if (type == NULL || index < 0) {
        return -1;
    }
    if (strcmp(type, "audio") == 0) {
        g_last_audio_track = index;
    }
    return 0;
}

int NDL_MediaSetSubtitleEnable(int enable) {
    (void)enable;
    return 0;
}

int NDL_MediaSetPlaybackRate(double rate) {
    if (rate <= 0.0 || rate > 16.0) {
        return -1;
    }
    return 0;
}

int NDL_MediaSetDisplayWindow(int x, int y, int w, int h, int flag) {
    if (x < 0 || y < 0 || w < 0 || h < 0 || (flag != 1 && flag != 2)) {
        return -1;
    }
    return 0;
}

int NDL_MediaUnload(void) {
    g_pos_ms = 0;
    return 0;
}

const char* NDL_MediaGetError(void) {
    return "mock ok";
}

int PmLogGetContext(const char* name, void** out_ctx) {
    if (name == NULL || out_ctx == NULL) {
        return -1;
    }
    *out_ctx = &g_pmlog_dummy_ctx;
    return 0;
}

int PmLogString_(void* ctx, int level, const char* msgid, const char* kvpairs, const char* message) {
    if (ctx == NULL) {
        return -1;
    }
    if (level == 7) {
        /* kPmLogLevel_Debug requires NULL msgid and kvpairs */
        if (msgid != NULL || kvpairs != NULL || message == NULL) {
            return -2;
        }
    } else if (msgid == NULL || kvpairs == NULL || message == NULL) {
        return -3;
    }
    g_pmlog_calls += 1;
    return 0;
}
"#;

fn compile_mock_so() -> Option<PathBuf> {
    Command::new("cc").arg("--version").output().ok()?;

    let dir = std::env::temp_dir().join(format!("beroe_webos_mock_{}", std::process::id()));
    std::fs::create_dir_all(&dir).ok()?;
    let c_path = dir.join("mock_webos.c");
    let so_path = dir.join("libmock_webos.so");
    std::fs::write(&c_path, MOCK_WEBOS_C_SRC).ok()?;

    let status = Command::new("cc")
        .args(["-shared", "-fPIC", "-O2"])
        .arg(&c_path)
        .arg("-o")
        .arg(&so_path)
        .status()
        .ok()?;
    status.success().then_some(so_path)
}

#[test]
fn runtime_libloading_exercises_ndl_media_and_pmlog_end_to_end() {
    let Some(so_path) = compile_mock_so() else {
        return;
    };
    let so_str = so_path.to_string_lossy().into_owned();
    let candidates = [so_str.as_str()];

    std::env::remove_var("APPID");
    assert!(WebOsNdlBackend::with_candidates(DEFAULT_WEBOS_APP_ID, None, &candidates).is_err());
    assert_eq!(
        ensure_webos_app_id_env(DEFAULT_WEBOS_APP_ID),
        "org.beroe.app"
    );

    let logger = PmLogLogger::with_candidates("beroe-test", &candidates);
    assert!(logger.is_native_active());
    logger.log(LogLevel::Info, "ffi_test", "info log");
    logger.log(LogLevel::Debug, "ffi_test", "debug log");

    let mut player = WebOsNdlBackend::with_candidates(
        DEFAULT_WEBOS_APP_ID,
        Some("_export_window_test".to_string()),
        &candidates,
    )
    .expect("ndl init with APPID");
    assert_eq!(player.app_id(), "org.beroe.app");
    assert_eq!(std::env::var("APPID").as_deref(), Ok("org.beroe.app"));
    assert_eq!(player.exported_window_id(), Some("_export_window_test"));

    let plan = PlaybackPlan {
        item_id: "ep-10".to_string(),
        item_title: "Episode Ten".to_string(),
        media_source_id: "ms-10".to_string(),
        play_session_id: "ps-10".to_string(),
        stream_url: "https://jellyfin.example.test/Videos/ep-10/stream.mkv".to_string(),
        play_method: PlayMethod::DirectPlay,
        transport: MediaTransportProtocol::HttpProgressive,
        max_bitrate_bps: DEFAULT_TV_MAX_BITRATE_BPS,
        start_position_ms: 12_500,
        selected_audio_stream_index: Some(2),
        ..Default::default()
    };

    player.load(&plan).expect("load");
    assert_eq!(player.duration_ms(), Some(90_000));
    assert_eq!(player.position_ms(), 12_500);
    assert!(!player.is_paused());

    assert_eq!(
        player.poll_event(),
        Some(PlayerEvent::Loaded {
            duration_ms: Some(90_000)
        })
    );
    assert_eq!(player.poll_event(), Some(PlayerEvent::Playing));

    player.seek_ms(33_000).expect("seek");
    assert_eq!(player.position_ms(), 33_000);
    assert_eq!(
        player.poll_event(),
        Some(PlayerEvent::SeekCompleted {
            position_ms: 33_000
        })
    );

    player.select_audio_track(1).expect("audio track switch");
    player.set_playback_rate(1.25).expect("playback rate");
    player
        .set_display_rect(VideoRect {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        })
        .expect("fullscreen display rect");
    player.pause().expect("pause");
    assert!(player.is_paused());
    player.stop().expect("stop");

    drop(player);
    drop(logger);
    if let Some(parent) = so_path.parent() {
        let _ = std::fs::remove_dir_all(parent);
    }
    set_webos_app_id_env(DEFAULT_WEBOS_APP_ID);
}
