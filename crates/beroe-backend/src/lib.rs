#![forbid(unsafe_code)]

pub mod capabilities;
pub mod error;
pub mod input;
pub mod player;
pub mod services;

pub use capabilities::{AudioCapabilities, AudioOutputKind, CodecCapabilities, HdrCapabilities};
pub use error::{BackendError, BackendResult};
pub use input::{
    InputEvent, KeyCode, PointerButton, PointerIdleTracker, WEBOS_KEY_BACK, WEBOS_KEY_BLUE,
    WEBOS_KEY_CHANNEL_DOWN, WEBOS_KEY_CHANNEL_UP, WEBOS_KEY_DOWN, WEBOS_KEY_END,
    WEBOS_KEY_FAST_FORWARD, WEBOS_KEY_GREEN, WEBOS_KEY_GUIDE, WEBOS_KEY_INFO, WEBOS_KEY_LEFT,
    WEBOS_KEY_OK, WEBOS_KEY_PAUSE, WEBOS_KEY_PLAY, WEBOS_KEY_PLAY_PAUSE, WEBOS_KEY_RED,
    WEBOS_KEY_REWIND, WEBOS_KEY_RIGHT, WEBOS_KEY_STOP, WEBOS_KEY_SUBTITLES,
    WEBOS_KEY_TV_CHANNEL_DOWN, WEBOS_KEY_TV_CHANNEL_UP, WEBOS_KEY_UP, WEBOS_KEY_YELLOW,
};
pub use player::{
    GlFboTarget, NullVideoPlayerBackend, PlayerEvent, RenderMode, VideoPlayerBackend, VideoRect,
};
pub use services::{LogLevel, PlatformServices};

#[cfg(test)]
mod tests {
    use beroe_models::PlaybackPlan;

    use super::*;

    #[test]
    fn webos_keycode_mapping_covers_remote_navigation_transport_and_colors() {
        let cases = [
            (WEBOS_KEY_BACK, KeyCode::Back),
            (WEBOS_KEY_OK, KeyCode::Ok),
            (WEBOS_KEY_LEFT, KeyCode::Left),
            (WEBOS_KEY_PLAY_PAUSE, KeyCode::PlayPause),
            (WEBOS_KEY_RED, KeyCode::Red),
            (WEBOS_KEY_BLUE, KeyCode::Blue),
            (WEBOS_KEY_END, KeyCode::End),
            (WEBOS_KEY_TV_CHANNEL_UP, KeyCode::ChannelUp),
            (WEBOS_KEY_GUIDE, KeyCode::Guide),
            (WEBOS_KEY_SUBTITLES, KeyCode::Subtitles),
            (55, KeyCode::Digit7),
        ];
        for (raw, expected) in cases {
            assert_eq!(KeyCode::from_webos_keycode(raw), Some(expected));
        }
        assert_eq!(KeyCode::Digit7.digit_value(), Some(7));
    }

    #[test]
    fn magic_remote_pointer_idle_tracker_enforces_euclidean_deadzone_nan_guard_and_activity() {
        let mut tracker = PointerIdleTracker::default();
        assert!(tracker.is_mouse_idle());

        assert!(!tracker.on_pointer_move(f32::NAN, 400.0));
        assert!(!tracker.tick(f32::NAN));

        // hypot(7, 5) = 8.60 < 10px deadzone
        assert!(!tracker.on_pointer_move(500.0, 400.0));
        assert!(!tracker.on_pointer_move(507.0, 405.0));
        assert!(tracker.is_mouse_idle());

        // hypot(8, 7) = 10.63 >= 10px deadzone
        assert!(tracker.on_pointer_move(508.0, 407.0));
        assert!(!tracker.is_mouse_idle());

        tracker.on_key_down(KeyCode::Right);
        assert!(tracker.is_mouse_idle());

        tracker.record_activity();
        assert!(!tracker.is_mouse_idle());
        assert!(!tracker.tick(2.5));
        assert!(tracker.tick(0.6));
        assert!(tracker.is_mouse_idle());

        tracker.record_activity();
        tracker.set_idle();
        assert!(tracker.is_mouse_idle());
    }

