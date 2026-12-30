#![forbid(unsafe_code)]

use std::error::Error;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::thread;

use beroe_backend::{AudioCapabilities, CodecCapabilities};
use beroe_core::{
    artwork_request_from_params, build_device_profile, build_progress_report, AuthSession,
    BurnSubtitlesMode, ClientIdentity, ImageFormat, ImageType, ImageUrlParams, ItemFilter,
    JellyfinClient, LibraryQuery, MediaItemKind, MediaSegmentType, MediaTransportProtocol,
    PlayMethod, PlaybackReportEvent, PlaybackRequest, SortField, SortOrder, SubtitleDelivery,
    SubtitleSelectionMode, UserSettings, DEFAULT_DESKTOP_MAX_BITRATE_BPS,
    DEFAULT_TV_MAX_BITRATE_BPS,
};
use serde_json::Value;

type TestResult = Result<(), Box<dyn Error>>;

struct CapturedHttpRequest {
    request_line: String,
    headers: Vec<String>,
    body: String,
}

fn accept_exchange(
    listener: &TcpListener,
    status: &str,
    content_type: &str,
    reply: &str,
) -> Result<CapturedHttpRequest, String> {
    let (mut stream, _) = listener.accept().map_err(|e| e.to_string())?;
    let mut reader = BufReader::new(stream.try_clone().map_err(|e| e.to_string())?);
    let mut request_line = String::new();
    reader
        .read_line(&mut request_line)
        .map_err(|e| e.to_string())?;

    let mut headers = Vec::new();
    let mut content_length = 0usize;
    loop {
        let mut line = String::new();
        let n = reader.read_line(&mut line).map_err(|e| e.to_string())?;
        if n == 0 || line == "\r\n" {
            break;
        }
        if let Some((name, val)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                content_length = val.trim().parse::<usize>().unwrap_or(0);
            }
        }
        headers.push(line.trim_end().to_string());
    }

    let mut body_bytes = vec![0u8; content_length];
    if content_length > 0 {
        reader
            .read_exact(&mut body_bytes)
            .map_err(|e| e.to_string())?;
    }

    let payload = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
        reply.len()
    );
    stream
        .write_all(payload.as_bytes())
        .and_then(|_| stream.flush())
        .map_err(|e| e.to_string())?;

    Ok(CapturedHttpRequest {
        request_line: request_line.trim_end().to_string(),
        headers,
        body: String::from_utf8_lossy(&body_bytes).into_owned(),
    })
}

fn accept_json(listener: &TcpListener, reply: &str) -> Result<CapturedHttpRequest, String> {
    accept_exchange(listener, "200 OK", "application/json", reply)
}

fn test_client(
    server_url: String,
    user_id: &str,
    token: &str,
    device_id: &str,
) -> Result<JellyfinClient, Box<dyn Error>> {
    let session = AuthSession {
        server_id: "srv-test".to_string(),
        server_url,
        server_name: "Test Server".to_string(),
        user_id: user_id.to_string(),
        username: "tester".to_string(),
        access_token: token.to_string(),
        device_id: device_id.to_string(),
        primary_image_tag: None,
        last_used_unix_ms: None,
    };
    Ok(JellyfinClient::from_session(
        session,
        ClientIdentity::new("Smart TV", device_id),
    )?)
}

