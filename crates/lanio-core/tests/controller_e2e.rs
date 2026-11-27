mod common;

use common::{mock_movie, wait_until};
use httpmock::prelude::*;
use lanio::config::{AppConfigStore, Config, ConfigSource};
use lanio::controller::{ServerController, ServerStatus};
use serde_json::json;
use std::time::Duration;
use tempfile::tempdir;
use tokio::net::TcpListener;

#[tokio::test]
async fn server_controller_supports_json_config_restart_and_in_process_shutdown() {
    let tmdb = MockServer::start();
    mock_movie(&tmdb, "Inception", 27205, "tt1375666", None);

    let temp_dir = tempdir().unwrap();
    let media_dir = temp_dir.path().join("media");
    std::fs::create_dir_all(&media_dir).unwrap();
    std::fs::write(media_dir.join("Inception.2010.mkv"), b"fake-video-bytes").unwrap();

    let json_cfg_path = temp_dir.path().join("config.json");
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();

    let cfg = Config {
        media_path: media_dir.clone(),
        extra_media_paths: Vec::new(),
        port,
        base_url: Some(format!("http://127.0.0.1:{}", port)),
        public_url: None,
        tmdb_api_key: "fake_key".to_string(),
        tmdb_base_url: tmdb.base_url(),
        tmdb_image_base_url: "https://image.tmdb.org/t/p/w500".to_string(),
        password: None,
        auth_token: None,
        poster_url: None,
        scan_cron: None,
        unmatched_catalog: false,
    };
    AppConfigStore::save_json(&json_cfg_path, &cfg).unwrap();

    let controller = ServerController::new();
    let status = controller
        .start(
            cfg,
            ConfigSource::JsonFile(json_cfg_path.clone()),
            Some(listener),
        )
        .await
        .unwrap();
    assert!(matches!(status, ServerStatus::Running { port: p, .. } if p == port));

    let client = reqwest::Client::new();
    let base = format!("http://127.0.0.1:{}", port);

    let ready = wait_until(20, Duration::from_millis(150), || async {
        if let Ok(resp) = client.get(format!("{}/api/overview", base)).send().await {
            if let Ok(ov) = resp.json::<serde_json::Value>().await {
                return ov["counts"]["movies"] == 1 && ov["config_mode"] == "json";
            }
        }
        false
    })
    .await;
    assert!(ready, "overview should report 1 movie and json config_mode");

    // Stream video and confirm active stream tracking records recent activity
    let media: serde_json::Value = client
        .get(format!("{}/api/media", base))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let stream_url = media["movies"][0]["stream_url"].as_str().unwrap().to_string();
    let video_resp = client.get(&stream_url).send().await.unwrap();
    assert_eq!(video_resp.status(), 200);
    let _ = video_resp.bytes().await.unwrap();
    assert!(controller.is_streaming_recently(30));

    // Save updated config via /api/config -> persists to config.json (not .env)
    let update_resp = client
        .put(format!("{}/api/config", base))
        .json(&json!({
            "unmatched_catalog": true
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(update_resp.status(), 200);
    let saved = AppConfigStore::load_json(&json_cfg_path).unwrap();
    assert!(saved.unmatched_catalog);

    // Trigger in-process restart via /api/server/restart and ensure server comes back up
    let restart_resp = client
        .post(format!("{}/api/server/restart", base))
        .send()
        .await
        .unwrap();
    assert_eq!(restart_resp.status(), 200);

    let restarted = wait_until(30, Duration::from_millis(150), || async {
        if let Ok(resp) = client.get(format!("{}/api/overview", base)).send().await {
            if let Ok(ov) = resp.json::<serde_json::Value>().await {
                return ov["unmatched_catalog"] == true;
            }
        }
        false
    })
    .await;
    assert!(restarted, "server should restart in-process with updated config.json");

    // Trigger in-process shutdown via /api/server/shutdown -> process stays alive, server stops
    let shutdown_resp = client
        .post(format!("{}/api/server/shutdown", base))
        .send()
        .await
        .unwrap();
    assert_eq!(shutdown_resp.status(), 200);

    let stopped = wait_until(30, Duration::from_millis(100), || async {
        matches!(controller.status(), ServerStatus::Stopped)
    })
    .await;
    assert!(stopped, "controller status should transition to Stopped without exiting process");
    assert!(client.get(format!("{}/health", base)).send().await.is_err());
}

#[tokio::test]
async fn multi_folder_files_upload_mkdir_batch_rename_move_and_guards_work() {
    let tmdb = MockServer::start();
    mock_movie(&tmdb, "Inception", 27205, "tt1375666", None);
    mock_movie(&tmdb, "Interstellar", 157336, "tt0816692", None);

    let temp_dir = tempdir().unwrap();
    let root1 = temp_dir.path().join("Movies");
    let root2 = temp_dir.path().join("ExternalDrive");
    std::fs::create_dir_all(&root1).unwrap();
    std::fs::create_dir_all(&root2).unwrap();
    std::fs::write(root1.join("Inception.2010.mkv"), b"root1-video").unwrap();
    std::fs::write(root2.join("Interstellar.2014.mkv"), b"root2-video").unwrap();

    let json_cfg_path = temp_dir.path().join("config.json");
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();

    let cfg = Config {
        media_path: root1.clone(),
        extra_media_paths: vec![root2.clone()],
        port,
        base_url: Some(format!("http://127.0.0.1:{}", port)),
        public_url: None,
        tmdb_api_key: "fake_key".to_string(),
        tmdb_base_url: tmdb.base_url(),
        tmdb_image_base_url: "https://image.tmdb.org/t/p/w500".to_string(),
        password: None,
        auth_token: None,
        poster_url: None,
        scan_cron: None,
        unmatched_catalog: true,
    };

    let controller = ServerController::new();
    controller
        .start(cfg, ConfigSource::JsonFile(json_cfg_path), Some(listener))
        .await
        .unwrap();

    let client = reqwest::Client::new();
    let base = format!("http://127.0.0.1:{}", port);

    let ready = wait_until(25, Duration::from_millis(150), || async {
        if let Ok(resp) = client.get(format!("{}/api/overview", base)).send().await {
            if let Ok(ov) = resp.json::<serde_json::Value>().await {
                return ov["counts"]["movies"] == 2 && ov["media_roots"].as_array().is_some_and(|r| r.len() == 2);
            }
        }
        false
    })
    .await;
    assert!(ready, "both media roots should be scanned and reported");

    // 1. Create folder inside root1
    let mkdir_resp = client
        .post(format!("{}/api/files/mkdir", base))
        .json(&json!({ "root_index": 0, "parent_path": "", "name": "Uploaded" }))
        .send()
        .await
        .unwrap();
    assert_eq!(mkdir_resp.status(), 200);
    assert!(root1.join("Uploaded").is_dir());

    // 2. Stream upload into root1/Uploaded
    let upload_resp = client
        .post(format!("{}/api/files/upload?root=0&dir=Uploaded&name=phone_clip.mp4", base))
        .body("hello-phone-upload")
        .send()
        .await
        .unwrap();
    assert_eq!(upload_resp.status(), 200);
    assert_eq!(
        std::fs::read_to_string(root1.join("Uploaded").join("phone_clip.mp4")).unwrap(),
        "hello-phone-upload"
    );

    // 3. Batch rename inside root1/Uploaded
    let uploaded_full = root1
        .join("Uploaded")
        .join("phone_clip.mp4")
        .canonicalize()
        .unwrap();
    let batch_resp = client
        .post(format!("{}/api/files/batch-rename", base))
        .json(&json!({
            "items": [{
                "path": uploaded_full.to_string_lossy(),
                "new_name": "renamed_clip.mp4"
            }]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(batch_resp.status(), 200);
    assert!(root1.join("Uploaded").join("renamed_clip.mp4").is_file());

    // 4. Move from root1/Uploaded to root2
    let moved_src = root1
        .join("Uploaded")
        .join("renamed_clip.mp4")
        .canonicalize()
        .unwrap();
    let move_resp = client
        .post(format!("{}/api/files/move", base))
        .json(&json!({
            "source_path": moved_src.to_string_lossy(),
            "target_dir": "",
            "target_root_index": 1
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(move_resp.status(), 200);
    assert!(root2.join("renamed_clip.mp4").is_file());
    assert!(!root1.join("Uploaded").join("renamed_clip.mp4").exists());

    // 5. Deleting a configured media root is blocked (400)
    let root_del = client
        .post(format!("{}/api/files/delete", base))
        .json(&json!({ "path": root2.canonicalize().unwrap().to_string_lossy() }))
        .send()
        .await
        .unwrap();
    assert_eq!(root_del.status(), 400);

    controller.stop().await;
}