    #[test]
    fn null_player_backend_clears_stale_events_and_rejects_unsupported_defaults() {
        let mut player = NullVideoPlayerBackend::new(RenderMode::HardwareOverlayPunchThrough);
        assert_eq!(
            player.render_mode(),
            RenderMode::HardwareOverlayPunchThrough
        );
        assert_eq!(GlFboTarget::default().internal_format, 0);

        let plan = PlaybackPlan {
            item_id: "item-1".to_string(),
            item_title: "Test Clip".to_string(),
            media_source_id: "src-1".to_string(),
            play_session_id: "sess-1".to_string(),
            stream_url: "https://media.example.com/Videos/item-1/stream.mkv".to_string(),
            start_position_ms: 12_000,
            duration_ms: Some(120_000),
            ..Default::default()
        };

        player.load(&plan).expect("first load");
        player.load(&plan).expect("second load");
        assert!(!player.is_paused());
        assert_eq!(player.position_ms(), 12_000);
        assert_eq!(player.duration_ms(), Some(120_000));
        assert_eq!(
            player.poll_event(),
            Some(PlayerEvent::Loaded {
                duration_ms: Some(120_000)
            })
        );
        assert_eq!(player.poll_event(), Some(PlayerEvent::Playing));
        assert_eq!(player.poll_event(), None);

        player.seek_ms(45_000).expect("seek");
        assert_eq!(player.position_ms(), 45_000);

        assert!(matches!(
            player.select_audio_track(1),
            Err(BackendError::Unsupported { .. })
        ));
        assert!(matches!(
            player.select_subtitle_track(Some(2)),
            Err(BackendError::Unsupported { .. })
        ));
        assert!(matches!(
            player.set_playback_rate(1.5),
            Err(BackendError::Unsupported { .. })
        ));
        player.report_gl_swap();

        player.pause().expect("pause");
        assert!(player.is_paused());
        player.set_volume(80).expect("volume");
        assert_eq!(player.volume_percent(), 80);

        player.stop().expect("stop");
        assert!(player.loaded_url().is_none());
        assert_eq!(player.poll_event(), None);
    }

    #[test]
    fn capability_presets_reflect_webos_optical_arc_and_desktop_hdr_limits() {
        let webos = CodecCapabilities::webos_tv();
        assert!(!webos.supports_native_complex_subtitles);
        assert!(webos.supports_av1);
        assert!(!webos.hdr.hdr10_plus);
        assert!(!webos.hdr.dolby_vision_profile5);
        assert!(webos.hdr.dolby_vision_with_fallback);

        let desktop = CodecCapabilities::desktop_mpv();
        assert!(!desktop.hdr.dolby_vision_profile5);

        let optical = AudioCapabilities::webos_optical();
        assert_eq!(optical.output_kind, AudioOutputKind::Optical);
        assert_eq!(optical.max_channels, 6);
        assert!(!optical.supports_eac3);
        assert!(optical.supports_ac3);

        let arc = AudioCapabilities::webos_arc();
        assert_eq!(arc.output_kind, AudioOutputKind::ExternalArc);
        assert_eq!(arc.max_channels, 6);
        assert!(arc.supports_eac3);
        assert!(!arc.earc_active);

        let fallback = webos.without_av1();
        assert!(!fallback.supports_av1);
        assert!(fallback.supports_hevc);
    }

    #[test]
    fn backend_cross_thread_types_are_send_and_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<AudioCapabilities>();
        assert_send_sync::<CodecCapabilities>();
        assert_send_sync::<HdrCapabilities>();
        assert_send_sync::<BackendError>();
        assert_send_sync::<InputEvent>();
        assert_send_sync::<KeyCode>();
        assert_send_sync::<PointerIdleTracker>();
        assert_send_sync::<GlFboTarget>();
        assert_send_sync::<PlayerEvent>();
        assert_send_sync::<Box<dyn PlatformServices>>();
    }
}