#[test]
fn device_profile_enforces_ass_burn_in_and_srt_external_rules() -> TestResult {
    let tv_codecs = CodecCapabilities::webos_tv();
    let earc_audio = AudioCapabilities::webos_earc_passthrough();
    let tv_settings = UserSettings::default_tv();

    let tv_profile = build_device_profile(&tv_codecs, &earc_audio, &tv_settings);
    assert_eq!(tv_profile.max_streaming_bitrate, DEFAULT_TV_MAX_BITRATE_BPS);
    assert_eq!(tv_profile.transcoding_profiles[0].container, "mp4");
    assert_eq!(tv_profile.transcoding_profiles[0].protocol, "hls");
    assert_eq!(tv_profile.transcoding_profiles[0].max_audio_channels, "8");

    let subtitle_method = |fmt: &str| -> Option<&str> {
        tv_profile
            .subtitle_profiles
            .iter()
            .find(|p| p.format == fmt)
            .map(|p| p.method.as_str())
    };
    for plain in ["srt", "subrip", "vtt", "webvtt"] {
        assert_eq!(subtitle_method(plain), Some("External"));
    }
    for complex in ["ass", "ssa", "pgssub", "dvdsub", "dvbsub"] {
        assert_eq!(subtitle_method(complex), Some("Encode"));
    }

    let mut auto_tv_settings = tv_settings.clone();
    auto_tv_settings.burn_subtitles = BurnSubtitlesMode::Auto;
    let auto_tv_profile = build_device_profile(&tv_codecs, &earc_audio, &auto_tv_settings);
    assert_eq!(
        auto_tv_profile
            .subtitle_profiles
            .iter()
            .find(|p| p.format == "ass")
            .map(|p| p.method.as_str()),
        Some("Encode")
    );
    assert_eq!(
        auto_tv_profile
            .subtitle_profiles
            .iter()
            .find(|p| p.format == "srt")
            .map(|p| p.method.as_str()),
        Some("External")
    );

    let mut always_burn = tv_settings.clone();
    always_burn.burn_subtitles = BurnSubtitlesMode::Always;
    let always_profile = build_device_profile(&tv_codecs, &earc_audio, &always_burn);
    assert!(always_profile
        .subtitle_profiles
        .iter()
        .all(|p| p.method == "Encode"));

    let speaker_profile = build_device_profile(
        &tv_codecs,
        &AudioCapabilities::webos_tv_speaker(),
        &tv_settings,
    );
    assert_eq!(
        speaker_profile.transcoding_profiles[0].max_audio_channels,
        "2"
    );

    let desktop_profile = build_device_profile(
        &CodecCapabilities::desktop_mpv(),
        &AudioCapabilities::desktop_default(),
        &UserSettings::default_desktop(),
    );
    assert_eq!(
        desktop_profile.max_streaming_bitrate,
        DEFAULT_DESKTOP_MAX_BITRATE_BPS
    );
    let desktop_ass: Vec<&str> = desktop_profile
        .subtitle_profiles
        .iter()
        .filter(|p| p.format == "ass")
        .map(|p| p.method.as_str())
        .collect();
    assert_eq!(desktop_ass, vec!["Embed", "External"]);
    let desktop_srt: Vec<&str> = desktop_profile
        .subtitle_profiles
        .iter()
        .filter(|p| p.format == "srt")
        .map(|p| p.method.as_str())
        .collect();
    assert_eq!(desktop_srt, vec!["External"]);

    Ok(())
}

