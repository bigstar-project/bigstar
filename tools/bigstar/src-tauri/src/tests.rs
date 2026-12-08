use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

use flate2::read::GzDecoder;

use crate::commands::cleanup_detailed_logs_in_root;
use crate::crash_report::{
    create_log_archive, create_user_log_archive, create_user_log_archive_with_diagnostics,
    match_result_decided,
};
use crate::models::{
    CourseMode, GameSettings, GameStateMismatch, LaunchRequest, Lives, Role, RomIdentity,
};
use crate::paths::{
    allowed_log_dir, automatic_log_retention_enabled, load_match_history_document_content,
    migrate_legacy_app_data,
};
use crate::processes::{
    build_bridge_command, build_melon_command, capture_log_rotation_limit,
    finalize_ai_observation_v3_log, finalize_detailed_text_logs, melon_env,
    read_bridge_diagnostics, read_melon_diagnostics, read_mvl_results,
    remove_inherited_melonds_env_keys, run_bridge_signaling_smoke, session_status_inner,
    should_show_game_state_mismatch_in_gui, start_match_resolved, stop_existing, LaunchPaths,
};
use crate::roms::{
    reusable_rom_is_current, reusable_rom_marker_path, validate_rom_save, write_reusable_rom_marker,
};
use crate::settings::{selected_stage, validate_request};
use crate::state::AppState;

fn request(role: Role) -> LaunchRequest {
    LaunchRequest {
        role,
        signal_url: "ws://127.0.0.1:8787/session".to_owned(),
        room_code: "room_01-test".to_owned(),
        port: 8165,
        player_names: None,
        diagnostic_events_enabled: false,
        detailed_logs_enabled: false,
        ai_play_log_enabled: false,
        performance_logs_enabled: false,
        rom_identity: None,
        rom_path: "unused.nds".to_owned(),
        settings: GameSettings {
            course_mode: CourseMode::Random,
            course_stages: vec![2, 3, 4, 0, 1],
            wins: 3,
            big_stars: 10,
            lives: Lives::Five,
            match_seed: "7".to_owned(),
            rng_seeds: vec![
                "7".to_owned(),
                "8".to_owned(),
                "9".to_owned(),
                "10".to_owned(),
                "11".to_owned(),
            ],
            input_delay_frames: 4,
            input_max_frame_lead: 4,
            rollback_enabled: false,
        },
    }
}

fn request_for_launch(role: Role, paths: &LaunchPaths) -> LaunchRequest {
    let mut request = request(role);
    request.rom_identity = Some(RomIdentity {
        rom_pair_id: "pair_hash".to_owned(),
        generator_id: "generator_hash".to_owned(),
        host_rom_sha256: "host_hash".to_owned(),
        client_rom_sha256: "client_hash".to_owned(),
        bridge_sha256: "bridge_hash".to_owned(),
        save_sha256: validate_rom_save(&paths.rom_path).expect("hash test save"),
    });
    request
}

fn temp_log_dir(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("bigstar-test-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).expect("create temp log dir");
    path
}

fn canonical_test_save() -> Vec<u8> {
    const GZIP_HEX: &str = "1f8b0800000000000400edd7410ac2301046e109d4c3b80b75513c848710bad095e009bc4e77b988e08d52699bf598424218dfb77dd012f80b4d385eaecffba31fe5ecbd179197fc9118df5d3affb09e7f71a8f0ee8ff560b46a6216f6572c18ad1af6d748305a3579fbbb4d697fa7effedcf60cb7eb590000e03781fb3fffbf6582d1aac9fbfed85fb160b46ad85f23c168d5e4ed8ffb3f0000f5cdd5f07dd200200000";
    let compressed = GZIP_HEX
        .as_bytes()
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| {
            u8::from_str_radix(std::str::from_utf8(pair).expect("gzip hex utf8"), 16)
                .expect("gzip hex byte")
        })
        .collect::<Vec<_>>();
    let mut decoder = GzDecoder::new(compressed.as_slice());
    let mut save = Vec::new();
    decoder
        .read_to_end(&mut save)
        .expect("decompress canonical save");
    save
}

