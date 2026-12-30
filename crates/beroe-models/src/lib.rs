#![forbid(unsafe_code)]

pub mod actions;
pub mod auth;
pub mod media;
pub mod playback;
pub mod serde_helpers;
pub mod server;
pub mod settings;

pub use actions::{AppAction, CoreEvent, DecodedImageBitmap, DecodedImageFormat};
pub use auth::{
    format_media_browser_header, AuthSession, PublicUser, QuickConnectResult, QuickConnectStage,
    SavedAccountsState,
};
pub use media::{
    CardAspect, ChapterInfo, CollectionType, HomeFeed, ImageType, ItemDetailBundle, ItemFilter,
    LatestLibraryRow, LibraryFilters, LibraryQuery, LibraryView, MediaItem, MediaItemKind,
    MediaProtocol, MediaSourceInfo, MediaStream, MediaStreamType, PaginatedItems, PersonCredit,
    PersonRoleKind, SearchResults, SortField, SortOrder, UserItemData,
};
pub use playback::{
    canonical_language_code, languages_match, ms_to_ticks, select_preferred_audio_stream,
    select_preferred_subtitle_stream, ticks_to_ms, MediaSegment, MediaSegmentType,
    MediaTransportProtocol, PlayMethod, PlaybackPlan, PlaybackProgressReport, PlaybackReportEvent,
    SegmentSkipAction, SubtitleCue, SubtitleDelivery, SubtitleTrackData, TICKS_PER_MS,
    TICKS_PER_SECOND,
};
pub use serde_helpers::{
    deserialize_non_negative_opt_u16, deserialize_non_negative_opt_u32,
    deserialize_non_negative_opt_u64, deserialize_non_negative_opt_u8,
    deserialize_non_negative_u32, deserialize_non_negative_u64, deserialize_string_map,
    null_to_default,
};
pub use server::{DiscoveredServer, PublicServerInfo, ServerEndpoint};
pub use settings::{
    BurnSubtitlesMode, MediaSegmentPreferences, SubtitleAppearance, SubtitleSelectionMode,
    UserSettings, DEFAULT_DESKTOP_MAX_BITRATE_BPS, DEFAULT_IMAGE_CACHE_MAX_BYTES,
    DEFAULT_TEXTURE_CACHE_MAX_BYTES, DEFAULT_TV_MAX_BITRATE_BPS,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_endpoint_joins_paths_deduplicates_subpaths_and_passes_absolute_urls() {
        let ep = ServerEndpoint::new(
            "Living Room",
            "https://media.example.com/jellyfin/?a=1#frag ",
        );
        assert_eq!(ep.base_url, "https://media.example.com/jellyfin");

        let cases = [
            (
                "/System/Info/Public",
                "https://media.example.com/jellyfin/System/Info/Public",
            ),
            (
                "/jellyfin/System/Info/Public",
                "https://media.example.com/jellyfin/System/Info/Public",
            ),
            (
                "/Jellyfin/Videos/ep-1/master.m3u8?api_key=abc",
                "https://media.example.com/jellyfin/Videos/ep-1/master.m3u8?api_key=abc",
            ),
            (
                "jellyfin/Videos/ep-1/master.m3u8",
                "https://media.example.com/jellyfin/Videos/ep-1/master.m3u8",
            ),
            (
                "https://cdn.example.net/stream.mkv",
                "https://cdn.example.net/stream.mkv",
            ),
            ("", "https://media.example.com/jellyfin"),
        ];
        for (input, expected) in cases {
            assert_eq!(ep.endpoint_url(input), expected);
        }

        // Subpath colliding with a controller route (`/Videos`) must only strip double prefixes.
        let tricky = ServerEndpoint::new("Tricky", "https://media.example.com/Videos");
        assert_eq!(
            tricky.endpoint_url("/Videos/ep-1/master.m3u8"),
            "https://media.example.com/Videos/Videos/ep-1/master.m3u8"
        );
        assert_eq!(
            tricky.endpoint_url("/Videos/Videos/ep-1/master.m3u8"),
            "https://media.example.com/Videos/Videos/ep-1/master.m3u8"
        );
    }

    #[test]
    fn discovered_server_and_public_user_tolerate_nulls_and_omitted_fields() {
        let raw = r#"{
            "Id": "srv-001",
            "Name": "Cinema Server",
            "Address": "http://192.168.1.50:8096/",
            "EndpointAddress": "192.168.1.50:8096"
        }"#;
        let parsed: DiscoveredServer = serde_json::from_str(raw).unwrap();
        assert_eq!(parsed.id, "srv-001");
        assert_eq!(parsed.name, "Cinema Server");
        let endpoint = parsed.to_endpoint();
        assert_eq!(endpoint.base_url, "http://192.168.1.50:8096");
        assert_eq!(endpoint.id.as_deref(), Some("srv-001"));

        let null_addr: DiscoveredServer =
            serde_json::from_str(r#"{"Id": null, "Name": "NAS", "Address": null}"#).unwrap();
        assert_eq!(null_addr.address, "");
        assert_eq!(null_addr.to_endpoint().id, None);

        let null_user: PublicUser =
            serde_json::from_str(r#"{"Id": null, "Name": null, "HasPassword": null}"#).unwrap();
        assert_eq!(null_user.id, "");
        assert!(!null_user.has_password);
    }

    #[test]
    fn media_source_and_stream_tolerate_negative_sentinels_nulls_and_10_8_hdr_metadata() {
        let raw = r#"{
            "Id": "ms-1",
            "Name": null,
            "DefaultAudioStreamIndex": -1,
            "DefaultSubtitleStreamIndex": -1,
            "RequiredHttpHeaders": null,
            "Size": -1,
            "MediaStreams": [
                {
                    "Index": -1,
                    "Type": "Video",
                    "Codec": "h264",
                    "Profile": "High 10",
                    "BitDepth": -1,
                    "DvProfile": 5,
                    "ColorTransfer": "smpte2084"
                },
                {
                    "Index": 1,
                    "Type": "Audio",
                    "Codec": null,
                    "Channels": -1,
                    "AudioSpatialFormat": "DolbyAtmos"
                }
            ]
        }"#;
        let ms: MediaSourceInfo = serde_json::from_str(raw).unwrap();
        assert_eq!(ms.default_audio_stream_index, None);
        assert_eq!(ms.default_subtitle_stream_index, None);
        assert_eq!(ms.size_bytes, None);
        assert!(ms.required_http_headers.is_empty());

        let video = &ms.media_streams[0];
        assert_eq!(video.index, 0);
        assert_eq!(video.bit_depth, None);
        assert!(video.is_hi10p_h264());
        assert!(video.is_dolby_vision_without_fallback());
        assert_eq!(video.hdr_badge(), Some("DV"));

        let audio = &ms.media_streams[1];
        assert_eq!(audio.codec, "");
        assert_eq!(audio.channels, None);
        assert!(audio.is_dolby_atmos());
    }

    #[test]
    fn media_browser_header_enforces_printable_ascii_and_validates_tokens() {
        let header = format_media_browser_header(
            "Beroe",
            "LG \"WebOS\"\nTV",
            "device-uuid-1234",
            "0.1.0",
            Some("tok-abc"),
        );
        assert_eq!(
            header,
            "MediaBrowser Client=\"Beroe\", Device=\"LG _WebOS_TV\", DeviceId=\"device-uuid-1234\", Version=\"0.1.0\", Token=\"tok-abc\""
        );

        let unicode_header = format_media_browser_header(
            "Beroe",
            "Alex\u{2019}s M\u{00FC}ller \u{30C6}\u{30EC}\u{30D3}",
            "dev-1",
            "0.1.0",
            Some("bad\"token"),
        );
        assert!(unicode_header
            .bytes()
            .all(|b| (0x20..=0x7E).contains(&b) && b != b'\\'));
        assert!(unicode_header.contains("Alex's M%C3%BCller %E3%83%86%E3%83%AC%E3%83%93"));
        assert!(!unicode_header.contains("Token="));
    }

    #[test]
    fn saved_accounts_scopes_sessions_by_server_and_preserves_active_server_on_logout() {
        let mut state = SavedAccountsState::default();
        for (id, name, base_url) in [
            ("srv-a", "Server A", "http://192.168.1.50:8096"),
            ("srv-b", "Server B", "http://192.168.1.51:8096"),
        ] {
            state.upsert_server(ServerEndpoint {
                id: Some(id.to_string()),
                name: name.to_string(),
                base_url: base_url.to_string(),
                ..Default::default()
            });
        }

        for (url, username, token) in [
            ("http://192.168.1.50:8096", "Alice", "tok-a"),
            ("http://192.168.1.51:8096", "Alice B", "tok-b"),
        ] {
            state.upsert_session(AuthSession {
                server_id: String::new(),
                server_url: url.to_string(),
                user_id: "u-shared".to_string(),
                username: username.to_string(),
                access_token: token.to_string(),
                device_id: "dev".to_string(),
                ..Default::default()
            });
        }
        assert_eq!(state.sessions.len(), 2);

        state.remove_session("http://192.168.1.51:8096", "u-shared");
        assert_eq!(
            state.active_server_id.as_deref(),
            Some("http://192.168.1.51:8096")
        );
        assert_eq!(state.active_user_id, None);
        assert!(state.active_session().is_none());
    }

    #[test]
    fn media_item_direct_serde_and_helpers_handle_edge_cases() {
        let raw = r#"{
            "Id": "ep-42",
            "Name": "First Flight",
            "Type": "Episode",
            "CriticRating": 92.6,
            "Studios": [{"Name": "Bones", "Id": "st-1"}, "Sunrise"],
            "ImageTags": {"Primary": "ep-p", "Banner": "ep-ban"},
            "ImageBlurHashes": {"Primary": {"ep-p": "LHASH1"}},
            "ParentIndexNumber": 1,
            "IndexNumber": 4,
            "RunTimeTicks": 14400000000,
            "BackdropImageTags": [""],
            "ParentBackdropItemId": "series-1",
            "ParentBackdropImageTags": ["", "bg-tag-99"],
            "UserData": {
                "PlaybackPositionTicks": 3600000000,
                "Played": false
            }
        }"#;
        let mut item: MediaItem = serde_json::from_str(raw).unwrap();

        assert_eq!(item.critic_rating, Some(93));
        assert_eq!(
            item.studios,
            vec!["Bones".to_string(), "Sunrise".to_string()]
        );
        assert_eq!(item.primary_image_tag.as_deref(), Some("ep-p"));
        assert_eq!(item.banner_image_tag.as_deref(), Some("ep-ban"));
        assert_eq!(item.primary_blurhash.as_deref(), Some("LHASH1"));
        assert_eq!(item.episode_code().as_deref(), Some("S1:E4"));
        assert_eq!(item.formatted_runtime().as_deref(), Some("24m"));
        assert!(item.is_resumable());
        assert!((item.progress_ratio() - 0.25).abs() < 1e-5);
        assert_eq!(item.best_backdrop_source(), Some(("series-1", "bg-tag-99")));

        item.user_data.played = true;
        assert_eq!(item.progress_ratio(), 0.0);

        item.user_data.played = false;
        item.user_data.played_percentage = Some(f32::NAN);
        assert!(item.progress_ratio().is_finite());

        let track = MediaItem {
            kind: MediaItemKind::Audio,
            parent_index_number: Some(1),
            index_number: Some(4),
            run_time_ticks: Some(0),
            ..Default::default()
        };
        assert_eq!(track.episode_code(), None);
        assert_eq!(track.formatted_runtime(), None);

        let query = LibraryQuery {
            include_item_types: vec![MediaItemKind::Movie, MediaItemKind::Unknown],
            ..Default::default()
        };
        assert_eq!(query.include_item_types_csv().as_deref(), Some("Movie"));
        assert_eq!(MediaItemKind::Unknown.as_jellyfin_str(), None);
    }

    #[test]
    fn subtitle_track_respects_signed_delay_advance_and_long_overlapping_banners() {
        let track = SubtitleTrackData::new(
            2,
            Some("eng".to_string()),
            "srt",
            vec![
                SubtitleCue {
                    index: 0,
                    start_ms: 0,
                    end_ms: 700_000,
                    text: "Persistent top banner".to_string(),
                },
                SubtitleCue {
                    index: 1,
                    start_ms: 1_000,
                    end_ms: 3_000,
                    text: "Line one".to_string(),
                },
                SubtitleCue {
                    index: 2,
                    start_ms: 10_000,
                    end_ms: 12_000,
                    text: "Early dialogue".to_string(),
                },
            ],
        );

        assert!(track.active_cues_at(200, 500).is_empty());

        let advanced = track.active_cues_at(800, -300);
        assert_eq!(advanced.len(), 2);
        assert_eq!(advanced[1].index, 1);

        let late = track.active_cues_at(650_000, 0);
        assert_eq!(late.len(), 1);
        assert_eq!(late[0].index, 0);
    }

    #[test]
    fn playback_plan_audio_ordinals_segment_priority_and_pascal_case_progress() {
        let preview = MediaSegment {
            id: "seg-prev".to_string(),
            item_id: "ep-1".to_string(),
            kind: MediaSegmentType::Preview,
            start_ms: 10_000,
            end_ms: 110_000,
        };
        let intro: MediaSegment = serde_json::from_str(
            r#"{"Id":"seg-1","ItemId":"ep-1","Type":"Intro","StartTicks":150000000,"EndTicks":1050000000}"#,
        )
        .unwrap();

        let mut plan = PlaybackPlan {
            item_id: "ep-1".to_string(),
            item_title: "Pilot".to_string(),
            media_source_id: "ms-1".to_string(),
            play_session_id: "ps-1".to_string(),
            stream_url: "https://media.example.com/Videos/ep-1/master.m3u8".to_string(),
            play_method: PlayMethod::Transcode,
            transport: MediaTransportProtocol::Fmp4Hls,
            max_bitrate_bps: DEFAULT_TV_MAX_BITRATE_BPS,
            audio_tracks: vec![
                MediaStream {
                    index: 1,
                    ..Default::default()
                },
                MediaStream {
                    index: 3,
                    ..Default::default()
                },
            ],
            subtitle_delivery: SubtitleDelivery::ServerBurnIn {
                stream_index: 2,
                format: "ass".to_string(),
            },
            segments: vec![preview, intro],
            ..Default::default()
        };

        assert!(plan.requires_active_encoding_cleanup());
        assert!(plan.requires_renegotiation_for_audio_switch());
        assert_eq!(plan.player_audio_track_ordinal(3), Some(0));

        plan.play_method = PlayMethod::DirectPlay;
        assert!(!plan.requires_renegotiation_for_audio_switch());
        assert_eq!(plan.player_audio_track_ordinal(1), Some(0));
        assert_eq!(plan.player_audio_track_ordinal(3), Some(1));
        assert_eq!(plan.player_audio_track_ordinal(99), None);

        let active = plan.active_segment_at(30_000).unwrap();
        assert_eq!(active.kind, MediaSegmentType::Intro);
        assert_eq!(active.end_ms, 105_000);

        let report = PlaybackProgressReport {
            item_id: "ep-1".to_string(),
            event_name: PlaybackReportEvent::StateChange,
            failed: true,
            ..Default::default()
        };
        let json = serde_json::to_string(&report).unwrap();
        assert!(json.contains("\"ItemId\":\"ep-1\""));
        assert!(json.contains("\"EventName\":\"StateChange\""));
        assert!(json.contains("\"Failed\":true"));
    }

    #[test]
    fn debug_redacts_secrets_and_bitmap_validates_compactly() {
        let session = AuthSession {
            username: "alice".to_string(),
            access_token: "super-secret-token".to_string(),
            ..Default::default()
        };
        let action = AppAction::AuthenticateByName {
            server_url: "https://jellyfin.example.com".to_string(),
            username: "alice".to_string(),
            password: "cleartext-password".to_string(),
            remember_me: true,
        };
        let qc = QuickConnectResult {
            secret: "qc-secret-999".to_string(),
            code: "123456".to_string(),
            authenticated: false,
            date_added: None,
        };
        let stage = QuickConnectStage::WaitingForApproval {
            code: "123456".to_string(),
            secret: "qc-secret-999".to_string(),
            poll_interval_ms: 3000,
        };

        assert!(!format!("{session:?}").contains("super-secret-token"));
        assert!(format!("{session:?}").contains("[REDACTED]"));
        assert!(!format!("{action:?}").contains("cleartext-password"));
        assert!(!format!("{qc:?}").contains("qc-secret-999"));
        assert!(!format!("{stage:?}").contains("qc-secret-999"));

        let bmp = DecodedImageBitmap {
            cache_key: "k1".to_string(),
            width: 4,
            height: 4,
            format: DecodedImageFormat::Rgba8,
            pixels: vec![0xAA; 64],
        };
        assert!(bmp.is_valid());
        let bmp_dbg = format!("{bmp:?}");
        assert!(bmp_dbg.contains("pixels_len: 64"));
        assert!(!bmp_dbg.contains("170, 170"));
    }

    #[test]
    fn models_cross_thread_types_are_send_and_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<AppAction>();
        assert_send_sync::<CoreEvent>();
        assert_send_sync::<DecodedImageBitmap>();
        assert_send_sync::<AuthSession>();
        assert_send_sync::<SavedAccountsState>();
        assert_send_sync::<MediaItem>();
        assert_send_sync::<PlaybackPlan>();
        assert_send_sync::<PlaybackProgressReport>();
        assert_send_sync::<UserSettings>();
    }

    #[test]
    fn detail_metadata_chapter_image_and_version_helpers_work() {
        let raw = r#"{
            "Id": "ser-10",
            "Name": "Iron Fortress",
            "OriginalTitle": "Koutetsujou",
            "Type": "Series",
            "ProductionYear": 2015,
            "EndDate": "2016-06-30T00:00:00.0000000Z",
            "Status": "Ended",
            "AirDays": ["Thursday"],
            "AirTime": "24:55",
            "Tags": ["Steampunk", "Trains"],
            "ProductionLocations": ["Japan"],
            "LocalTrailerCount": 1,
            "SpecialFeatureCount": 2,
            "People": [
                {"Id": "p1", "Name": "Ichiro Okouchi", "Type": "Writer"},
                {"Id": "p2", "Name": "Tetsuro Araki", "Type": "Director"}
            ],
            "Chapters": [
                {"Name": "Cold Open", "StartPositionTicks": 0, "ImageTag": "ch0"},
                {"Name": "Opening", "StartPositionTicks": 950000000, "ImageTag": "ch1"}
            ],
            "MediaSources": [
                {
                    "Id": "ms-bd",
                    "Name": "BluRay",
                    "Container": "matroska,webm",
                    "MediaStreams": [
                        {"Index": 0, "Type": "Video", "Codec": "hevc", "Width": 3840, "Height": 2160, "VideoRangeType": "HDR10"}
                    ]
                }
            ]
        }"#;
        let item: MediaItem = serde_json::from_str(raw).unwrap();
        assert_eq!(item.year_range_label().as_deref(), Some("2015 - 2016"));
        assert_eq!(item.air_schedule_label().as_deref(), Some("Thursday 24:55"));
        assert_eq!(item.tags, vec!["Steampunk", "Trains"]);
        assert_eq!(item.production_locations, vec!["Japan"]);
        assert_eq!(item.local_trailer_count, Some(1));
        assert_eq!(item.special_feature_count, Some(2));
        assert_eq!(item.writers().len(), 1);
        assert_eq!(item.directors().len(), 1);
        assert!(item.is_playable_container());
        assert_eq!(
            item.media_sources[0].display_label(),
            "BluRay - 4K - HDR10 - HEVC - MKV"
        );
        assert_eq!(item.chapters[1].image_type(), ImageType::Chapter(1));
        assert_eq!(ImageType::Chapter(1).as_path_segment(), "Chapter");
        assert_eq!(ImageType::Chapter(1).chapter_index(), Some(1));
        assert_eq!(item.chapters[1].formatted_timestamp(), "01:35");

        let boxset = MediaItem {
            id: "bx-1".to_string(),
            name: "Movie Trilogy".to_string(),
            kind: MediaItemKind::BoxSet,
            child_count: Some(3),
            ..Default::default()
        };
        assert!(boxset.is_browsable_container());
        let view = boxset.to_library_view();
        assert_eq!(view.id, "bx-1");
        assert_eq!(view.child_count, Some(3));
    }
}