#[test]
fn playback_info_direct_play_srt_external_cues_and_media_segments_200() -> TestResult {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let addr = listener.local_addr()?;

    let server = thread::spawn(move || -> Result<(), String> {
        let req1 = accept_json(
            &listener,
            r#"{"PlaySessionId":"ps-direct-101","MediaSources":[{"Id":"ms-101","Name":"Solaris 4K","Container":"matroska,webm","RunTimeTicks":72000000000,"SupportsDirectPlay":true,"SupportsDirectStream":true,"SupportsTranscoding":true,"DefaultAudioStreamIndex":1,"DefaultSubtitleStreamIndex":2,"RequiredHttpHeaders":{"X-Custom-Edge":"edge-ok"},"MediaStreams":[{"Index":0,"Type":"Video","Codec":"hevc","Width":3840,"Height":2160,"VideoRangeType":"DOVIWithHDR10"},{"Index":1,"Type":"Audio","Codec":"eac3","Language":"eng","Channels":6,"IsDefault":true},{"Index":2,"Type":"Subtitle","Codec":"subrip","Language":"eng","IsDefault":true,"SupportsExternalStream":true}]}]}"#,
        )?;
        if !req1
            .request_line
            .starts_with("POST /jellyfin/Items/movie-101/PlaybackInfo?UserId=usr-9 ")
        {
            return Err(format!(
                "unexpected PlaybackInfo line: {}",
                req1.request_line
            ));
        }
        let has_auth = req1.headers.iter().any(|h| {
            h.to_ascii_lowercase().starts_with("authorization:")
                && h.contains("MediaBrowser ")
                && h.contains("Token=\"tok-live-1\"")
        });
        if !has_auth {
            return Err("missing MediaBrowser Authorization header".to_string());
        }
        let posted: Value = serde_json::from_str(&req1.body).map_err(|e| e.to_string())?;
        let sub_profiles = posted["DeviceProfile"]["SubtitleProfiles"]
            .as_array()
            .ok_or_else(|| "missing SubtitleProfiles array".to_string())?;
        let srt_ok = sub_profiles
            .iter()
            .any(|p| p["Format"] == "srt" && p["Method"] == "External");
        let ass_ok = sub_profiles
            .iter()
            .any(|p| p["Format"] == "ass" && p["Method"] == "Encode");
        if !srt_ok || !ass_ok {
            return Err(format!("unexpected SubtitleProfiles: {sub_profiles:?}"));
        }

        let req2 = accept_json(
            &listener,
            r#"{"Items":[{"Id":"seg-outro","ItemId":"movie-101","Type":"Outro","StartTicks":69000000000,"EndTicks":71500000000},{"Id":"seg-intro","ItemId":"movie-101","Type":"Intro","StartTicks":120000000,"EndTicks":850000000}],"TotalRecordCount":2}"#,
        )?;
        if !req2
            .request_line
            .starts_with("GET /jellyfin/MediaSegments/movie-101?includeSegmentTypes=")
        {
            return Err(format!(
                "unexpected MediaSegments line: {}",
                req2.request_line
            ));
        }

        let req3 = accept_exchange(
            &listener,
            "200 OK",
            "text/plain; charset=utf-8",
            "1\r\n00:00:01,500 --> 00:00:04,200\r\n<i>First</i> line\r\n{\\an8}Second &amp; clean\r\n",
        )?;
        if !req3
            .request_line
            .starts_with("GET /jellyfin/Videos/movie-101/ms-101/Subtitles/2/Stream.srt")
        {
            return Err(format!("unexpected subtitle line: {}", req3.request_line));
        }

        Ok(())
    });

    let client = test_client(
        format!("http://{addr}/jellyfin"),
        "usr-9",
        "tok-live-1",
        "dev-tv-77",
    )?;

    let (plan, ext_subs) = client.prepare_playback(
        &PlaybackRequest::new("movie-101").with_start_position_ms(5_000),
        &CodecCapabilities::webos_tv(),
        &AudioCapabilities::webos_earc_passthrough(),
        &UserSettings::default_tv(),
    )?;

    assert_eq!(plan.play_method, PlayMethod::DirectPlay);
    assert_eq!(plan.transport, MediaTransportProtocol::HttpProgressive);
    assert_eq!(plan.container.as_deref(), Some("mkv"));
    assert_eq!(plan.video_codec.as_deref(), Some("hevc"));
    assert_eq!(plan.video_range_type.as_deref(), Some("DOVIWithHDR10"));
    assert_eq!(plan.start_position_ms, 5_000);
    assert_eq!(plan.duration_ms, Some(7_200_000));
    assert!(!plan.requires_active_encoding_cleanup());
    assert!(plan.stream_url.starts_with(&format!(
        "http://{addr}/jellyfin/Videos/movie-101/stream.mkv?Static=true"
    )));
    assert_eq!(
        plan.http_headers.get("X-Custom-Edge").map(String::as_str),
        Some("edge-ok")
    );
    assert!(plan.http_headers.contains_key("Authorization"));

    assert_eq!(plan.segments.len(), 2);
    assert_eq!(plan.segments[0].kind, MediaSegmentType::Intro);
    assert_eq!(plan.segments[0].start_ms, 12_000);
    assert_eq!(plan.segments[0].end_ms, 85_000);
    assert_eq!(plan.segments[1].kind, MediaSegmentType::Outro);
    assert_eq!(plan.segments[1].start_ms, 6_900_000);
    let active_seg = plan
        .active_segment_at(20_000)
        .ok_or("expected active intro segment at 20s")?;
    assert_eq!(active_seg.kind.skip_button_label(), "Skip Intro");

    match &plan.subtitle_delivery {
        SubtitleDelivery::ExternalText {
            stream_index,
            format,
            url,
        } => {
            assert_eq!(*stream_index, 2);
            assert_eq!(format, "srt");
            assert!(url.contains("/jellyfin/Videos/movie-101/ms-101/Subtitles/2/Stream.srt"));
        }
        other => return Err(format!("expected ExternalText delivery, got {other:?}").into()),
    }
    let track = ext_subs.ok_or("expected pre-fetched SubtitleTrackData")?;
    assert_eq!(track.stream_index, 2);
    assert_eq!(track.language.as_deref(), Some("eng"));
    assert_eq!(track.cues.len(), 1);
    assert_eq!(track.cues[0].text, "First line\nSecond & clean");

    server.join().map_err(|_| "mock HTTP thread panicked")??;
    Ok(())
}