#[test]
fn rom_save_validation_accepts_only_initialized_8192_byte_save() {
    let dir = temp_log_dir("save-validation");
    let rom = dir.join("game.nds");
    fs::write(&rom, b"rom").expect("write rom");

    assert!(validate_rom_save(&rom).is_err());
    fs::write(rom.with_extension("sav"), vec![1_u8; 8_191]).expect("write short save");
    assert!(validate_rom_save(&rom).is_err());
    fs::write(rom.with_extension("sav"), vec![0_u8; 8_192]).expect("write zero save");
    assert!(validate_rom_save(&rom).is_err());
    fs::write(rom.with_extension("sav"), vec![0xFF_u8; 8_192]).expect("write FF save");
    assert!(validate_rom_save(&rom).is_err());

    fs::write(rom.with_extension("sav"), canonical_test_save()).expect("write valid save");
    assert_eq!(validate_rom_save(&rom).expect("valid save").len(), 64);

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn legacy_insiders_app_data_is_imported_without_overwriting_current_data() {
    let root = temp_log_dir("legacy-app-data-migration");
    let legacy = root.join("dev.melonds.nsmb-mvl");
    let current = root.join("Bigstar Insiders");
    fs::create_dir_all(legacy.join("logs/session-1")).expect("create legacy logs");
    fs::create_dir_all(&current).expect("create current data");
    fs::write(legacy.join("launcher-settings.json"), "legacy").expect("write legacy settings");
    fs::write(current.join("launcher-settings.json"), "current").expect("write current settings");
    fs::write(legacy.join("logs/session-1/melon.log"), "log").expect("write legacy log");

    migrate_legacy_app_data(&legacy, &current, ".legacy-dev.melonds.nsmb-mvl-imported")
        .expect("migrate legacy app data");

    assert_eq!(
        fs::read_to_string(current.join("launcher-settings.json")).expect("read current settings"),
        "current"
    );
    assert_eq!(
        fs::read_to_string(current.join("logs/session-1/melon.log")).expect("read migrated log"),
        "log"
    );
    assert!(legacy.join("logs/session-1/melon.log").is_file());
    assert!(current
        .join(".legacy-dev.melonds.nsmb-mvl-imported")
        .is_file());

    let _ = fs::remove_dir_all(root);
}

#[test]
fn completed_legacy_insiders_migration_is_not_reimported() {
    let root = temp_log_dir("legacy-app-data-migration-marker");
    let legacy = root.join("dev.melonds.nsmb-mvl");
    let current = root.join("Bigstar Insiders");
    fs::create_dir_all(&legacy).expect("create legacy data");
    fs::write(legacy.join("first.log"), "first").expect("write first legacy file");

    migrate_legacy_app_data(&legacy, &current, ".legacy-dev.melonds.nsmb-mvl-imported")
        .expect("migrate legacy app data");
    fs::write(legacy.join("later.log"), "later").expect("write later legacy file");
    migrate_legacy_app_data(&legacy, &current, ".legacy-dev.melonds.nsmb-mvl-imported")
        .expect("skip completed migration");

    assert!(current.join("first.log").is_file());
    assert!(!current.join("later.log").exists());

    let _ = fs::remove_dir_all(root);
}

#[test]
fn finalized_ai_observation_v3_log_is_gzipped_and_source_is_removed() {
    let dir = temp_log_dir("ai-observation-v3-gzip");
    let source = dir.join("ai-observations-v3.jsonl");
    let gzip = dir.join("ai-observations-v3.jsonl.gz");
    let content = "{\"frame\":1,\"held\":0}\n{\"frame\":2,\"held\":1}\n";
    fs::write(&source, content).expect("write source AI log");

    assert!(finalize_ai_observation_v3_log(&dir).expect("compress AI log"));
    assert!(!source.exists());
    assert!(gzip.is_file());

    let file = fs::File::open(&gzip).expect("open gzip AI log");
    let mut decoder = flate2::read::GzDecoder::new(file);
    let mut decoded = String::new();
    decoder
        .read_to_string(&mut decoded)
        .expect("decode gzip AI log");
    assert_eq!(decoded, content);
    assert!(!finalize_ai_observation_v3_log(&dir).expect("finalize again"));

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn finalized_ai_observation_v3_log_discards_incomplete_trailing_record() {
    let dir = temp_log_dir("ai-observation-v3-incomplete-tail");
    let source = dir.join("ai-observations-v3.jsonl");
    let gzip = dir.join("ai-observations-v3.jsonl.gz");
    let complete = "{\"frame\":1}\n{\"frame\":2}\n";
    fs::write(&source, format!("{complete}{{\"frame\":3")).expect("write partial AI log");

    assert!(finalize_ai_observation_v3_log(&dir).expect("compress AI log"));
    assert!(!source.exists());

    let file = fs::File::open(&gzip).expect("open gzip AI log");
    let mut decoder = flate2::read::GzDecoder::new(file);
    let mut decoded = String::new();
    decoder
        .read_to_string(&mut decoded)
        .expect("decode gzip AI log");
    assert_eq!(decoded, complete);

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn failed_ai_observation_v3_compression_keeps_source_log() {
    let dir = temp_log_dir("ai-observation-v3-gzip-failure");
    let source = dir.join("ai-observations-v3.jsonl");
    let gzip = dir.join("ai-observations-v3.jsonl.gz");
    fs::write(&source, "{\"frame\":1}\n").expect("write source AI log");
    fs::create_dir(&gzip).expect("block gzip destination with directory");

    let error = finalize_ai_observation_v3_log(&dir).expect_err("compression must fail");
    assert!(error.contains("置換できません"));
    assert!(source.is_file());
    assert!(gzip.is_dir());
    assert!(!dir.join("ai-observations-v3.jsonl.gz.tmp").exists());

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn finalized_detailed_text_logs_are_gzipped_and_incomplete_tails_are_discarded() {
    let dir = temp_log_dir("detailed-text-gzip");
    let file_names = [
        "melonds-events.jsonl",
        "melonds-phase-events.jsonl",
        "bridge-events.jsonl",
        "melonds-watchdog.jsonl",
        "melonds-game-state.csv",
    ];
    let complete = "first\nsecond\n";
    for file_name in file_names {
        fs::write(dir.join(file_name), format!("{complete}incomplete"))
            .expect("write detailed text log");
    }
    fs::write(dir.join("melonds-performance.jsonl"), "performance\n")
        .expect("write retained performance log");

    assert_eq!(
        finalize_detailed_text_logs(&dir).expect("compress detailed text logs"),
        file_names.len()
    );
    for file_name in file_names {
        assert!(!dir.join(file_name).exists());
        let file = fs::File::open(dir.join(format!("{file_name}.gz")))
            .expect("open gzip detailed text log");
        let mut decoder = flate2::read::GzDecoder::new(file);
        let mut decoded = String::new();
        decoder
            .read_to_string(&mut decoded)
            .expect("decode gzip detailed text log");
        assert_eq!(decoded, complete);
    }
    assert!(dir.join("melonds-performance.jsonl").is_file());
    assert_eq!(
        finalize_detailed_text_logs(&dir).expect("finalize detailed logs again"),
        0
    );

    let _ = fs::remove_dir_all(dir);
}

fn fake_executable(dir: &Path, name: &str, should_sleep: bool) -> PathBuf {
    #[cfg(windows)]
    {
        let path = dir.join(format!("{name}.cmd"));
        let body = if should_sleep {
            format!(
                "@echo off\r\necho {name} args:%*\r\necho {name} role:%MELONDS_NSML_ROLE%\r\necho {name} stage:%MELONDS_NSML_MVL_STAGE%\r\n> bridge-status.json echo ^{{\"phase\":\"connected\"^}}\r\nping -n 60 127.0.0.1 > nul\r\n"
            )
        } else {
            "@echo off\r\nexit /b 42\r\n".to_owned()
        };
        fs::write(&path, body).expect("write fake cmd");
        path
    }

    #[cfg(not(windows))]
    {
        use std::os::unix::fs::PermissionsExt;

        let path = dir.join(name);
        let body = if should_sleep {
            format!(
                "#!/bin/sh\necho \"{name} args:$*\"\necho \"{name} role:$MELONDS_NSML_ROLE\"\necho \"{name} stage:$MELONDS_NSML_MVL_STAGE\"\nprintf '%s\\n' '{{\"phase\":\"connected\"}}' > bridge-status.json\nsleep 60\n"
            )
        } else {
            "#!/bin/sh\nexit 42\n".to_owned()
        };
        fs::write(&path, body).expect("write fake sh");
        let mut permissions = fs::metadata(&path).expect("fake sh metadata").permissions();
        permissions.set_mode(0o755);
        fs::set_permissions(&path, permissions).expect("chmod fake sh");
        path
    }
}

fn fake_bridge_smoke_executable(dir: &Path, name: &str, supports_smoke: bool) -> PathBuf {
    #[cfg(windows)]
    {
        let path = dir.join(format!("{name}.cmd"));
        let body = if supports_smoke {
            "@echo off\r\nif \"%1\"==\"webrtc-signaling-udp-pair-smoke\" (\r\n  echo bigstar-net-bridge webrtc: signaling udp pair smoke passed\r\n  exit /b 0\r\n)\r\necho usage\r\nexit /b 0\r\n"
        } else {
            "@echo off\r\necho unknown command \"%1\" 1>&2\r\nexit /b 1\r\n"
        };
        fs::write(&path, body).expect("write fake bridge smoke cmd");
        path
    }

    #[cfg(not(windows))]
    {
        use std::os::unix::fs::PermissionsExt;

        let path = dir.join(name);
        let body = if supports_smoke {
            "#!/bin/sh\nif [ \"$1\" = \"webrtc-signaling-udp-pair-smoke\" ]; then\n  echo \"bigstar-net-bridge webrtc: signaling udp pair smoke passed\"\n  exit 0\nfi\necho usage\nexit 0\n"
        } else {
            "#!/bin/sh\necho \"unknown command \\\"$1\\\"\" >&2\nexit 1\n"
        };
        fs::write(&path, body).expect("write fake bridge smoke sh");
        let mut permissions = fs::metadata(&path)
            .expect("fake bridge smoke sh metadata")
            .permissions();
        permissions.set_mode(0o755);
        fs::set_permissions(&path, permissions).expect("chmod fake bridge smoke sh");
        path
    }
}

fn launch_paths(dir: &Path, bridge_path: PathBuf, melon_path: PathBuf) -> LaunchPaths {
    let input_script = dir.join("bootstrap.inputs");
    let rom_path = dir.join("host.nds");
    fs::write(&input_script, b"").expect("write input script");
    fs::write(&rom_path, b"fake rom").expect("write fake rom");
    fs::write(rom_path.with_extension("sav"), canonical_test_save()).expect("write fake save");
    LaunchPaths {
        log_dir: dir.join("logs"),
        bridge_path,
        melon_path,
        input_script,
        rom_path,
    }
}

fn wait_for_file_contains(path: &Path, needle: &str) -> String {
    for _ in 0..50 {
        let content = fs::read_to_string(path).unwrap_or_default();
        if content.contains(needle) {
            return content;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    fs::read_to_string(path).unwrap_or_default()
}

fn arg_strings(command: &Command) -> Vec<String> {
    command
        .get_args()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect()
}

fn env_value(command: &Command, key: &str) -> Option<String> {
    command.get_envs().find_map(|(name, value)| {
        if name == OsStr::new(key) {
            value.map(|value| value.to_string_lossy().into_owned())
        } else {
            None
        }
    })
}

#[test]
fn bridge_command_uses_signaling_offer_for_host() {
    let log_dir = temp_log_dir("bridge-host");
    let command = build_bridge_command(Path::new("bridge.exe"), &request(Role::Host), &log_dir)
        .expect("build bridge command");
    let args = arg_strings(&command);
    assert_eq!(args[0], "webrtc-offer");
    assert!(args
        .windows(2)
        .any(|pair| pair == ["--local-target", "127.0.0.1:8165"]));
    assert!(args
        .windows(2)
        .any(|pair| pair == ["--signal", "ws://127.0.0.1:8787/session"]));
    assert!(args
        .windows(2)
        .any(|pair| pair == ["--session", "room_01-test"]));
    assert!(args
        .windows(2)
        .any(|pair| pair[0] == "--status-file" && pair[1].ends_with("bridge-status.json")));
    assert_eq!(env_value(&command, "BIGSTAR_DETAILED_LOGS"), None);
    let _ = fs::remove_dir_all(log_dir);
}

#[test]
fn bridge_command_enables_detailed_logs_when_requested() {
    let log_dir = temp_log_dir("bridge-detailed-logs");
    let mut request = request(Role::Host);
    request.detailed_logs_enabled = true;
    let command =
        build_bridge_command(Path::new("bridge.exe"), &request, &log_dir).expect("bridge command");

    assert_eq!(
        env_value(&command, "BIGSTAR_DETAILED_LOGS").as_deref(),
        Some("1")
    );
    assert_eq!(
        env_value(&command, "BIGSTAR_BRIDGE_LIVENESS").as_deref(),
        Some("1")
    );
    assert!(env_value(&command, "BIGSTAR_BRIDGE_EVENTS_FILE")
        .as_deref()
        .is_some_and(|value| value.ends_with("bridge-events.jsonl")));
    let _ = fs::remove_dir_all(log_dir);
}

#[test]
fn bridge_command_uses_signaling_answer_for_client() {
    let log_dir = temp_log_dir("bridge-client");
    let command = build_bridge_command(Path::new("bridge.exe"), &request(Role::Client), &log_dir)
        .expect("build bridge command");
    let args = arg_strings(&command);
    assert_eq!(args[0], "webrtc-answer");
    assert!(args
        .windows(2)
        .any(|pair| pair == ["--local-bind", "127.0.0.1:8165"]));
    assert!(!args.iter().any(|arg| arg == "--local-target"));
    let _ = fs::remove_dir_all(log_dir);
}

#[test]
fn melon_env_carries_game_settings_and_netplay_start() {
    let request = request(Role::Client);
    let env = melon_env(
        &request,
        Path::new("bootstrap.inputs"),
        Path::new("logs/bigstar-test"),
    );
    assert_eq!(env["MELONDS_NSML_ROLE"], "client");
    assert_eq!(env["MELONDS_NSML_NETPLAY"], "1");
    assert!(!env.contains_key("MELONDS_NSML_POC"));
    assert_eq!(env["MELONDS_NSML_PEER"], "127.0.0.1");
    assert_eq!(env["MELONDS_NSML_MVL_STAGE"], "2");
    assert_eq!(env["MELONDS_NSML_MVL_STAGE_SEQUENCE"], "2,3,4,0,1");
    assert_eq!(env["MELONDS_NSML_MVL_COURSE_MODE"], "random");
    assert_eq!(env["MELONDS_NSML_MVL_WINS"], "3");
    assert_eq!(env["MELONDS_NSML_MVL_BIG_STARS"], "10");
    assert_eq!(env["MELONDS_NSML_MVL_LIVES"], "5");
    assert_eq!(env["MELONDS_NSML_MVL_AUTO_RESTART_AFTER_RESULT"], "1");
    assert_eq!(env["MELONDS_NSML_NETPLAY_START_FRAME"], "840");
    assert_eq!(env["MELONDS_NSML_MATCH_SEED"], "7");
    assert_eq!(env["MELONDS_NSML_MATCH_SEED_SEQUENCE"], "7,8,9,10,11");
    assert_eq!(env["MELONDS_NSML_DELAY"], "4");
    assert_eq!(env["MELONDS_NSML_INPUT_MAX_FRAME_LEAD"], "4");
    assert_eq!(env["MELONDS_NSML_WAIT_TIMEOUT_MS"], "60000");
    assert_eq!(env["MELONDS_NSML_SEED_WAIT_TIMEOUT_MS"], "60000");
    assert_eq!(env["MELONDS_NSML_SCREENSHOT_INTERVAL"], "0");
    assert!(!env.contains_key("MELONDS_NSML_INPUT_TRACE"));
    assert!(!env.contains_key("MELONDS_NSML_INPUT_TRACE_INTERVAL"));
    assert!(!env.contains_key("MELONDS_NSML_INPUT_NETPLAY_TRACE"));
    assert_eq!(env["MELONDS_NSML_INPUT_HEALTH_TRACE"], "1");
    assert_eq!(env["MELONDS_NSML_INPUT_HEALTH_TRACE_INTERVAL"], "120");
    assert_eq!(
        env["MELONDS_NSML_INPUT_HEALTH_TRACE_WAIT_THRESHOLD_MS"],
        "16"
    );
    assert!(!env.contains_key("MELONDS_NSML_GAME_STATE_TRACE"));
    assert!(!env.contains_key("MELONDS_NSML_GAME_STATE_TRACE_INTERVAL"));
    assert!(!env.contains_key("MELONDS_NSML_GAME_STATE_TRACE_EXTENDED"));
    assert!(!env.contains_key("MELONDS_NSML_AI_OBSERVATION_V3_LOG"));
    assert!(!env.contains_key("MELONDS_NSML_AI_OBSERVATION_V3_STAGE_FILTER"));
    assert_eq!(env["MELONDS_NSML_STATE_SYNC"], "1");
    assert_eq!(env["MELONDS_NSML_STATE_SYNC_INTERVAL"], "60");
    assert_eq!(env["MELONDS_NSML_STATE_SYNC_EXTENDED"], "1");
    assert!(env["MELONDS_NSML_DIAGNOSTICS_FILE"].ends_with("melonds-diagnostics.json"));
    assert!(env["MELONDS_NSML_RUNTIME_IDENTITY_FILE"].ends_with("melonds-runtime-identity.json"));
    assert!(!env.contains_key("MELONDS_NSML_DIAGNOSTIC_EVENTS"));
    assert!(!env.contains_key("MELONDS_NSML_DIAGNOSTIC_EVENTS_FILE"));
    assert!(!env.contains_key("MELONDS_NSML_PERFORMANCE_LOG"));
    assert!(!env.contains_key("MELONDS_NSML_ROLLBACK"));
}

#[test]
fn melon_env_enables_ai_play_log_v3_when_requested() {
    let mut request = request(Role::Host);
    request.ai_play_log_enabled = true;
    let env = melon_env(
        &request,
        Path::new("bootstrap.inputs"),
        Path::new("logs/bigstar-test"),
    );

    assert!(env["MELONDS_NSML_AI_OBSERVATION_V3_LOG"].ends_with("ai-observations-v3.jsonl"));
    assert_eq!(env["MELONDS_NSML_AI_PLAY_LOG_INTERVAL"], "1");
    assert_eq!(env["MELONDS_NSML_AI_PLAY_LOG_FLUSH_INTERVAL"], "300");
    assert_eq!(env["MELONDS_NSML_AI_OBSERVATION_V3_STAGE_FILTER"], "0");
    assert!(!env.contains_key("MELONDS_NSML_AI_PLAY_LOG"));
}

#[test]
fn melon_env_enables_ai_play_log_v3_for_client() {
    let mut request = request(Role::Client);
    request.ai_play_log_enabled = true;
    let env = melon_env(
        &request,
        Path::new("bootstrap.inputs"),
        Path::new("logs/bigstar-test"),
    );

    assert_eq!(env["MELONDS_NSML_ROLE"], "client");
    assert!(env["MELONDS_NSML_AI_OBSERVATION_V3_LOG"].ends_with("ai-observations-v3.jsonl"));
    assert_eq!(env["MELONDS_NSML_AI_OBSERVATION_V3_STAGE_FILTER"], "0");
}

#[test]
fn melon_env_observes_results_for_single_win_matches() {
    let mut request = request(Role::Host);
    request.settings.wins = 1;
    request.settings.course_stages = vec![2];
    request.settings.rng_seeds = vec!["7".to_owned()];
    let env = melon_env(
        &request,
        Path::new("bootstrap.inputs"),
        Path::new("logs/bigstar-test"),
    );

    assert_eq!(env["MELONDS_NSML_MVL_WINS"], "1");
    assert_eq!(env["MELONDS_NSML_MVL_AUTO_RESTART_AFTER_RESULT"], "1");
    assert_eq!(env["MELONDS_NSML_MVL_AUTO_RESTART_DELAY_FRAMES"], "120");
}

#[test]
fn melon_env_carries_diagnostic_event_settings_when_enabled() {
    let mut request = request(Role::Host);
    request.diagnostic_events_enabled = true;
    let env = melon_env(
        &request,
        Path::new("bootstrap.inputs"),
        Path::new("logs/bigstar-test"),
    );

    assert_eq!(env["MELONDS_NSML_DIAGNOSTIC_EVENTS"], "1");
    assert!(env["MELONDS_NSML_DIAGNOSTIC_EVENTS_FILE"].ends_with("melonds-events.jsonl"));
}

#[test]
fn melon_env_enables_detailed_logs_when_requested() {
    let mut request = request(Role::Host);
    request.detailed_logs_enabled = true;
    let env = melon_env(
        &request,
        Path::new("bootstrap.inputs"),
        Path::new("logs/bigstar-test"),
    );

    assert_eq!(env["MELONDS_NSML_SCREENSHOT_INTERVAL"], "60");
    assert_eq!(env["MELONDS_NSML_INPUT_TRACE"], "1");
    assert_eq!(env["MELONDS_NSML_INPUT_TRACE_INTERVAL"], "1");
    assert_eq!(env["MELONDS_NSML_INPUT_NETPLAY_TRACE"], "1");
    assert_eq!(env["MELONDS_NSML_INPUT_HEALTH_TRACE_INTERVAL"], "30");
    assert_eq!(
        env["MELONDS_NSML_INPUT_HEALTH_TRACE_WAIT_THRESHOLD_MS"],
        "1"
    );
    assert_eq!(env["MELONDS_NSML_HANG_DIAGNOSTICS"], "1");
    assert!(env["MELONDS_NSML_WATCHDOG_FILE"].ends_with("melonds-watchdog.jsonl"));
    assert!(env["MELONDS_NSML_PHASE_EVENTS_FILE"].ends_with("melonds-phase-events.jsonl"));
    assert!(env["MELONDS_NSML_HANG_DUMP_FILE"].ends_with("melonds-hang.dmp"));
    assert_eq!(env["MELONDS_NSML_FRAME_HEARTBEAT_INTERVAL"], "30");
    assert_eq!(env["MELONDS_NSML_GAMEPLAY_HEARTBEAT_INTERVAL"], "30");
    assert!(env["MELONDS_NSML_GAME_STATE_TRACE"].ends_with("melonds-game-state.csv"));
    assert_eq!(env["MELONDS_NSML_GAME_STATE_TRACE_INTERVAL"], "30");
    assert_eq!(env["MELONDS_NSML_GAME_STATE_TRACE_EXTENDED"], "1");
    assert_eq!(env["MELONDS_NSML_STATE_SYNC_INTERVAL"], "30");
    assert_eq!(env["MELONDS_NSML_DIAGNOSTIC_EVENTS"], "1");
    assert!(env["MELONDS_NSML_DIAGNOSTIC_EVENTS_FILE"].ends_with("melonds-events.jsonl"));
}

#[test]
fn melon_env_enables_performance_log_when_requested() {
    let mut request = request(Role::Host);
    request.performance_logs_enabled = true;
    let env = melon_env(
        &request,
        Path::new("bootstrap.inputs"),
        Path::new("logs/bigstar-test"),
    );

    assert!(env["MELONDS_NSML_PERFORMANCE_LOG"].ends_with("melonds-performance.jsonl"));
    assert!(!env.contains_key("MELONDS_NSML_PERF_SPIKE_PHASE_TRACE"));
    if cfg!(feature = "insiders-edition") {
        assert_eq!(env["MELONDS_NSML_DISABLE_LOG_ROTATION"], "1");
    } else {
        assert!(!env.contains_key("MELONDS_NSML_DISABLE_LOG_ROTATION"));
    }
}

#[test]
fn child_log_rotation_is_disabled_only_for_insiders() {
    let limit = capture_log_rotation_limit(8 * 1024 * 1024);
    if cfg!(feature = "insiders-edition") {
        assert_eq!(limit, None);
    } else {
        assert_eq!(limit, Some(8 * 1024 * 1024));
    }
}

#[test]
fn automatic_log_retention_is_disabled_only_for_insiders() {
    assert_eq!(
        automatic_log_retention_enabled(),
        !cfg!(feature = "insiders-edition")
    );
}

#[test]
fn melon_env_carries_rollback_settings_when_enabled() {
    let mut request = request(Role::Host);
    request.settings.rollback_enabled = true;
    request.settings.input_delay_frames = 2;
    request.settings.input_max_frame_lead = 0;

    let env = melon_env(
        &request,
        Path::new("bootstrap.inputs"),
        Path::new("logs/bigstar-test"),
    );

    assert_eq!(env["MELONDS_NSML_DELAY"], "2");
    assert_eq!(env["MELONDS_NSML_INPUT_MAX_FRAME_LEAD"], "-1");
    assert_eq!(env["MELONDS_NSML_INPUT_BUNDLE_HISTORY"], "11");
    assert_eq!(env["MELONDS_NSML_ROLLBACK"], "1");
    assert_eq!(env["MELONDS_NSML_ROLLBACK_BACKEND"], "romloop");
    assert_eq!(env["MELONDS_NSML_ROLLBACK_WINDOW"], "16");
    assert_eq!(env["MELONDS_NSML_ROLLBACK_CHECKPOINT_INTERVAL"], "1");
    assert_eq!(env["MELONDS_NSML_ROLLBACK_RESIMULATE"], "1");
    assert_eq!(env["MELONDS_NSML_ROLLBACK_MAX_RESIM_FRAMES"], "7");
    assert_eq!(env["MELONDS_NSML_ROLLBACK_PREDICTION_HORIZON_FRAMES"], "7");
    assert_eq!(env["MELONDS_NSML_ROLLBACK_HORIZON_TIMEOUT_MS"], "60000");
    assert_eq!(env["MELONDS_NSML_ROLLBACK_PHASE_RECOVERY"], "1");
    assert_eq!(env["MELONDS_NSML_FIXED_FRAME_SLEEP"], "1");
    assert_eq!(
        env["MELONDS_NSML_ROM_GAME_TICK_PROBE_GAME_RAM_ROLLBACK"],
        "1"
    );
    assert_eq!(env["MELONDS_NSML_ROM_GAME_TICK_PROBE_DEFER_LCD"], "1");
    assert_eq!(env["MELONDS_NSML_ROM_GAME_TICK_PROBE_REPLAY_RENDER"], "1");
    assert_eq!(
        env["MELONDS_NSML_ROM_GAME_TICK_PROBE_DISCARD_INTERMEDIATE_3D"],
        "1"
    );
    assert_eq!(env["MELONDS_NSML_JIT_EXACT_BLOCK_CHAIN"], "1");
    assert_eq!(
        env["MELONDS_NSML_JIT_EXACT_BLOCK_CHAIN_ALLOW_ROM_PROBE"],
        "1"
    );
    assert_eq!(env["MELONDS_NSML_JIT_SELF_LOOP_FAST_PATH"], "1");
}

#[test]
fn melon_env_keeps_rom_loop_controls_disabled_without_rollback() {
    let env = melon_env(
        &request(Role::Host),
        Path::new("bootstrap.inputs"),
        Path::new("logs/bigstar-test"),
    );

    assert_eq!(env["MELONDS_NSML_INPUT_MAX_FRAME_LEAD"], "4");
    assert_eq!(env["MELONDS_NSML_INPUT_BUNDLE_HISTORY"], "8");
    assert!(!env.contains_key("MELONDS_NSML_ROLLBACK"));
    assert!(!env.contains_key("MELONDS_NSML_ROLLBACK_BACKEND"));
    assert!(!env.contains_key("MELONDS_NSML_ROM_GAME_TICK_PROBE_GAME_RAM_ROLLBACK"));
    assert!(!env.contains_key("MELONDS_NSML_JIT_EXACT_BLOCK_CHAIN"));
}

#[test]
fn melon_command_sets_rom_arg_and_environment() {
    let log_dir = temp_log_dir("melon-command");
    let command = build_melon_command(
        Path::new("melonDS.exe"),
        Path::new("host.nds"),
        Path::new("bootstrap.inputs"),
        &request(Role::Host),
        &log_dir,
    )
    .expect("build melon command");
    assert_eq!(arg_strings(&command), vec!["host.nds"]);
    assert_eq!(
        env_value(&command, "MELONDS_NSML_MVL_BIG_STARS").as_deref(),
        Some("10")
    );
    assert_eq!(
        env_value(&command, "MELONDS_NSML_MVL_STAGE").as_deref(),
        Some("2")
    );
    let _ = fs::remove_dir_all(log_dir);
}

#[test]
fn melonds_cli_open_input_config_option_is_registered() {
    let cli_cpp = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("..")
        .join("src")
        .join("frontend")
        .join("qt_sdl")
        .join("CLI.cpp");
    let source = fs::read_to_string(cli_cpp).expect("read CLI.cpp");
    assert!(source.contains("open-input-config"));
}

#[test]
fn melon_command_sanitizes_inherited_melonds_environment() {
    let mut command = Command::new("melonDS.exe");
    command.env("MELONDS_NSML_FORCE_PLAYER_DEATH_COUNTERS", "1");
    command.env("BIGSTAR_SIGNAL_URL", "ws://127.0.0.1:8787/session");

    remove_inherited_melonds_env_keys(
        &mut command,
        [
            OsString::from("MELONDS_NSML_FORCE_PLAYER_DEATH_COUNTERS"),
            OsString::from("BIGSTAR_SIGNAL_URL"),
        ],
    );

    assert_eq!(
        env_value(&command, "MELONDS_NSML_FORCE_PLAYER_DEATH_COUNTERS"),
        None
    );
    assert_eq!(
        env_value(&command, "BIGSTAR_SIGNAL_URL").as_deref(),
        Some("ws://127.0.0.1:8787/session")
    );
}

#[test]
fn validation_rejects_bad_signal_url_and_room_code() {
    let mut bad_signal = request(Role::Host);
    bad_signal.signal_url = "https://example.invalid/session".to_owned();
    assert!(validate_request(&bad_signal).is_err());

    let mut bad_room = request(Role::Host);
    bad_room.room_code = "bad room".to_owned();
    assert!(validate_request(&bad_room).is_err());
}

#[test]
fn selected_stage_uses_match_seed_for_random_course() {
    let mut request = request(Role::Host);
    request.settings.match_seed = "0x0E".to_owned();
    request.settings.rng_seeds[0] = "0x0E".to_owned();
    request.settings.course_stages = vec![4, 3, 2, 1, 0];
    assert_eq!(selected_stage(&request.settings, 2).expect("stage"), 4);

    request.settings.course_mode = CourseMode::Select;
    request.settings.course_stages = vec![1, 2, 3, 4, 0];
    assert_eq!(selected_stage(&request.settings, 9).expect("stage"), 1);
}

#[test]
fn validation_rejects_duplicate_random_course_stages() {
    let mut request = request(Role::Host);
    request.settings.course_mode = CourseMode::Random;
    request.settings.course_stages = vec![1, 2, 3, 2, 4];
    assert!(validate_request(&request)
        .expect_err("duplicate random stages rejected")
        .contains("同じコース"));

    request.settings.course_mode = CourseMode::Select;
    validate_request(&request).expect("manual stage selection may repeat stages");
}

#[test]
fn reusable_rom_marker_requires_current_format_and_rom_file() {
    let dir = temp_log_dir("reusable-rom-marker");
    let rom = dir.join("host.nds");
    fs::write(&rom, b"fake rom").expect("write fake rom");
    assert!(!reusable_rom_is_current(&rom));

    write_reusable_rom_marker(&rom).expect("write marker");
    assert!(reusable_rom_is_current(&rom));
    let manifest: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(reusable_rom_marker_path(&rom)).expect("read marker"),
    )
    .expect("parse marker");
    assert_eq!(manifest["manifest_version"], 4);
    assert_eq!(manifest["options"]["game_tick_probe"], true);

    fs::write(reusable_rom_marker_path(&rom), "old-format\n").expect("write stale marker");
    assert!(!reusable_rom_is_current(&rom));

    fs::remove_file(&rom).expect("remove fake rom");
    write_reusable_rom_marker(&rom).expect("write marker without rom");
    assert!(!reusable_rom_is_current(&rom));
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn bridge_signaling_smoke_requires_success_log() {
    let dir = temp_log_dir("bridge-smoke-ok");
    let bridge = fake_bridge_smoke_executable(&dir, "fake-bridge-smoke", true);
    let output = run_bridge_signaling_smoke(&bridge).expect("bridge smoke");
    assert!(output.contains("signaling udp pair smoke passed"));
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn bridge_signaling_smoke_rejects_old_bridge() {
    let dir = temp_log_dir("bridge-smoke-old");
    let bridge = fake_bridge_smoke_executable(&dir, "fake-bridge-old", false);
    let err = run_bridge_signaling_smoke(&bridge).expect_err("old bridge rejected");
    assert!(err.contains("bridge signaling smoke が失敗しました"));
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn bridge_diagnostics_reads_status_json() {
    let dir = temp_log_dir("bridge-status");
    fs::write(
        dir.join("bridge-status.json"),
        br#"{"phase":"connected","selected_candidate_pair":{"route":"stun"}}"#,
    )
    .expect("write status");
    let (value, error) = read_bridge_diagnostics(&dir);
    assert!(error.is_none());
    assert_eq!(
        value
            .expect("status value")
            .selected_candidate_pair
            .and_then(|pair| pair.route)
            .as_deref(),
        Some("stun")
    );
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn recovery_status_keeps_gameplay_wait_after_webrtc_connects() {
    let dir = temp_log_dir("recovery-status");
    fs::write(
        dir.join("bridge-status.json"),
        br#"{"phase":"connected","recovery_deadline_unix_ms":1900000060000}"#,
    )
    .expect("bridge status");
    fs::write(
        dir.join("melonds-recovery.json"),
        br#"{"state":"recovering","deadline_unix_ms":1900000050000}"#,
    )
    .expect("emulator status");
    let (value, error) = read_bridge_diagnostics(&dir);
    assert!(error.is_none());
    let value = value.expect("diagnostics");
    assert_eq!(value.phase.as_deref(), Some("recovering"));
    assert_eq!(value.recovery_deadline_unix_ms, Some(1900000050000.0));
    fs::write(dir.join("melonds-recovery.json"), br#"{"state":"failed"}"#).expect("failed status");
    assert_eq!(
        read_bridge_diagnostics(&dir)
            .0
            .expect("diagnostics")
            .phase
            .as_deref(),
        Some("failed")
    );
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn melon_diagnostics_reads_game_state_mismatch_json() {
    let dir = temp_log_dir("game-state-mismatch");
    fs::write(
        dir.join("melonds-diagnostics.json"),
        br#"{
          "game_state_mismatch": {
            "instance": 0,
            "frame": 180,
            "local_hash": "0000000000000003",
            "remote_hash": "0000000000000004",
            "basic_matches": false,
            "player_global_matches": false,
            "wifi_candidate_matches": true,
            "render_candidate_matches": true,
            "line": "NSMB MvL Netplay: game state mismatch inst=0 frame=180 local=0000000000000003 remote=0000000000000004 basic=0 playerGlobal=0 wifiCandidate=1 renderCandidate=1"
          }
        }"#,
    )
    .expect("write melonds diagnostics");

    let diagnostics = read_melon_diagnostics(&dir).expect("diagnostics");
    let mismatch = diagnostics.game_state_mismatch.expect("mismatch");

    assert_eq!(mismatch.instance, Some(0));
    assert_eq!(mismatch.frame, Some(180));
    assert_eq!(mismatch.local_hash.as_deref(), Some("0000000000000003"));
    assert_eq!(mismatch.remote_hash.as_deref(), Some("0000000000000004"));
    assert_eq!(mismatch.basic_matches, Some(false));
    assert_eq!(mismatch.player_global_matches, Some(false));
    assert_eq!(mismatch.wifi_candidate_matches, Some(true));
    assert_eq!(mismatch.render_candidate_matches, Some(true));
    assert!(mismatch.line.contains("frame=180"));
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn mvl_results_parse_melon_stdout_and_launcher_stage_sequence() {
    let dir = temp_log_dir("mvl-results");
    fs::write(
        dir.join("launcher.json"),
        br#"{
          "request": {
            "settings": {
              "course_stages": [2, 3, 4, 0, 1]
            }
          }
        }"#,
    )
    .expect("write launcher");
    fs::write(
        dir.join("melonds.stdout.txt"),
        "other line\n\
NSMB MvL auto restart: result inst=0 frame=4320 winner=0 stars=5/0 displayed=5/0 collected=5/0 lives=3/2 deaths=0/1 dead=0/0 matchWins=1/0 target=2\n\
NSMB MvL auto restart: result inst=0 frame=8200 winner=1 stars=0/5 displayed=0/5 collected=0/5 lives=1/3 deaths=2/0 dead=1/0 matchWins=1/1 target=2\n",
    )
    .expect("write stdout");

    let results = read_mvl_results(&dir);

    assert_eq!(results.len(), 2);
    assert_eq!(results[0].game_index, 1);
    assert_eq!(results[0].stage, Some(2));
    assert_eq!(results[0].winner, Some(0));
    assert_eq!(results[0].mario.stars, 5);
    assert_eq!(results[0].luigi.lives, 2);
    assert_eq!(results[0].mario_match_wins, 1);
    assert_eq!(results[0].target_wins, 2);
    assert!(results[0].resolved);
    assert_eq!(results[1].game_index, 2);
    assert_eq!(results[1].stage, Some(3));
    assert_eq!(results[1].winner, Some(1));
    assert!(results[1].mario.dead);
    assert_eq!(results[1].mario.lives, 0);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn mvl_results_prefer_death_loss_over_logged_star_winner() {
    let dir = temp_log_dir("mvl-results-death-winner");
    fs::write(
        dir.join("melonds.stdout.txt"),
        "NSMB MvL auto restart: result inst=0 frame=4320 winner=0 stars=5/3 displayed=5/3 collected=5/3 lives=1/2 deaths=2/1 dead=1/0 matchWins=1/0 target=2\n\
NSMB MvL auto restart: result inst=0 frame=8200 winner=0 stars=5/0 displayed=5/0 collected=5/0 lives=2/1 deaths=1/2 dead=0/1 matchWins=2/0 target=2\n",
    )
    .expect("write stdout");

    let results = read_mvl_results(&dir);

    assert_eq!(results.len(), 2);
    assert_eq!(results[0].winner, Some(1));
    assert_eq!(results[0].mario.lives, 0);
    assert_eq!(results[0].mario_match_wins, 0);
    assert_eq!(results[0].luigi_match_wins, 1);
    assert_eq!(results[1].winner, Some(0));
    assert_eq!(results[1].mario_match_wins, 1);
    assert_eq!(results[1].luigi_match_wins, 1);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn match_history_v1_migration_recomputes_death_decided_winners() {
    let document = serde_json::json!({
        "schema_version": 1,
        "matches": [
            {
                "id": "match-1",
                "logDir": "C:\\logs\\match-1",
                "playerIds": {
                    "mario": "host-id",
                    "luigi": "client-id"
                },
                "playerNames": {
                    "mario": "Host",
                    "luigi": "Client"
                },
                "role": "host",
                "roomCode": "room-1",
                "settings": {
                    "course_mode": "random",
                    "course_stages": [0, 1, 2, 3, 4],
                    "wins": 3,
                    "big_stars": 5,
                    "lives": "3",
                    "match_seed": "1",
                    "rng_seeds": ["1", "2", "3", "4", "5"],
                    "input_delay_frames": 4,
                    "input_max_frame_lead": 4,
                    "rollback_enabled": false
                },
                "stages": [
                    {
                        "game_index": 1,
                        "stage": 0,
                        "frame": 4320,
                        "winner": 0,
                        "mario": {
                            "stars": 5,
                            "displayed_stars": 5,
                            "collected_stars": 5,
                            "lives": 0,
                            "deaths": 3,
                            "dead": true
                        },
                        "luigi": {
                            "stars": 3,
                            "displayed_stars": 3,
                            "collected_stars": 3,
                            "lives": 1,
                            "deaths": 2,
                            "dead": false
                        },
                        "mario_match_wins": 1,
                        "luigi_match_wins": 0,
                        "target_wins": 3,
                        "resolved": true,
                        "line": "old winner favoured stars"
                    },
                    {
                        "game_index": 2,
                        "stage": 1,
                        "frame": 8200,
                        "winner": 1,
                        "mario": {
                            "stars": 2,
                            "displayed_stars": 2,
                            "collected_stars": 2,
                            "lives": 2,
                            "deaths": 1,
                            "dead": false
                        },
                        "luigi": {
                            "stars": 5,
                            "displayed_stars": 5,
                            "collected_stars": 5,
                            "lives": 0,
                            "deaths": 3,
                            "dead": true
                        },
                        "mario_match_wins": 1,
                        "luigi_match_wins": 1,
                        "target_wins": 3,
                        "resolved": true,
                        "line": "old winner favoured stars"
                    }
                ],
                "startedAt": "2026-06-24T00:00:00.000Z",
                "status": "completed"
            }
        ]
    });

    let (matches, migrated) =
        load_match_history_document_content(&document.to_string()).expect("migrate history");

    assert!(migrated);
    assert_eq!(matches.len(), 1);
    assert_eq!(matches[0].stages[0].winner, Some(1));
    assert_eq!(matches[0].stages[0].mario_match_wins, 0);
    assert_eq!(matches[0].stages[0].luigi_match_wins, 1);
    assert_eq!(matches[0].stages[1].winner, Some(0));
    assert_eq!(matches[0].stages[1].mario_match_wins, 1);
    assert_eq!(matches[0].stages[1].luigi_match_wins, 1);
}

#[test]
fn mvl_results_keep_unresolved_stage_without_winner() {
    let dir = temp_log_dir("mvl-results-unresolved");
    fs::write(
        dir.join("melonds.stdout.txt"),
        "NSMB MvL auto restart: result unresolved inst=0 frame=2400 stars=0/0 displayed=0/0 collected=0/0 lives=3/3 deaths=0/0 dead=0/0 matchWins=0/0 target=2\n",
    )
    .expect("write stdout");

    let results = read_mvl_results(&dir);

    assert_eq!(results.len(), 1);
    assert_eq!(results[0].winner, None);
    assert!(!results[0].resolved);
    assert_eq!(results[0].mario.lives, 3);
    assert_eq!(results[0].luigi.lives, 3);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn match_result_decided_requires_target_win() {
    let dir = temp_log_dir("mvl-match-decided");
    fs::write(
        dir.join("melonds.stdout.txt"),
        "NSMB MvL auto restart: result inst=0 frame=4320 winner=0 stars=5/0 displayed=5/0 collected=5/0 lives=3/2 deaths=0/1 dead=0/0 matchWins=1/0 target=2\n\
NSMB MvL auto restart: result inst=0 frame=8200 winner=0 stars=5/0 displayed=5/0 collected=5/0 lives=3/2 deaths=0/1 dead=0/0 matchWins=2/0 target=2\n",
    )
    .expect("write stdout");

    let results = read_mvl_results(&dir);

    assert!(match_result_decided(&results));
    assert!(!match_result_decided(&results[..1]));
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn crash_log_archive_excludes_diagnostic_events() {
    let dir = temp_log_dir("crash-archive");
    fs::write(dir.join("melonds.stdout.txt"), "stdout").expect("write stdout");
    fs::write(dir.join("melonds-events.jsonl"), "large diagnostic events")
        .expect("write diagnostic events");
    fs::create_dir_all(dir.join("screens")).expect("create screens");
    fs::write(dir.join("screens").join("frame.txt"), "screen").expect("write nested file");

    // Same archive builder as the automatic Discord report, with detailed logs off.
    let trace = "{\"event\":\"peer-timeout\",\"connectionId\":1}\n{\"event\":\"server-decision\",\"outcome\":\"generation-mismatch\"}\n";
    fs::write(dir.join("bridge-network.jsonl"), trace).expect("write network trace");
    let archive = create_log_archive(&dir).expect("create archive");
    let file = fs::File::open(&archive).expect("open archive");
    let mut zip = zip::ZipArchive::new(file).expect("read archive");
    assert!(zip.by_name("feedback-summary.json").is_ok());
    let mut network = String::new();
    zip.by_name("bridge-network.tail.txt")
        .expect("default Discord diagnostics")
        .read_to_string(&mut network)
        .expect("read network trace");
    assert_eq!(network, trace);
    assert!(zip.by_name("melonds.stdout.tail.txt").is_ok());
    assert!(zip.by_name("screens/frame.txt").is_err());
    assert!(zip.by_name("melonds-events.jsonl").is_err());

    let _ = fs::remove_file(archive);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn user_log_archive_uses_safe_allowlist() {
    let dir = temp_log_dir("user-archive");
    fs::write(dir.join("bridge.stderr.txt"), "bridge").expect("write bridge log");
    fs::write(dir.join("melonds-events.jsonl"), "{}\n").expect("write diagnostics");
    fs::write(dir.join("bigstar-logs-old.zip"), "old archive").expect("write old archive");

    let archive = create_user_log_archive(&dir).expect("create user archive");
    let file = fs::File::open(&archive).expect("open archive");
    let mut zip = zip::ZipArchive::new(file).expect("read archive");
    assert!(zip.by_name("feedback-summary.json").is_ok());
    assert!(zip.by_name("bridge.stderr.tail.txt").is_ok());
    assert!(zip.by_name("melonds-events.jsonl").is_err());
    assert!(zip.by_name("bigstar-logs-old.zip").is_err());

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn insiders_feedback_archive_includes_sanitized_diagnostics_and_png_screenshots() {
    let dir = temp_log_dir("insiders-feedback-diagnostics");
    fs::write(
        dir.join("launcher.json"),
        r#"{"request":{"room_code":"secret-room"}}"#,
    )
    .expect("write launcher");
    fs::write(dir.join("melonds-events.jsonl"), "event room=secret-room\n")
        .expect("write melon diagnostics");
    fs::write(dir.join("bridge-events.jsonl"), "bridge event\n").expect("write bridge diagnostics");
    fs::write(dir.join("melonds-game-state.csv"), "frame,state\n1,2\n").expect("write game state");
    fs::write(dir.join("melonds-phase-events.jsonl"), "phase event\n").expect("write phase events");
    fs::write(dir.join("melonds-watchdog.jsonl"), "watchdog event\n").expect("write watchdog");
    fs::write(dir.join("melonds-hang.dmp"), "raw process memory").expect("write hang dump");
    fs::create_dir_all(dir.join("screens")).expect("create screens");
    fs::write(dir.join("screens").join("inst0_frame000001.png"), b"png")
        .expect("write png screenshot");
    fs::write(dir.join("screens").join("notes.txt"), b"not a screenshot")
        .expect("write non-png file");

    assert_eq!(
        finalize_detailed_text_logs(&dir).expect("compress detailed diagnostics"),
        5
    );
    assert!(dir.join("melonds-events.jsonl.gz").is_file());
    assert!(!dir.join("melonds-events.jsonl").exists());

    let archive = create_user_log_archive_with_diagnostics(&dir).expect("create insiders archive");
    let file = fs::File::open(&archive).expect("open archive");
    let mut zip = zip::ZipArchive::new(file).expect("read archive");
    let mut diagnostics = String::new();
    zip.by_name("melonds-events.jsonl")
        .expect("melon diagnostics included")
        .read_to_string(&mut diagnostics)
        .expect("read melon diagnostics");
    assert!(diagnostics.contains("[redacted]"));
    assert!(!diagnostics.contains("secret-room"));
    assert!(zip.by_name("bridge-events.jsonl").is_ok());
    assert!(zip.by_name("melonds-game-state.csv").is_ok());
    assert!(zip.by_name("melonds-phase-events.jsonl").is_ok());
    assert!(zip.by_name("melonds-watchdog.jsonl").is_ok());
    assert!(zip.by_name("screens/inst0_frame000001.png").is_ok());
    assert!(zip.by_name("screens/notes.png").is_err());
    assert!(zip.by_name("melonds-hang.dmp").is_err());

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn feedback_summary_includes_peer_runtime_and_artifact_identities_without_paths() {
    let dir = temp_log_dir("feedback-runtime-identity");
    let melonds = dir.join("melonDS.exe");
    let rom = dir.join("bigstar-host.nds");
    let save = dir.join("bigstar-host.sav");
    let config = dir.join("melonDS.toml");
    fs::write(&melonds, "melon binary").expect("write melon binary");
    fs::write(&rom, "rom bytes").expect("write rom");
    fs::write(&save, "save bytes").expect("write save");
    fs::write(&config, "jit enabled").expect("write config");
    fs::write(
        dir.join("launcher.json"),
        serde_json::to_vec_pretty(&serde_json::json!({
            "request": {
                "role": "host",
                "settings": {},
                "rom_identity": {
                    "rom_pair_id": "pair_hash",
                    "generator_id": "generator_hash",
                    "host_rom_sha256": "host_rom_hash",
                    "client_rom_sha256": "client_rom_hash",
                    "bridge_sha256": "bridge_hash",
                    "save_sha256": "save_hash"
                }
            },
            "paths": {
                "melonds": melonds,
                "rom": rom
            },
            "artifacts": {
                "melonds": {
                    "path": "C:\\Users\\Private\\melonDS.exe",
                    "bytes": 12,
                    "modified_unix_ms": 123,
                    "sha256": "melon_hash"
                },
                "bridge": {"sha256": "bridge_hash"},
                "rom": {"sha256": "local_rom_hash"},
                "input_script": {"sha256": "input_hash"}
            }
        }))
        .expect("encode launcher"),
    )
    .expect("write launcher");
    fs::write(
        dir.join("melonds-runtime-identity.json"),
        br#"{
          "schema_version": 1,
          "version": "1.1",
          "jit": {"enabled": true, "config_enabled": false},
          "build": {"embedded": true, "branch": "main", "commit": "abc123", "provider": "CI"}
        }"#,
    )
    .expect("write runtime identity");

    let archive = create_user_log_archive(&dir).expect("create feedback archive");
    let file = fs::File::open(&archive).expect("open archive");
    let mut zip = zip::ZipArchive::new(file).expect("read archive");
    let mut summary_entry = zip
        .by_name("feedback-summary.json")
        .expect("feedback summary");
    let summary: serde_json::Value =
        serde_json::from_reader(&mut summary_entry).expect("parse feedback summary");

    assert_eq!(summary["schema_version"], 2);
    assert_eq!(summary["session"]["rom"]["rom_pair_id"], "pair_hash");
    assert_eq!(
        summary["session"]["rom"]["host_rom_sha256"],
        "host_rom_hash"
    );
    assert_eq!(
        summary["session"]["rom"]["client_rom_sha256"],
        "client_rom_hash"
    );
    assert_eq!(summary["session"]["rom"]["save_sha256"], "save_hash");
    assert_eq!(
        summary["emulator"]["artifacts"]["melonds"]["sha256"],
        "melon_hash"
    );
    assert_eq!(
        summary["emulator"]["runtime_identity"]["jit"]["enabled"],
        true
    );
    assert_eq!(
        summary["emulator"]["runtime_identity"]["build"]["commit"],
        "abc123"
    );
    assert_eq!(summary["emulator"]["config"]["present"], true);
    assert_eq!(summary["emulator"]["save"]["present"], true);
    assert_eq!(
        summary["emulator"]["config"]["sha256"]
            .as_str()
            .map(str::len),
        Some(64)
    );
    assert_eq!(
        summary["emulator"]["save"]["sha256"].as_str().map(str::len),
        Some(64)
    );
    let summary_text = summary.to_string();
    assert!(!summary_text.contains(r"C:\Users\Private"));
    assert!(!summary_text.contains(&dir.to_string_lossy().to_string()));

    drop(summary_entry);
    drop(zip);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn feedback_archive_does_not_include_connection_secrets_or_raw_paths() {
    let dir = temp_log_dir("feedback-redaction");
    fs::write(
        dir.join("launcher.json"),
        r#"{
          "request": {
            "role": "host",
            "signal_url": "wss://example.test/session?token=super-secret",
            "room_code": "private-room",
            "player_names": {"mario": "Private Player", "luigi": "Opponent"},
            "settings": {"course_mode":"random","course_stages":[0],"wins":1}
          },
          "paths": {"rom":"C:\\Users\\Private\\rom.nds"}
        }"#,
    )
    .expect("write launcher");
    fs::write(
        dir.join("bridge-status.json"),
        r#"{
          "phase":"connected",
          "signal_url":"wss://example.test/session?token=super-secret",
          "session":"private-room",
          "selected_candidate_pair":{
            "route":"stun",
            "local_type":"srflx",
            "remote_type":"srflx",
            "local_address":"192.0.2.1:1234",
            "remote_address":"198.51.100.2:5678"
          }
        }"#,
    )
    .expect("write bridge status");
    fs::write(
        dir.join("bridge.stderr.txt"),
        r#"token=super-secret room_code=private-room player_name="Private Player" remote=198.51.100.2:5678"#,
    )
    .expect("write stderr");

    let archive = create_user_log_archive(&dir).expect("create feedback archive");
    let file = fs::File::open(&archive).expect("open archive");
    let mut zip = zip::ZipArchive::new(file).expect("read archive");
    let mut content = String::new();
    for index in 0..zip.len() {
        let mut entry = zip.by_index(index).expect("read entry");
        entry.read_to_string(&mut content).expect("read entry text");
    }
    assert!(!content.contains("super-secret"));
    assert!(!content.contains("private-room"));
    assert!(!content.contains("Private Player"));
    assert!(!content.contains(r"C:\Users\Private"));
    assert!(!content.contains("198.51.100.2"));
    assert!(content.contains("\"route\": \"stun\""));

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn cleanup_detailed_logs_removes_only_heavy_detail_files_and_skips_active_log_dir() {
    let root = temp_log_dir("cleanup-detail-logs");
    let old_run = root.join("old-run");
    let active_run = root.join("active-run");
    fs::create_dir_all(old_run.join("screens")).expect("create old logs");
    fs::create_dir_all(&active_run).expect("create active logs");
    fs::write(old_run.join("melonds-events.jsonl"), "events").expect("write detailed event log");
    fs::write(old_run.join("bridge-events.jsonl"), "bridge").expect("write bridge event log");
    fs::write(old_run.join("melonds.stdout.txt"), "stdout").expect("write melon stdout");
    fs::write(old_run.join("melonds-performance.jsonl"), "performance")
        .expect("write performance log");
    fs::write(old_run.join("melonds-phase-events.jsonl.gz"), "phase gzip")
        .expect("write compressed phase log");
    fs::write(old_run.join("melonds-game-state.csv.gz"), "state gzip")
        .expect("write compressed game state log");
    fs::write(old_run.join("screens").join("frame.png"), "png").expect("write screenshot");
    fs::write(old_run.join("launcher.json"), "{}").expect("write retained launcher log");
    fs::write(old_run.join("bigstar-logs-existing.zip"), "zip").expect("write retained archive");
    fs::write(active_run.join("melonds-events.jsonl"), "active").expect("write active log");

    let response = cleanup_detailed_logs_in_root(&root, Some(&active_run)).expect("cleanup logs");

    assert_eq!(response.scanned_log_dirs, 1);
    assert_eq!(response.skipped_active_log_dirs, 1);
    assert_eq!(response.deleted_files, 7);
    assert_eq!(response.deleted_dirs, 1);
    assert!(response.freed_bytes > 0);
    assert!(!old_run.join("melonds-events.jsonl").exists());
    assert!(!old_run.join("bridge-events.jsonl").exists());
    assert!(!old_run.join("melonds.stdout.txt").exists());
    assert!(!old_run.join("melonds-performance.jsonl").exists());
    assert!(!old_run.join("melonds-phase-events.jsonl.gz").exists());
    assert!(!old_run.join("melonds-game-state.csv.gz").exists());
    assert!(!old_run.join("screens").exists());
    assert!(old_run.join("launcher.json").exists());
    assert!(old_run.join("bigstar-logs-existing.zip").exists());
    assert!(active_run.join("melonds-events.jsonl").exists());

    let _ = fs::remove_dir_all(root);
}

#[test]
fn game_state_mismatch_gui_visibility_ignores_basic_only_mismatch() {
    assert!(!should_show_game_state_mismatch_in_gui(
        &game_state_mismatch(Some(false), Some(true), Some(true), Some(true))
    ));
    assert!(should_show_game_state_mismatch_in_gui(
        &game_state_mismatch(Some(false), Some(false), Some(true), Some(true))
    ));
    assert!(should_show_game_state_mismatch_in_gui(
        &game_state_mismatch(Some(false), Some(true), Some(false), Some(true))
    ));
    assert!(should_show_game_state_mismatch_in_gui(
        &game_state_mismatch(Some(false), Some(true), Some(true), Some(false))
    ));
}

fn game_state_mismatch(
    basic_matches: Option<bool>,
    player_global_matches: Option<bool>,
    wifi_candidate_matches: Option<bool>,
    render_candidate_matches: Option<bool>,
) -> GameStateMismatch {
    GameStateMismatch {
        instance: Some(0),
        frame: Some(180),
        local_hash: Some("0000000000000003".to_owned()),
        remote_hash: Some("0000000000000004".to_owned()),
        basic_matches,
        player_global_matches,
        wifi_candidate_matches,
        render_candidate_matches,
        line: "NSMB MvL Netplay: game state mismatch".to_owned(),
    }
}

#[test]
fn allowed_log_dir_rejects_path_outside_logs_root() {
    let dir = temp_log_dir("allowed-log-dir");
    let logs = dir.join("logs");
    let run = logs.join("run");
    let outside = dir.join("outside");
    fs::create_dir_all(&run).expect("create run");
    fs::create_dir_all(&outside).expect("create outside");
    assert_eq!(
        allowed_log_dir(&logs, &run).expect("allowed run"),
        run.canonicalize().expect("canonical run")
    );
    assert!(allowed_log_dir(&logs, &outside).is_err());
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn start_match_resolved_launches_processes_and_stop_clears_session() {
    let dir = temp_log_dir("start-match");
    let bridge = fake_executable(&dir, "fake-bridge", true);
    let melon = fake_executable(&dir, "fake-melon", true);
    let paths = launch_paths(&dir, bridge, melon);
    let bridge_path = paths.bridge_path.clone();
    let melon_path = paths.melon_path.clone();
    fs::create_dir_all(&paths.log_dir).expect("create logs");

    let state = AppState::default();
    let mut launch_request = request(Role::Host);
    launch_request.ai_play_log_enabled = true;
    launch_request.rom_identity = Some(RomIdentity {
        rom_pair_id: "pair_hash".to_owned(),
        generator_id: "generator_hash".to_owned(),
        host_rom_sha256: "host_hash".to_owned(),
        client_rom_sha256: "client_hash".to_owned(),
        bridge_sha256: "bridge_hash".to_owned(),
        save_sha256: validate_rom_save(&paths.rom_path).expect("hash test save"),
    });
    let response = start_match_resolved(&state, launch_request, paths).expect("start fake match");
    assert!(response.bridge_pid > 0);
    assert!(response.melon_pid > 0);

    let status = session_status_inner(&state).expect("status");
    assert!(status.active);
    assert_eq!(status.bridge.as_deref(), Some("running"));
    assert_eq!(status.melon.as_deref(), Some("running"));
    assert!(status.game_state_mismatch.is_none());
    assert!(status.mvl_results.is_empty());

    let bridge_stdout =
        wait_for_file_contains(&dir.join("logs").join("bridge.stdout.txt"), "fake-bridge");
    assert!(bridge_stdout.contains("webrtc-offer"));
    assert!(bridge_stdout.contains("room_01-test"));

    let melon_stdout =
        wait_for_file_contains(&dir.join("logs").join("melonds.stdout.txt"), "fake-melon");
    assert!(melon_stdout.contains("role:host"));
    assert!(melon_stdout.contains("stage:2"));

    let launcher_json =
        fs::read_to_string(dir.join("logs").join("launcher.json")).expect("launcher manifest");
    let launcher: serde_json::Value =
        serde_json::from_str(&launcher_json).expect("parse launcher manifest");
    assert_eq!(launcher["gui"]["version"], crate::config::app_version());
    assert_eq!(launcher["rom_identity"]["host_rom_sha256"], "host_hash");
    assert_eq!(
        launcher["request"]["rom_identity"]["client_rom_sha256"],
        "client_hash"
    );
    assert_eq!(
        launcher["request"]["rom_identity"]["bridge_sha256"],
        "bridge_hash"
    );
    assert_eq!(
        launcher["artifacts"]["bridge"]["path"].as_str(),
        Some(bridge_path.to_string_lossy().as_ref())
    );
    assert_eq!(
        launcher["artifacts"]["melonds"]["path"].as_str(),
        Some(melon_path.to_string_lossy().as_ref())
    );
    assert_eq!(
        launcher["artifacts"]["bridge"]["sha256"]
            .as_str()
            .map(str::len),
        Some(64)
    );
    assert_eq!(
        launcher["artifacts"]["melonds"]["sha256"]
            .as_str()
            .map(str::len),
        Some(64)
    );
    assert_eq!(launcher["launch"]["bridge"]["args"][0], "webrtc-offer");
    assert_eq!(
        launcher["launch"]["bridge"]["env"]
            .as_object()
            .map(|env| env.len()),
        Some(0)
    );
    assert_eq!(launcher["request"]["detailed_logs_enabled"], false);
    assert_eq!(launcher["request"]["ai_play_log_enabled"], true);
    assert_eq!(launcher["request"]["performance_logs_enabled"], false);
    assert_eq!(
        launcher["launch"]["melonds"]["env"]
            .as_object()
            .and_then(|env| env.get("MELONDS_NSML_INPUT_NETPLAY_TRACE")),
        None
    );
    assert!(
        launcher["launch"]["melonds"]["env"]["MELONDS_NSML_AI_OBSERVATION_V3_LOG"]
            .as_str()
            .is_some_and(|path| path.ends_with("ai-observations-v3.jsonl"))
    );
    assert_eq!(
        launcher["launch"]["melonds"]["env"]["MELONDS_NSML_AI_OBSERVATION_V3_STAGE_FILTER"],
        "0"
    );
    assert_eq!(
        launcher["launch"]["melonds"]["env"]["MELONDS_NSML_MVL_STAGE_SEQUENCE"],
        "2,3,4,0,1"
    );
    assert_eq!(launcher["runtime"]["os"], std::env::consts::OS);

    let ai_log = dir.join("logs").join("ai-observations-v3.jsonl");
    let detailed_log = dir.join("logs").join("melonds-events.jsonl");
    fs::write(&ai_log, "{\"frame\":1}\n").expect("write active AI log");
    fs::write(&detailed_log, "{\"event\":\"active\"}\n").expect("write active detailed log");
    stop_existing(&state).expect("stop fake match");
    let status = session_status_inner(&state).expect("status after stop");
    assert!(!status.active);
    assert!(!ai_log.exists());
    assert!(dir
        .join("logs")
        .join("ai-observations-v3.jsonl.gz")
        .is_file());
    assert!(!detailed_log.exists());
    assert!(dir.join("logs").join("melonds-events.jsonl.gz").is_file());

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn start_match_resolved_does_not_store_session_when_melon_spawn_fails() {
    let dir = temp_log_dir("start-match-fail");
    let bridge = fake_executable(&dir, "fake-bridge", true);
    let missing_melon = dir.join("missing-melon.exe");
    let paths = launch_paths(&dir, bridge, missing_melon);
    fs::create_dir_all(&paths.log_dir).expect("create logs");

    let state = AppState::default();
    let launch_request = request_for_launch(Role::Host, &paths);
    let err = start_match_resolved(&state, launch_request, paths).expect_err("melon spawn fails");
    assert!(err.contains("melonDS の起動に失敗しました"));

    let status = session_status_inner(&state).expect("status after failed start");
    assert!(!status.active);

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn session_status_terminates_bridge_when_melon_exits() {
    let dir = temp_log_dir("peer-exit-bridge");
    let bridge = fake_executable(&dir, "fake-bridge", true);
    let melon = fake_executable(&dir, "fake-melon", false);
    let paths = launch_paths(&dir, bridge, melon);
    fs::create_dir_all(&paths.log_dir).expect("create logs");

    let state = AppState::default();
    let launch_request = request_for_launch(Role::Host, &paths);
    start_match_resolved(&state, launch_request, paths).expect("start fake match");
    let ai_log = dir.join("logs").join("ai-observations-v3.jsonl");
    fs::write(&ai_log, "{\"frame\":1}\n").expect("write active AI log");

    for _ in 0..40 {
        let status = session_status_inner(&state).expect("status");
        if status.melon.as_deref() != Some("running") {
            assert_ne!(status.bridge.as_deref(), Some("running"));
            assert!(!status.active);
            assert!(!ai_log.exists());
            assert!(dir
                .join("logs")
                .join("ai-observations-v3.jsonl.gz")
                .is_file());
            let _ = fs::remove_dir_all(dir);
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }

    stop_existing(&state).expect("cleanup fake match");
    let _ = fs::remove_dir_all(dir);
    panic!("melon process did not exit during test");
}
