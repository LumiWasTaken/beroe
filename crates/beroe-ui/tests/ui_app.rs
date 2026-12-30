use beroe_backend::{InputEvent, KeyCode, PlayerEvent, PointerButton, RenderMode, WEBOS_KEY_BACK};
use beroe_models::{
    AppAction, AuthSession, CollectionType, CoreEvent, DecodedImageBitmap, DecodedImageFormat,
    HomeFeed, ItemDetailBundle, LatestLibraryRow, LibraryView, MediaItem, MediaItemKind,
    MediaSegment, MediaSegmentType, MediaStream, MediaStreamType, PaginatedItems, PlaybackPlan,
    SegmentSkipAction, UserItemData, UserSettings, TICKS_PER_SECOND,
};
use beroe_ui::screens::{OsdModal, HEADER_HEIGHT, LOGICAL_HEIGHT, OSD_IDLE_TIMEOUT_SEC};
use beroe_ui::{
    LibraryScreen, OnboardingStep, PlayerOsd, ScreenId, SettingsScreen, UiApp,
    TV_TEXTURE_VRAM_BUDGET_BYTES,
};

fn headless_app(settings: UserSettings) -> UiApp {
    UiApp::new_headless(settings).expect("headless gles2 init failed")
}

fn press(key: KeyCode) -> InputEvent {
    InputEvent::KeyDown { key, repeat: false }
}

fn webos_back_event() -> InputEvent {
    let back = KeyCode::from_webos_keycode(WEBOS_KEY_BACK).unwrap_or(KeyCode::Back);
    assert_eq!(back, KeyCode::Back);
    press(back)
}

fn sample_session() -> AuthSession {
    AuthSession {
        server_id: "srv-1".to_string(),
        server_url: "https://jelly.example.com".to_string(),
        server_name: "Living Room Jellyfin".to_string(),
        user_id: "usr-1".to_string(),
        username: "Alice".to_string(),
        access_token: "tok-test".to_string(),
        device_id: "dev-webos-1".to_string(),
        primary_image_tag: None,
        last_used_unix_ms: Some(1_700_000_000_000),
    }
}

fn sample_movie(id: &str, name: &str) -> MediaItem {
    MediaItem {
        id: id.to_string(),
        name: name.to_string(),
        kind: MediaItemKind::Movie,
        production_year: Some(2024),
        run_time_ticks: Some(120 * 60 * TICKS_PER_SECOND),
        media_streams: vec![
            MediaStream {
                index: 1,
                stream_type: MediaStreamType::Audio,
                codec: "eac3".to_string(),
                language: Some("eng".to_string()),
                display_title: Some("English EAC3 5.1".to_string()),
                is_default: true,
                ..Default::default()
            },
            MediaStream {
                index: 2,
                stream_type: MediaStreamType::Subtitle,
                codec: "subrip".to_string(),
                language: Some("eng".to_string()),
                display_title: Some("English SRT".to_string()),
                ..Default::default()
            },
        ],
        user_data: UserItemData::default(),
        ..Default::default()
    }
}