#[test]
fn playback_info_renegotiates_ass_burn_in_handles_segments_404_and_stops_encodings() -> TestResult {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let addr = listener.local_addr()?;

    let server = thread::spawn(move || -> Result<(), String> {
        let req1 = accept_json(
            &listener,
            r#"{"PlaySessionId":"ps-initial","MediaSources":[{"Id":"ms-anime-1","Name":"Episode 01","Container":"mkv","SupportsDirectPlay":true,"SupportsDirectStream":true,"SupportsTranscoding":true,"DefaultAudioStreamIndex":1,"DefaultSubtitleStreamIndex":2,"MediaStreams":[{"Index":0,"Type":"Video","Codec":"hevc","Width":1920,"Height":1080},{"Index":1,"Type":"Audio","Codec":"aac","Language":"jpn","IsDefault":true},{"Index":2,"Type":"Subtitle","Codec":"ass","Language":"eng","IsDefault":true}]}]}"#,
        )?;
        let body1: Value = serde_json::from_str(&req1.body).map_err(|e| e.to_string())?;
        if body1["EnableDirectPlay"].as_bool() != Some(true) {
            return Err("expected EnableDirectPlay=true on initial probe".to_string());
        }

        let req2 = accept_json(
            &listener,
            r#"{"PlaySessionId":"ps-burn-77","MediaSources":[{"Id":"ms-anime-1","Name":"Episode 01","Container":"mkv","SupportsDirectPlay":false,"SupportsDirectStream":false,"SupportsTranscoding":true,"TranscodingUrl":"/Videos/ep-anime-1/master.m3u8?MediaSourceId=ms-anime-1&PlaySessionId=ps-burn-77&TranscodeReasons=SubtitleCodecNotSupported","TranscodingSubProtocol":"hls","TranscodingContainer":"mp4","DefaultAudioStreamIndex":1,"DefaultSubtitleStreamIndex":2,"MediaStreams":[{"Index":0,"Type":"Video","Codec":"hevc","Width":1920,"Height":1080},{"Index":1,"Type":"Audio","Codec":"aac","Language":"jpn","IsDefault":true},{"Index":2,"Type":"Subtitle","Codec":"ass","Language":"eng","IsDefault":true}]}]}"#,
        )?;
        let body2: Value = serde_json::from_str(&req2.body).map_err(|e| e.to_string())?;
        if body2["EnableDirectPlay"].as_bool() != Some(false)
            || body2["EnableDirectStream"].as_bool() != Some(false)
            || body2["SubtitleStreamIndex"].as_i64() != Some(2)
        {
            return Err(format!(
                "expected forced burn-in renegotiation, got {body2}"
            ));
        }

        let _ = accept_exchange(
            &listener,
            "404 Not Found",
            "application/json",
            r#"{"Message":"MediaSegments endpoint not found"}"#,
        )?;

        let req4 = accept_exchange(&listener, "204 No Content", "text/plain", "")?;
        if !req4
            .request_line
            .starts_with("POST /Sessions/Playing/Stopped ")
        {
            return Err(format!(
                "expected /Sessions/Playing/Stopped, got {}",
                req4.request_line
            ));
        }

        let req5 = accept_exchange(&listener, "204 No Content", "text/plain", "")?;
        if !req5.request_line.starts_with(
            "DELETE /Videos/ActiveEncodings?deviceId=dev-tv-burn&playSessionId=ps-burn-77 ",
        ) {
            return Err(format!(
                "expected ActiveEncodings cleanup, got {}",
                req5.request_line
            ));
        }

        Ok(())
    });

    let client = test_client(
        format!("http://{addr}"),
        "usr-anime",
        "tok-burn",
        "dev-tv-burn",
    )?;

    let (plan, ext_subs) = client.prepare_playback(
        &PlaybackRequest::new("ep-anime-1"),
        &CodecCapabilities::webos_tv(),
        &AudioCapabilities::webos_earc_passthrough(),
        &UserSettings::default_tv(),
    )?;

    assert!(ext_subs.is_none());
    assert_eq!(plan.play_method, PlayMethod::Transcode);
    assert_eq!(plan.transport, MediaTransportProtocol::Fmp4Hls);
    assert_eq!(plan.container.as_deref(), Some("mp4"));
    assert_eq!(
        plan.subtitle_delivery,
        SubtitleDelivery::ServerBurnIn {
            stream_index: 2,
            format: "ass".to_string(),
        }
    );
    assert_eq!(
        plan.transcode_reasons,
        vec!["SubtitleCodecNotSupported".to_string()]
    );
    assert!(plan.segments.is_empty());
    assert!(plan.requires_active_encoding_cleanup());

    client.stop_playback_session(&plan, 90_000)?;

    server.join().map_err(|_| "mock HTTP thread panicked")??;
    Ok(())
}

