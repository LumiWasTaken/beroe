#![forbid(unsafe_code)]

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::thread;

use beroe_core::{auth, discovery, http, store};
use beroe_models::{BurnSubtitlesMode, QuickConnectStage};

fn read_request_headers(stream: &TcpStream) -> (String, Vec<String>) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut req_line = String::new();
    reader.read_line(&mut req_line).unwrap();
    let mut headers = Vec::new();
    loop {
        let mut line = String::new();
        let n = reader.read_line(&mut line).unwrap();
        if n == 0 || line == "\r\n" {
            break;
        }
        headers.push(line);
    }
    (req_line, headers)
}

#[test]
fn end_to_end_discovery_verify_quickconnect_and_atomic_store() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();

    let server_handle = thread::spawn(move || {
        for (expected_req, body) in [
            (
                "GET /jellyfin/System/Info/Public ",
                r#"{"Id":"srv-e2e-1","ServerName":"Subpath Media","Version":"10.9.11","StartupWizardCompleted":true}"#,
            ),
            ("GET /jellyfin/QuickConnect/Enabled ", "false"),
        ] {
            let (mut stream, _) = listener.accept().unwrap();
            let (req_line, _) = read_request_headers(&stream);
            assert!(
                req_line.starts_with(expected_req),
                "unexpected request: {req_line}"
            );
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            stream.write_all(resp.as_bytes()).unwrap();
        }
    });

    let temp_cfg =
        std::env::temp_dir().join(format!("beroe-e2e-cfg-{}", store::generate_device_id()));
    let config_store = store::ConfigStore::new(&temp_cfg);
    let device_id = config_store.device_id().unwrap();
    let identity = http::ClientIdentity::new("Integration TV", device_id);

    let (endpoint, _info) = discovery::connect_and_verify_server(
        &format!("http://{addr}/jellyfin/web/index.html"),
        &identity,
        Some("srv-e2e-1"),
    )
    .unwrap();
    assert_eq!(endpoint.base_url, format!("http://{addr}/jellyfin"));

    config_store.upsert_server(endpoint.clone()).unwrap();

    let client = http::JellyfinHttpClient::new(&endpoint.base_url, identity).unwrap();
    let mut qc = auth::QuickConnectStateMachine::new().with_server_name(&endpoint.name);
    assert_eq!(qc.start(&client).unwrap(), QuickConnectStage::Disabled);

    let settings = config_store
        .update_settings(|s| {
            s.burn_subtitles = BurnSubtitlesMode::AllComplexFormats;
            s.max_bitrate_bps = 60_000_000;
            s.prefer_fmp4_hls = true;
            s.enable_backdrops = false;
        })
        .unwrap();
    assert_eq!(settings.max_bitrate_bps, 60_000_000);
    assert!(!settings.enable_backdrops);

    server_handle.join().unwrap();
    let _ = fs::remove_dir_all(&temp_cfg);
}

#[test]
fn offline_logout_clears_store_and_ram_cache_before_propagating_network_error() {
    let temp_cfg =
        std::env::temp_dir().join(format!("beroe-logout-cfg-{}", store::generate_device_id()));
    let config_store = store::ConfigStore::new(&temp_cfg);
    let identity = http::ClientIdentity::new("Integration TV", "dev-logout-1");

    let closed_addr = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();

    let session = beroe_models::AuthSession {
        server_id: "srv-offline-1".to_string(),
        server_url: format!("http://{closed_addr}"),
        server_name: "Offline Box".to_string(),
        user_id: "usr-offline-1".to_string(),
        username: "alice".to_string(),
        access_token: "secret-offline-token".to_string(),
        device_id: "dev-persisted-77".to_string(),
        primary_image_tag: None,
        last_used_unix_ms: None,
    };
    config_store.save_session(session.clone()).unwrap();

    let client = beroe_core::JellyfinClient::from_session(session, identity)
        .unwrap()
        .with_store(config_store.clone());

    client
        .cache()
        .insert_rgba8("private-poster", 2, 2, vec![255; 16])
        .unwrap();
    assert_eq!(client.cache().len(), 1);

    assert!(client.logout().is_err());
    assert!(!client.is_authenticated());
    assert!(client.cache().is_empty());
    assert!(config_store.load_accounts().unwrap().sessions.is_empty());

    let _ = fs::remove_dir_all(&temp_cfg);
}

#[test]
fn cross_origin_requests_omit_auth_header_and_subtitle_fetch_caps_bytes() {
    let origin_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin_addr = origin_listener.local_addr().unwrap();

    let cdn_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let cdn_addr = cdn_listener.local_addr().unwrap();

    let cdn_handle = thread::spawn(move || {
        let (mut stream, _) = cdn_listener.accept().unwrap();
        let (req_line, headers) = read_request_headers(&stream);
        assert!(
            !req_line.to_ascii_lowercase().contains("api_key"),
            "cross-origin URL leaked api_key: {req_line}"
        );
        for line in headers {
            assert!(
                !line.to_ascii_lowercase().starts_with("authorization:"),
                "cross-origin request leaked Authorization header: {line}"
            );
        }
        let vtt = "WEBVTT\n\n00:01.000 --> 00:03.000\nExternal CDN Subtitle\n";
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/vtt\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            vtt.len(),
            vtt
        );
        stream.write_all(resp.as_bytes()).unwrap();
    });

    let origin_handle = thread::spawn(move || {
        let (mut stream, _) = origin_listener.accept().unwrap();
        let _ = read_request_headers(&stream);
        let oversized_len = beroe_core::DEFAULT_MAX_SUBTITLE_BYTES + 64;
        let hdr = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {oversized_len}\r\nConnection: close\r\n\r\n"
        );
        let _ = stream.write_all(hdr.as_bytes());
        let chunk = [b'x'; 8192];
        let mut remaining = oversized_len;
        while remaining > 0 {
            let step = remaining.min(chunk.len());
            if stream.write_all(&chunk[..step]).is_err() {
                break;
            }
            remaining -= step;
        }
    });

    let client = http::JellyfinHttpClient::new(
        format!("http://{origin_addr}"),
        http::ClientIdentity::new("Integration TV", "dev-sec-1"),
    )
    .unwrap()
    .with_access_token("super-secret-token");

    let cdn_url = format!("http://{cdn_addr}/subs/ep [01].vtt");
    let cues = beroe_core::fetch_subtitle_cues(&client, &cdn_url, None).unwrap();
    assert_eq!(cues.len(), 1);
    assert_eq!(cues.cues()[0].text, "External CDN Subtitle");

    let too_large = beroe_core::fetch_subtitle_cues(&client, "/Subtitles/oversized.srt", None);
    assert!(matches!(
        too_large,
        Err(beroe_core::SubtitleError::PayloadTooLarge { .. })
    ));

    let img_params = beroe_core::ImageUrlParams::card_preset(Some("  "))
        .with_image_index(3)
        .with_quality(200);
    let art_req = beroe_core::artwork_request_from_params(
        "item [42]",
        beroe_models::ImageType::Backdrop,
        &img_params,
    )
    .with_server_scope("srv-scope-1");
    assert_eq!(art_req.image_index, Some(3));
    assert_eq!(art_req.tag, None);
    assert_eq!(art_req.quality, 100);
    assert_eq!(
        art_req.endpoint_path(),
        Ok("/Items/item%20%5B42%5D/Images/Backdrop/3".to_string())
    );
    assert!(art_req.canonical_cache_key().starts_with("srv-scope-1|"));

    cdn_handle.join().unwrap();
    origin_handle.join().unwrap();
}