#[test]
fn ui_app_navigates_full_stack_and_handles_back_461_across_modals_and_history() {
    let mut app = headless_app(UserSettings::default_desktop());
    assert_eq!(app.active_screen(), ScreenId::Onboarding);
    assert_eq!(
        app.textures().max_vram_bytes(),
        TV_TEXTURE_VRAM_BUDGET_BYTES
    );

    app.onboarding_mut().set_step(OnboardingStep::AddServer);
    app.handle_input(webos_back_event());
    assert_eq!(app.onboarding().step(), OnboardingStep::ServerSelect);

    app.apply_event(&CoreEvent::Authenticated {
        session: sample_session(),
    });
    assert_eq!(app.active_screen(), ScreenId::Home);
    assert!(app.take_actions().contains(&AppAction::LoadHome));

    let movies_view = LibraryView {
        id: "lib-movies".to_string(),
        name: "Movies".to_string(),
        collection_type: CollectionType::Movies,
        ..Default::default()
    };
    let (first_movie, second_movie) = (
        sample_movie("mov-1", "Blade Runner 2049"),
        sample_movie("mov-2", "Arrival"),
    );
    app.set_home_feed(HomeFeed {
        views: vec![movies_view.clone()],
        resume: vec![first_movie.clone()],
        next_up: Vec::new(),
        latest_rows: vec![LatestLibraryRow {
            view: movies_view,
            items: vec![first_movie.clone(), second_movie.clone()],
        }],
    });
    let _ = app.take_actions();

    app.handle_input(press(KeyCode::Ok));
    assert_eq!(app.screen_stack(), vec![ScreenId::Home, ScreenId::Library]);
    app.apply_event(&CoreEvent::LibraryPageLoaded {
        parent_id: "lib-movies".to_string(),
        page: PaginatedItems {
            items: vec![first_movie.clone(), second_movie.clone()],
            total_record_count: 2,
            start_index: 0,
        },
    });
    let _ = app.take_actions();

    app.handle_input(press(KeyCode::Right));
    assert_eq!(
        app.active_library().map(LibraryScreen::focused_item_index),
        Some(1)
    );
    app.handle_input(press(KeyCode::Ok));
    assert_eq!(
        app.screen_stack(),
        vec![ScreenId::Home, ScreenId::Library, ScreenId::Detail]
    );
    app.apply_event(&CoreEvent::ItemDetailLoaded {
        detail: Box::new(ItemDetailBundle {
            item: second_movie.clone(),
            similar: vec![first_movie],
            ..Default::default()
        }),
    });
    let _ = app.take_actions();

    app.handle_input(press(KeyCode::Red));
    app.handle_input(webos_back_event());
    assert_eq!(app.active_screen(), ScreenId::Detail);

    app.open_settings();
    app.handle_input(press(KeyCode::Ok));
    assert_eq!(
        app.active_settings().map(SettingsScreen::is_modal_open),
        Some(true)
    );
    app.handle_input(webos_back_event());
    assert_eq!(
        app.active_settings().map(SettingsScreen::is_modal_open),
        Some(false)
    );
    app.handle_input(InputEvent::PointerDown {
        x: 40.0,
        y: 40.0,
        button: PointerButton::Back,
    });
    assert_eq!(app.active_screen(), ScreenId::Detail);

    app.handle_input(press(KeyCode::Ok));
    assert_eq!(app.active_screen(), ScreenId::Player);
    assert!(app
        .take_actions()
        .iter()
        .any(|a| matches!(a, AppAction::StartPlayback { item_id, .. } if item_id == "mov-2")));
    app.apply_event(&CoreEvent::PlaybackPlanReady {
        plan: Box::new(PlaybackPlan {
            item_id: "mov-2".to_string(),
            item_title: "Arrival".to_string(),
            media_source_id: "ms-2".to_string(),
            play_session_id: "ps-2".to_string(),
            stream_url: "https://jelly.example.com/Videos/mov-2/stream.mkv".to_string(),
            duration_ms: Some(7_200_000),
            audio_tracks: second_movie.media_streams.clone(),
            subtitle_tracks: second_movie.media_streams,
            ..Default::default()
        }),
        external_subtitles: None,
    });
    app.handle_input(press(KeyCode::Red));
    assert_eq!(
        app.active_player().map(PlayerOsd::active_modal),
        Some(OsdModal::SubtitlePicker)
    );
    app.handle_input(webos_back_event());
    assert_eq!(
        app.active_player().map(PlayerOsd::active_modal),
        Some(OsdModal::None)
    );
    app.handle_input(webos_back_event());
    assert_eq!(
        app.active_player().map(PlayerOsd::is_osd_visible),
        Some(false)
    );
    app.handle_input(webos_back_event());
    assert_eq!(app.active_screen(), ScreenId::Detail);
    assert!(app
        .take_actions()
        .iter()
        .any(|a| matches!(a, AppAction::StopPlayback { .. })));

    app.handle_input(webos_back_event());
    assert_eq!(app.active_screen(), ScreenId::Library);
    assert_eq!(
        app.active_library().map(LibraryScreen::focused_item_index),
        Some(1)
    );

    app.handle_input(press(KeyCode::Search));
    assert_eq!(app.active_screen(), ScreenId::Search);
    app.handle_input(webos_back_event());
    if app.active_screen() == ScreenId::Search {
        app.handle_input(webos_back_event());
    }
    assert_eq!(app.active_screen(), ScreenId::Library);
    app.handle_input(webos_back_event());
    assert_eq!(app.active_screen(), ScreenId::Home);

    app.handle_input(webos_back_event());
    assert!(app.is_exit_prompt_open());
    app.handle_input(webos_back_event());
    assert!(!app.is_exit_prompt_open());
    app.handle_input(webos_back_event());
    app.handle_input(press(KeyCode::Right));
    app.handle_input(press(KeyCode::Ok));
    assert_eq!(app.take_actions(), vec![AppAction::ExitApp]);

    assert!(app.enqueue_decoded_image(DecodedImageBitmap {
        cache_key: "poster-test".to_string(),
        width: 16,
        height: 16,
        format: DecodedImageFormat::Rgba8,
        pixels: vec![0xCC; 1024],
    }));
    app.tick(0.016);
    assert!(app.render(1920, 1080).draw_calls >= 1);
    assert_eq!(app.textures().resident_count(), 1);
    app.destroy();
}