#[test]
fn catalog_deserialization_normalizes_jellyfin_wire_json_via_facade() -> TestResult {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let addr = listener.local_addr()?;

    let server = thread::spawn(move || -> Result<(), String> {
        let req1 = accept_json(
            &listener,
            r#"{"Items":[{"Id":"mov-2049","Name":"2049 Odyssey","Type":"Movie","ProductionYear":2024,"CommunityRating":8.7,"CriticRating":94.6,"OfficialRating":"PG-13","RunTimeTicks":90000000000,"DefaultSubtitleStreamIndex":-1,"Overview":null,"Genres":["Sci-Fi","Adventure"],"Studios":[{"Name":"Horizon Pictures","Id":"st-9"}],"ImageTags":{"Primary":"ptag-1","Thumb":"ttag-1","Logo":"ltag-1"},"BackdropImageTags":["btag-1"],"ImageBlurHashes":{"Primary":{"ptag-1":"LEHV6nWB2yk8pyo0adR*.7kCMdnj"},"Backdrop":{"btag-1":"LGF5]+Yk^6#M@-5c,1J5@[or[Q6."}},"UserData":{"PlaybackPositionTicks":18000000000,"Played":false,"IsFavorite":true},"Chapters":[{"Name":"Prologue","StartPositionTicks":0},{"Name":"Launch","StartPositionTicks":6000000000}],"People":[{"Id":"p-10","Name":"Elena Vance","Role":"Commander","Type":"Actor","PrimaryImageTag":"pt-elena","ImageBlurHashes":{"Primary":{"pt-elena":"L02rs+WB00of"}}}]}],"TotalRecordCount":1,"StartIndex":0}"#,
        )?;
        if !req1.request_line.contains("/Users/usr-cat/Items?")
            || !req1.request_line.contains("NameLessThan=A")
            || !req1.request_line.contains("Genres=Sci-Fi%7CAdventure")
        {
            return Err(format!("unexpected library query: {}", req1.request_line));
        }

        let _ = accept_exchange(&listener, "404 Not Found", "application/json", "{}")?;
        Ok(())
    });

    let client = test_client(
        format!("http://{addr}"),
        "usr-cat",
        "tok-cat-1",
        "dev-cat-1",
    )?;

    let query = LibraryQuery {
        parent_id: Some("lib-movies".to_string()),
        include_item_types: vec![MediaItemKind::Movie],
        sort_by: SortField::SortName,
        sort_order: SortOrder::Ascending,
        filters: vec![ItemFilter::IsFavorite],
        genres: vec!["Sci-Fi".to_string(), "Adventure".to_string()],
        name_starts_with: Some("#".to_string()),
        limit: 40,
        ..LibraryQuery::default()
    };

    let page = client.library_items(&query)?;
    assert_eq!(page.total_record_count, 1);
    let item = page.items.first().ok_or("expected one movie")?;
    assert_eq!(item.id, "mov-2049");
    assert_eq!(item.critic_rating, Some(95));
    assert_eq!(item.studios, vec!["Horizon Pictures".to_string()]);
    assert_eq!(item.primary_image_tag.as_deref(), Some("ptag-1"));
    assert_eq!(item.thumb_image_tag.as_deref(), Some("ttag-1"));
    assert_eq!(item.logo_image_tag.as_deref(), Some("ltag-1"));
    assert_eq!(
        item.primary_blurhash.as_deref(),
        Some("LEHV6nWB2yk8pyo0adR*.7kCMdnj")
    );
    assert_eq!(
        item.backdrop_blurhash.as_deref(),
        Some("LGF5]+Yk^6#M@-5c,1J5@[or[Q6.")
    );
    assert!(item.user_data.is_favorite);
    assert!(item.is_resumable());
    assert_eq!(item.chapters.len(), 2);
    assert_eq!(item.chapters[1].index, 1);
    assert_eq!(item.people.len(), 1);
    assert_eq!(
        item.people[0].primary_blurhash.as_deref(),
        Some("L02rs+WB00of")
    );

    let img_params = ImageUrlParams::card_preset(item.primary_image_tag.as_deref())
        .with_format(ImageFormat::Webp);
    let art_req = artwork_request_from_params(&item.id, ImageType::Primary, &img_params);
    assert_eq!(art_req.max_width, 360);
    assert_eq!(art_req.quality, 85);
    assert_eq!(art_req.format, "webp");
    let built_url = client.item_image_url(&item.id, ImageType::Primary, &img_params)?;
    assert!(built_url
        .contains("/Items/mov-2049/Images/Primary?maxWidth=360&quality=85&format=webp&tag=ptag-1"));

    let segments = client.playback().get_media_segments(&item.id)?;
    assert!(segments.is_empty());

    server.join().map_err(|_| "mock HTTP thread panicked")??;
    Ok(())
}