#[test]
fn player_osd_detects_skip_intro_window_and_preserves_punch_through_frame_config() {
    let mut app = headless_app(UserSettings::default_tv());
    app.set_render_mode(RenderMode::HardwareOverlayPunchThrough);
    app.set_session(Some(sample_session()));

    let intro = MediaSegment::from_ticks(
        "seg-intro-1",
        "ep-101",
        MediaSegmentType::Intro,
        15 * TICKS_PER_SECOND,
        95 * TICKS_PER_SECOND,
    );
    let comm = MediaSegment::from_ticks(
        "seg-comm-1",
        "ep-101",
        MediaSegmentType::Commercial,
        120 * TICKS_PER_SECOND,
        150 * TICKS_PER_SECOND,
    );
    let mut settings = UserSettings::default_tv();
    settings.segment_actions.intro = SegmentSkipAction::AskToSkip;
    settings.segment_actions.commercial = SegmentSkipAction::AutoSkip;
    app.set_settings(settings);

    app.open_player(
        PlaybackPlan {
            item_id: "ep-101".to_string(),
            item_title: "Pilot".to_string(),
            series_title: Some("Severance".to_string()),
            episode_code: Some("S1:E1".to_string()),
            media_source_id: "ms-101".to_string(),
            play_session_id: "ps-101".to_string(),
            stream_url: "https://jelly.example.com/Videos/ep-101/master.m3u8".to_string(),
            duration_ms: Some(3_000_000),
            segments: vec![intro, comm],
            ..Default::default()
        },
        None,
    );
    app.tick(OSD_IDLE_TIMEOUT_SEC + 0.25);
    assert_eq!(
        app.active_player().map(PlayerOsd::is_osd_visible),
        Some(false)
    );
    let _ = app.render(1920, 1080);

    app.apply_player_event(&PlayerEvent::PositionUpdated {
        position_ms: 14_999,
    });
    assert!(app
        .active_player()
        .and_then(PlayerOsd::active_segment)
        .is_none());

    app.apply_player_event(&PlayerEvent::PositionUpdated {
        position_ms: 30_000,
    });
    assert_eq!(
        app.active_player()
            .and_then(PlayerOsd::active_segment)
            .map(|s| s.kind.skip_button_label()),
        Some("Skip Intro")
    );

    app.handle_input(press(KeyCode::Ok));
    assert_eq!(
        app.take_actions(),
        vec![AppAction::SkipSegment {
            segment_id: "seg-intro-1".to_string(),
            target_ms: 95_000,
        }]
    );
    assert!(app
        .active_player()
        .and_then(PlayerOsd::active_segment)
        .is_none());

    app.apply_player_event(&PlayerEvent::PositionUpdated {
        position_ms: 96_000,
    });
    assert!(app
        .active_player()
        .and_then(PlayerOsd::active_segment)
        .is_none());

    app.apply_player_event(&PlayerEvent::PositionUpdated {
        position_ms: 125_000,
    });
    assert_eq!(
        app.take_actions(),
        vec![AppAction::SkipSegment {
            segment_id: "seg-comm-1".to_string(),
            target_ms: 150_000,
        }]
    );
    app.destroy();
}

#[test]
fn virtualized_library_grid_bounds_cull_10k_catalog_to_visible_window() {
    let mut app = headless_app(UserSettings::default_tv());
    app.set_session(Some(sample_session()));
    app.open_library(LibraryView {
        id: "lib-10k".to_string(),
        name: "4K Movies".to_string(),
        collection_type: CollectionType::Movies,
        ..Default::default()
    });
    let _ = app.take_actions();

    let first_page: Vec<MediaItem> = (0..60)
        .map(|i| sample_movie(&format!("m-{i}"), &format!("Movie #{i}")))
        .collect();
    app.apply_event(&CoreEvent::LibraryPageLoaded {
        parent_id: "lib-10k".to_string(),
        page: PaginatedItems {
            items: first_page,
            total_record_count: 10_000,
            start_index: 0,
        },
    });
    let _ = app.take_actions();

    let lib = app.active_library().expect("library screen inactive");
    assert_eq!(lib.columns(), 6);
    assert_eq!(lib.total_item_count(), 10_000);
    assert_eq!(lib.total_rows(), 1_667);
    let top_rows = lib.visible_row_range();
    assert_eq!(top_rows.start, 0);
    assert!(top_rows.len() <= 5 && lib.visible_card_count() <= 30);

    for _ in 0..12 {
        app.handle_input(InputEvent::PointerWheel {
            x: 960.0,
            y: 540.0,
            delta_x: 0.0,
            delta_y: -8.0,
        });
        app.tick(1.0 / 60.0);
    }
    let lib_scrolled = app.active_library().expect("library screen inactive");
    let mid_rows = lib_scrolled.visible_row_range();
    assert!(mid_rows.start > 0 && mid_rows.end <= lib_scrolled.total_rows() && mid_rows.len() <= 6);

    let probe_idx = (mid_rows.start * 6) as u32;
    let (cx, cy) = lib_scrolled.card_image_rect(probe_idx).center();
    if cy > HEADER_HEIGHT && cy < LOGICAL_HEIGHT {
        app.handle_input(InputEvent::PointerMove {
            x: cx,
            y: cy,
            dx: 24.0,
            dy: 0.0,
        });
        assert_eq!(
            app.active_library().map(LibraryScreen::focused_item_index),
            Some(probe_idx)
        );
    }

    app.open_library(LibraryView {
        id: "lib-clips".to_string(),
        name: "Clips".to_string(),
        collection_type: CollectionType::HomeVideos,
        ..Default::default()
    });
    assert_eq!(app.active_library().map(LibraryScreen::columns), Some(4));
    assert!(app.render(1920, 1080).draw_calls >= 1);
    app.destroy();
}

#[test]
fn player_route_stops_on_exit_and_propagates_eos_or_errors() {
    let mut app = headless_app(UserSettings::default_tv());
    app.set_session(Some(sample_session()));

    app.open_detail_bundle(ItemDetailBundle {
        item: sample_movie("mov-buf", "Interstellar"),
        ..Default::default()
    });
    let _ = app.take_actions();
    app.handle_input(press(KeyCode::Ok));
    assert_eq!(app.active_screen(), ScreenId::Player);
    assert_eq!(app.active_player().map(PlayerOsd::is_buffering), Some(true));
    let _ = app.take_actions();

    app.apply_event(&CoreEvent::ItemDetailLoaded {
        detail: Box::new(ItemDetailBundle {
            item: sample_movie("mov-late", "Late Arrival"),
            ..Default::default()
        }),
    });
    assert_eq!(app.active_screen(), ScreenId::Player);

    app.apply_event(&CoreEvent::Error {
        context: "playback".to_string(),
        message: "PlaybackInfo timeout".to_string(),
    });
    assert_eq!(app.active_screen(), ScreenId::Detail);
    assert_eq!(
        app.take_actions(),
        vec![AppAction::StopPlayback { position_ms: 0 }]
    );

    let make_plan = |id: &str| PlaybackPlan {
        item_id: id.to_string(),
        item_title: "Episode".to_string(),
        media_source_id: "ms-1".to_string(),
        play_session_id: "ps-1".to_string(),
        stream_url: "https://jellyfin.example.org/Videos/ep/stream.mkv".to_string(),
        start_position_ms: 42_000,
        duration_ms: Some(1_200_000),
        ..Default::default()
    };

    app.open_player(make_plan("ep-1"), None);
    let _ = app.take_actions();
    assert!(app.navigate_back());
    assert_eq!(
        app.take_actions(),
        vec![AppAction::StopPlayback {
            position_ms: 42_000
        }]
    );

    app.open_player(make_plan("ep-2"), None);
    let _ = app.take_actions();
    app.apply_event(&CoreEvent::SignedOut);
    assert_eq!(app.active_screen(), ScreenId::Onboarding);
    assert_eq!(
        app.take_actions(),
        vec![AppAction::StopPlayback {
            position_ms: 42_000
        }]
    );

    app.set_session(Some(sample_session()));
    let _ = app.take_actions();
    app.open_player(make_plan("ep-3"), None);
    let _ = app.take_actions();
    app.set_session(Some(sample_session()));
    assert_eq!(app.active_screen(), ScreenId::Home);
    assert_eq!(
        app.take_actions(),
        vec![AppAction::StopPlayback {
            position_ms: 42_000
        }]
    );

    app.open_player(make_plan("ep-4"), None);
    let _ = app.take_actions();
    app.apply_player_event(&PlayerEvent::EndOfStream);
    assert_eq!(app.active_screen(), ScreenId::Home);
    assert_eq!(app.take_actions(), vec![AppAction::PlaybackEnded]);

    app.open_player(make_plan("ep-5"), None);
    let _ = app.take_actions();
    app.apply_player_event(&PlayerEvent::Error {
        message: "HLS transport error".to_string(),
    });
    assert_eq!(app.active_screen(), ScreenId::Home);
    assert_eq!(
        app.take_actions(),
        vec![AppAction::PlaybackFailed {
            message: "HLS transport error".to_string(),
        }]
    );
    assert_eq!(app.error_toast(), Some("HLS transport error"));
    app.destroy();
}