#[test]
fn playback_renegotiates_hi10p_tracks_disables_default_ass_and_guards_4k60_h264() -> TestResult {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let addr = listener.local_addr()?;

    let server = thread::spawn(move || -> Result<(), String> {
        let _ = accept_json(
            &listener,
            r#"{"PlaySessionId":"ps-hi10-1","MediaSources":[{"Id":"ms-hi10","Name":null,"Container":"mkv","SupportsDirectPlay":false,"SupportsDirectStream":false,"SupportsTranscoding":true,"TranscodingUrl":"/Videos/ep-hi10/master.m3u8?AudioStreamIndex=1&TranscodeReasons=VideoBitDepthNotSupported","TranscodingSubProtocol":"hls","TranscodingContainer":"mp4","DefaultAudioStreamIndex":1,"DefaultSubtitleStreamIndex":-1,"RequiredHttpHeaders":null,"MediaStreams":[{"Index":0,"Type":"Video","Codec":"h264","Profile":"High 10","BitDepth":10,"Width":1920,"Height":1080},{"Index":1,"Type":"Audio","Codec":"aac","Language":"eng","IsDefault":true},{"Index":2,"Type":"Audio","Codec":"flac","Language":"jpn"},{"Index":3,"Type":"Subtitle","Codec":"ass","Language":"fre"},{"Index":4,"Type":"Subtitle","Codec":"ass","Language":"eng"}]}]}"#,
        )?;
        let req_a2 = accept_json(
            &listener,
            r#"{"PlaySessionId":"ps-hi10-2","MediaSources":[{"Id":"ms-hi10","Name":"Hi10 Episode","Container":"mkv","SupportsDirectPlay":false,"SupportsDirectStream":false,"SupportsTranscoding":true,"TranscodingUrl":"/Videos/ep-hi10/master.m3u8?AudioStreamIndex=2&SubtitleStreamIndex=4&SubtitleMethod=Encode&TranscodeReasons=VideoBitDepthNotSupported,SubtitleCodecNotSupported","TranscodingSubProtocol":"hls","TranscodingContainer":"mp4","DefaultAudioStreamIndex":1,"DefaultSubtitleStreamIndex":-1,"MediaStreams":[{"Index":0,"Type":"Video","Codec":"h264","Profile":"High 10","BitDepth":10,"Width":1920,"Height":1080},{"Index":1,"Type":"Audio","Codec":"aac","Language":"eng","IsDefault":true},{"Index":2,"Type":"Audio","Codec":"flac","Language":"jpn"},{"Index":3,"Type":"Subtitle","Codec":"ass","Language":"fre"},{"Index":4,"Type":"Subtitle","Codec":"ass","Language":"eng"}]}]}"#,
        )?;
        let body_a2: Value = serde_json::from_str(&req_a2.body).map_err(|e| e.to_string())?;
        if body_a2["AudioStreamIndex"].as_u64() != Some(2)
            || body_a2["SubtitleStreamIndex"].as_i64() != Some(4)
            || body_a2["EnableDirectPlay"].as_bool() != Some(false)
            || body_a2["EnableDirectStream"].as_bool() != Some(false)
        {
            return Err(format!(
                "expected Hi10P track+burn renegotiation, got {body_a2}"
            ));
        }

        let _ = accept_json(
            &listener,
            r#"{"PlaySessionId":"ps-suboff-1","MediaSources":[{"Id":"ms-suboff","Name":"No Burn Needed","Container":"mkv","SupportsDirectPlay":false,"SupportsDirectStream":false,"SupportsTranscoding":true,"TranscodingUrl":"/Videos/ep-suboff/master.m3u8?AudioStreamIndex=1&SubtitleStreamIndex=2&SubtitleMethod=Encode&TranscodeReasons=SubtitleCodecNotSupported","TranscodingSubProtocol":"hls","TranscodingContainer":"mp4","DefaultAudioStreamIndex":1,"DefaultSubtitleStreamIndex":2,"MediaStreams":[{"Index":0,"Type":"Video","Codec":"hevc","Width":1920,"Height":1080},{"Index":1,"Type":"Audio","Codec":"aac","Language":"jpn","IsDefault":true},{"Index":2,"Type":"Subtitle","Codec":"ass","Language":"eng","IsDefault":true}]}]}"#,
        )?;
        let req_b2 = accept_json(
            &listener,
            r#"{"PlaySessionId":"ps-suboff-2","MediaSources":[{"Id":"ms-suboff","Name":"No Burn Needed","Container":"mkv","SupportsDirectPlay":true,"SupportsDirectStream":true,"SupportsTranscoding":true,"DefaultAudioStreamIndex":1,"DefaultSubtitleStreamIndex":-1,"MediaStreams":[{"Index":0,"Type":"Video","Codec":"hevc","Width":1920,"Height":1080},{"Index":1,"Type":"Audio","Codec":"aac","Language":"jpn","IsDefault":true},{"Index":2,"Type":"Subtitle","Codec":"ass","Language":"eng","IsDefault":true}]}]}"#,
        )?;
        let body_b2: Value = serde_json::from_str(&req_b2.body).map_err(|e| e.to_string())?;
        if body_b2["SubtitleStreamIndex"].as_i64() != Some(-1)
            || body_b2["EnableDirectPlay"].as_bool() != Some(true)
        {
            return Err(format!(
                "expected SubtitleStreamIndex=-1 with DirectPlay enabled, got {body_b2}"
            ));
        }

        let _ = accept_json(
            &listener,
            r#"{"PlaySessionId":"ps-4k60-1","MediaSources":[{"Id":"ms-4k60","Name":"4K60 H264","Container":"mp4","SupportsDirectPlay":true,"SupportsDirectStream":true,"SupportsTranscoding":true,"DefaultAudioStreamIndex":1,"DefaultSubtitleStreamIndex":2,"MediaStreams":[{"Index":0,"Type":"Video","Codec":"h264","Width":3840,"Height":2160,"AverageFrameRate":60.0},{"Index":1,"Type":"Audio","Codec":"aac","Language":"eng","IsDefault":true},{"Index":2,"Type":"Subtitle","Codec":"subrip","Language":"eng","IsDefault":true,"SupportsExternalStream":true}]}]}"#,
        )?;
        let req_c2 = accept_json(
            &listener,
            r#"{"PlaySessionId":"ps-4k60-2","MediaSources":[{"Id":"ms-4k60","Name":"4K60 H264","Container":"mp4","SupportsDirectPlay":false,"SupportsDirectStream":false,"SupportsTranscoding":true,"TranscodingUrl":"/Videos/mov-4k60/master.m3u8?AudioStreamIndex=1&SubtitleStreamIndex=2&SubtitleMethod=Encode&TranscodeReasons=VideoFramerateNotSupported","TranscodingSubProtocol":"hls","TranscodingContainer":"mp4","DefaultAudioStreamIndex":1,"DefaultSubtitleStreamIndex":2,"MediaStreams":[{"Index":0,"Type":"Video","Codec":"h264","Width":3840,"Height":2160,"AverageFrameRate":60.0},{"Index":1,"Type":"Audio","Codec":"aac","Language":"eng","IsDefault":true},{"Index":2,"Type":"Subtitle","Codec":"subrip","Language":"eng","IsDefault":true,"SupportsExternalStream":true}]}]}"#,
        )?;
        let body_c2: Value = serde_json::from_str(&req_c2.body).map_err(|e| e.to_string())?;
        let transcode_vcodec = body_c2["DeviceProfile"]["TranscodingProfiles"][0]["VideoCodec"]
            .as_str()
            .unwrap_or("");
        if !transcode_vcodec.split(',').any(|c| c == "h264") {
            return Err(format!(
                "expected h264 preserved in TranscodingProfiles, got '{transcode_vcodec}'"
            ));
        }
        if body_c2["EnableDirectPlay"].as_bool() != Some(false)
            || body_c2["EnableDirectStream"].as_bool() != Some(false)
            || body_c2["AllowVideoStreamCopy"].as_bool() != Some(false)
        {
            return Err(format!(
                "expected 4K60 H264 transcode enforcement, got {body_c2}"
            ));
        }

        let _ = accept_exchange(&listener, "404 Not Found", "application/json", "{}")?;
        Ok(())
    });

    let client = test_client(format!("http://{addr}"), "usr-tv", "tok-tv-99", "dev-tv-99")?;
    let tv_codecs = CodecCapabilities::webos_tv();
    let earc = AudioCapabilities::webos_earc_passthrough();

    let mut hi10_settings = UserSettings::default_tv();
    hi10_settings.preferred_audio_language = Some("jpn".to_string());
    hi10_settings.preferred_subtitle_language = Some("eng".to_string());
    hi10_settings.subtitle_mode = SubtitleSelectionMode::Always;
    let plan_a = client.playback().post_playback_info(
        &PlaybackRequest::new("ep-hi10"),
        &tv_codecs,
        &earc,
        &hi10_settings,
    )?;
    assert_eq!(plan_a.play_method, PlayMethod::Transcode);
    assert_eq!(plan_a.selected_audio_stream_index, Some(2));
    assert_eq!(plan_a.selected_subtitle_stream_index, Some(4));
    assert_eq!(
        plan_a.subtitle_delivery,
        SubtitleDelivery::ServerBurnIn {
            stream_index: 4,
            format: "ass".to_string(),
        }
    );

    let mut suboff_settings = UserSettings::default_tv();
    suboff_settings.subtitle_mode = SubtitleSelectionMode::None;
    let plan_b = client.playback().post_playback_info(
        &PlaybackRequest::new("ep-suboff"),
        &tv_codecs,
        &earc,
        &suboff_settings,
    )?;
    assert_eq!(plan_b.play_method, PlayMethod::DirectPlay);
    assert_eq!(plan_b.selected_subtitle_stream_index, None);
    assert_eq!(plan_b.subtitle_delivery, SubtitleDelivery::None);

    let (plan_c, ext_c) = client.prepare_playback(
        &PlaybackRequest::new("mov-4k60"),
        &tv_codecs,
        &earc,
        &UserSettings::default_tv(),
    )?;
    assert_eq!(plan_c.play_method, PlayMethod::Transcode);
    assert!(ext_c.is_none());
    assert_eq!(
        plan_c.subtitle_delivery,
        SubtitleDelivery::ServerBurnIn {
            stream_index: 2,
            format: "subrip".to_string(),
        }
    );

    let rate_report = build_progress_report(
        &plan_c,
        5_000,
        false,
        100,
        false,
        PlaybackReportEvent::PlaybackRateChange,
    );
    assert_eq!(
        rate_report.event_name.as_jellyfin_str(),
        "PlaybackRateChange"
    );
    assert!(!rate_report.failed);

    server.join().map_err(|_| "mock HTTP thread panicked")??;
    Ok(())
}

#[test]
fn catalog_search_splits_episodes_from_series_and_rejects_dot_segments() -> TestResult {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let addr = listener.local_addr()?;

    let server = thread::spawn(move || -> Result<(), String> {
        let req1 = accept_json(
            &listener,
            r#"{"Items":[{"Id":"sr-op","Name":"Long Anime","Type":"Series"},{"Id":"mov-op","Name":"Long Anime Film","Type":"Movie"}]}"#,
        )?;
        if !req1
            .request_line
            .contains("IncludeItemTypes=Movie%2CSeries")
        {
            return Err(format!(
                "expected primary search query, got {}",
                req1.request_line
            ));
        }

        let req_box = accept_json(
            &listener,
            r#"{"Items":[{"Id":"bx-op","Name":"Long Anime Collection","Type":"BoxSet"}]}"#,
        )?;
        if !req_box.request_line.contains("IncludeItemTypes=BoxSet") {
            return Err(format!(
                "expected boxset search query, got {}",
                req_box.request_line
            ));
        }

        let ep_objs: Vec<String> = (1..=90)
            .map(|i| format!(r#"{{"Id":"ep-{i}","Name":"Episode {i}","Type":"Episode"}}"#))
            .collect();
        let ep_payload = format!(r#"{{"Items":[{}]}}"#, ep_objs.join(","));
        let req2 = accept_json(&listener, &ep_payload)?;
        if !req2.request_line.contains("IncludeItemTypes=Episode") {
            return Err(format!(
                "expected episode search query, got {}",
                req2.request_line
            ));
        }

        let req3 = accept_json(&listener, r#"{"Items":[]}"#)?;
        if !req3.request_line.starts_with("GET /Persons?") {
            return Err(format!(
                "expected /Persons search, got {}",
                req3.request_line
            ));
        }

        Ok(())
    });

    let client = test_client(
        format!("http://{addr}"),
        "usr-search",
        "tok-search-1",
        "dev-search-1",
    )?;

    assert!(client.item_detail(".").is_err());
    assert!(client.item_detail("..").is_err());

    let results = client.search("Long Anime", Some(20))?;
    assert_eq!(results.series.len(), 1);
    assert_eq!(results.movies.len(), 1);
    assert_eq!(results.collections.len(), 1);
    assert_eq!(results.episodes.len(), 20);

    server.join().map_err(|_| "mock HTTP thread panicked")??;
    Ok(())
}