#[test]
fn playback_trim_re_requests_textures_and_caps_route_stack() {
    let mut app = headless_app(UserSettings {
        enable_backdrops: true,
        ..UserSettings::default_tv()
    });
    app.set_session(Some(sample_session()));

    let mut m = sample_movie("mov-art", "Dune");
    m.primary_image_tag = Some("ptag-dune".to_string());
    m.backdrop_image_tags = vec!["btag-dune".to_string()];

    app.set_home_feed(HomeFeed {
        views: Vec::new(),
        resume: Vec::new(),
        next_up: Vec::new(),
        latest_rows: vec![LatestLibraryRow {
            view: LibraryView {
                id: "lib-1".to_string(),
                name: "Movies".to_string(),
                collection_type: CollectionType::Movies,
                ..Default::default()
            },
            items: vec![m],
        }],
    });
    app.tick(0.25);
    let initial_reqs: Vec<String> = app
        .take_actions()
        .into_iter()
        .filter_map(|a| match a {
            AppAction::RequestImage { cache_key, .. } => Some(cache_key),
            _ => None,
        })
        .collect();
    assert!(initial_reqs.iter().any(|k| k.contains("ptag-dune")));
    assert!(initial_reqs.iter().any(|k| k.contains("btag-dune")));

    // 3 MiB each -> 6 MiB total exceeds PLAYBACK_TEXTURE_FLOOR_BYTES (4 MiB).
    for key in &initial_reqs {
        app.apply_event(&CoreEvent::ImageDecoded {
            bitmap: DecodedImageBitmap {
                cache_key: key.clone(),
                width: 1024,
                height: 768,
                format: DecodedImageFormat::Rgba8,
                pixels: vec![0x88; 1024 * 768 * 4],
            },
        });
    }
    app.tick(0.016);
    let _ = app.render(1920, 1080);
    assert_eq!(app.textures().resident_count(), 2);

    app.open_player(
        PlaybackPlan {
            item_id: "mov-art".to_string(),
            item_title: "Dune".to_string(),
            media_source_id: "ms-dune".to_string(),
            play_session_id: "ps-dune".to_string(),
            stream_url: "https://jellyfin.example.org/Videos/mov-art/stream.mkv".to_string(),
            ..Default::default()
        },
        None,
    );
    assert!(app.textures().resident_count() < 2);
    assert!(app.navigate_back());
    let _ = app.take_actions();

    app.tick(0.016);
    let re_requested: Vec<String> = app
        .take_actions()
        .into_iter()
        .filter_map(|a| match a {
            AppAction::RequestImage { cache_key, .. } => Some(cache_key),
            _ => None,
        })
        .collect();
    assert!(!re_requested.is_empty());

    app.open_search();
    app.open_settings();
    app.open_search();
    app.open_settings();
    assert_eq!(
        app.screen_stack(),
        vec![ScreenId::Home, ScreenId::Search, ScreenId::Settings]
    );
    for i in 0..30 {
        app.open_detail(format!("mov-chain-{i}"));
    }
    assert!(app.stack_depth() <= 12);
    assert_eq!(app.screen_stack().first().copied(), Some(ScreenId::Home));
    app.destroy();
}
