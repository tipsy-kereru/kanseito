//! N12 `settings.json` 스키마와 타이머별 알림 오버라이드(`Timer::notify`) 테스트. 항상 임시 폴더.

use std::fs;

use jiff::Timestamp;
use jiff::tz::TimeZone;
use kanseito::mode::Mode;
use kanseito::model::Phase;
use kanseito::schedule::Schedule;
use kanseito::settings::{
    self, CloseAction, KindNotify, Loaded, NotifyMethod, NotifyOverride, Settings, UiLang,
};
use kanseito::store::{CommandSpec, Store};
use serde_json::{Value, json};

fn dir() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

fn files(d: &std::path::Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(d)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

#[test]
fn language_round_trips_without_losing_legacy_preferences() {
    let d = dir();
    let p = settings::path(d.path());
    fs::write(&p, r#"{"auto_approval_popup":false,"notify":{"alarm":{"sound":false,"methods":["banner"]}},"future":{"x":1}}"#).unwrap();
    let mut s = settings::load(d.path()).settings;
    assert_eq!(s.language, UiLang::Ko);
    for (language, code) in [
        (UiLang::Ja, "ja"),
        (UiLang::Zh, "zh"),
        (UiLang::En, "en"),
        (UiLang::Ko, "ko"),
    ] {
        s.language = language;
        settings::save(d.path(), &s).unwrap();
        let v: Value = serde_json::from_slice(&fs::read(&p).unwrap()).unwrap();
        assert_eq!(v["language"], code);
        assert_eq!(v["autoApprovalPopup"], false);
        assert_eq!(
            v["notify"]["alarm"],
            json!({"sound":false,"methods":["banner"]})
        );
        assert_eq!(v["future"], json!({"x":1}));
        assert_eq!(files(d.path()), ["settings.json"]);
        assert_eq!(settings::load(d.path()).settings, s);
    }
}

#[test]
fn finished_guides_are_kept_per_mode_and_never_touch_an_unreadable_file() {
    let d = dir();
    settings::mark_guide_seen(d.path(), Mode::Server).unwrap();
    let p = settings::path(d.path());
    let mut v: Value = serde_json::from_slice(&fs::read(&p).unwrap()).unwrap();
    assert_eq!(v["guideSeen"], json!(["server"]));
    // 가이드 기록이 작동 모드를 정해 버리면 안 된다.
    assert!(v.get("mode").is_none());
    v["future"] = json!(1);
    fs::write(&p, v.to_string()).unwrap();
    settings::mark_guide_seen(d.path(), Mode::Server).unwrap();
    settings::mark_guide_seen(d.path(), Mode::Local).unwrap();
    let s = settings::load(d.path()).settings;
    assert_eq!(s.guide_seen, [Mode::Server, Mode::Local]);
    assert_eq!(s.extra["future"], 1);

    let bad = br#"{"language":"jp"}"#;
    fs::write(&p, bad).unwrap();
    settings::mark_guide_seen(d.path(), Mode::Client).unwrap();
    assert_eq!(fs::read(&p).unwrap(), bad);
    assert_eq!(files(d.path()), ["settings.json"]);
}

#[test]
fn first_install_language_follows_the_preferred_supported_language() {
    for (tags, want) in [
        (&["ko-KR", "en-US"][..], UiLang::Ko),
        (&["ja"], UiLang::Ja),
        (&["zh-Hans-CN"], UiLang::Zh),
        (&["zh_TW.UTF-8"], UiLang::Zh),
        (&["EN-nz"], UiLang::En),
        (&["fr-FR", "ja-JP"], UiLang::Ja),
        (&["fr-FR"], UiLang::En),
        (&[], UiLang::En),
    ] {
        let got = settings::first_supported(tags.iter().map(|t| t.to_string()));
        assert_eq!(got, want, "{tags:?}");
    }
    // 언어를 정한 적 없는 예전 설정 파일은 보던 한국어를 유지한다.
    let d = dir();
    fs::write(settings::path(d.path()), r#"{"closeAction":"quit"}"#).unwrap();
    assert_eq!(settings::load(d.path()).settings.language, UiLang::Ko);
}

#[test]
fn invalid_language_is_preserved_until_save_then_backed_up() {
    let d = dir();
    let p = settings::path(d.path());
    let bad = br#"{"language":"jp"}"#;
    fs::write(&p, bad).unwrap();
    let loaded = settings::load(d.path());
    assert!(loaded.error.is_some());
    assert_eq!(fs::read(&p).unwrap(), bad);
    settings::save(d.path(), &loaded.settings).unwrap();
    let names = files(d.path());
    assert_eq!(names.len(), 2);
    assert!(
        names[1]
            .strip_prefix("settings.json.bad-")
            .unwrap()
            .parse::<i64>()
            .is_ok()
    );
    assert_eq!(fs::read(d.path().join(&names[1])).unwrap(), bad);
    assert_eq!(settings::load(d.path()).settings.language, UiLang::Ko);
}

#[test]
fn missing_file_gives_current_behavior_defaults() {
    let d = dir();
    let Loaded { settings: s, error } = settings::load(d.path());
    assert_eq!(error, None);
    // 언어만 실행하는 PC의 시스템 언어를 따른다.
    let language = s.language;
    assert_eq!(
        s,
        Settings {
            language,
            ..Default::default()
        }
    );
    assert_eq!(s.close_action, CloseAction::Tray);
    assert!(s.reuse_finished);
    assert!(s.auto_approval_popup, "N14: 외부 명령 승인 팝업 기본 켜짐");
    let base = KindNotify {
        sound: true,
        methods: [NotifyMethod::OsToast, NotifyMethod::AppPopup].into(),
        ..Default::default()
    };
    for k in [&s.notify.countdown, &s.notify.interval, &s.notify.alarm] {
        assert_eq!(k, &base);
    }
    assert!(s.extra.is_empty());
    assert!(files(d.path()).is_empty(), "읽기는 파일을 만들지 않음");
}

#[test]
fn partial_file_fills_missing_fields_with_defaults() {
    let d = dir();
    fs::write(
        settings::path(d.path()),
        r#"{"closeAction": "quit", "notify": {"alarm": {"sound": false}, "interval": {"methods": ["banner", "edge_glow"]}}}"#,
    )
    .unwrap();
    let Loaded { settings: s, error } = settings::load(d.path());
    assert_eq!(error, None);
    assert_eq!(s.close_action, CloseAction::Quit);
    assert!(s.reuse_finished, "빠진 필드 = 기본값");
    assert!(s.auto_approval_popup, "빠진 autoApprovalPopup = 기본 true");
    assert!(!s.notify.alarm.sound);
    assert_eq!(s.notify.alarm.methods, KindNotify::default().methods);
    assert!(s.notify.interval.sound);
    assert_eq!(
        s.notify.interval.methods,
        [NotifyMethod::Banner, NotifyMethod::EdgeGlow].into()
    );
    assert_eq!(s.notify.countdown, KindNotify::default());
}

#[test]
fn unknown_top_level_fields_survive_a_save() {
    let d = dir();
    fs::write(
        settings::path(d.path()),
        r#"{"reuseFinished": false, "futureThing": {"a": [1, 2]}, "notify": {"countdown": {"futureKnob": 3}}}"#,
    )
    .unwrap();
    let mut s = settings::load(d.path()).settings;
    assert!(!s.reuse_finished);
    assert_eq!(s.extra.get("futureThing"), Some(&json!({"a": [1, 2]})));
    s.close_action = CloseAction::Quit;
    settings::save(d.path(), &s).unwrap();

    let raw: Value = serde_json::from_slice(&fs::read(settings::path(d.path())).unwrap()).unwrap();
    assert_eq!(
        raw["futureThing"],
        json!({"a": [1, 2]}),
        "최상위 미지 필드 보존"
    );
    assert_eq!(raw["closeAction"], json!("quit"));
    assert_eq!(raw["reuseFinished"], json!(false));
    assert!(
        raw["notify"]["countdown"].get("futureKnob").is_none(),
        "중첩 미지 필드는 무시"
    );
    assert_eq!(settings::load(d.path()).settings, s);
}

#[test]
fn corrupt_file_reports_error_keeps_file_and_backs_it_up_on_save() {
    let d = dir();
    let p = settings::path(d.path());
    let bad = b"{\"closeAction\": \"tray\", oops";
    fs::write(&p, bad).unwrap();
    let Loaded { settings: s, error } = settings::load(d.path());
    assert_eq!(s, Settings::default(), "읽기 실패 = 기본값");
    assert!(error.unwrap().contains("파싱 실패"));
    assert_eq!(fs::read(&p).unwrap(), bad, "load는 파일을 바꾸지 않음");

    settings::save(d.path(), &s).unwrap();
    let names = files(d.path());
    let backup: Vec<_> = names
        .iter()
        .filter(|n| n.starts_with("settings.json.bad-"))
        .collect();
    assert_eq!(backup.len(), 1, "{names:?}");
    assert_eq!(
        fs::read(d.path().join(backup[0])).unwrap(),
        bad,
        "원본 보존"
    );
    assert_eq!(settings::load(d.path()).error, None);
    assert!(!names.iter().any(|n| n.ends_with(".tmp")));
}

#[test]
fn invalid_values_are_errors_not_silent_defaults() {
    for text in [
        r#"{"closeAction": "minimize"}"#,
        r#"{"reuseFinished": "yes"}"#,
        r#"{"autoApprovalPopup": "yes"}"#,
        r#"{"auto_approval_popup": 1}"#,
        r#"{"notify": {"alarm": {"methods": ["siren"]}}}"#,
        r#"[]"#,
    ] {
        let d = dir();
        fs::write(settings::path(d.path()), text).unwrap();
        let l = settings::load(d.path());
        assert!(l.error.is_some(), "{text}");
        assert_eq!(l.settings, Settings::default());
    }
}

#[test]
fn save_is_atomic_roundtrip_with_snake_case_methods() {
    let d = dir();
    let mut s = Settings::default();
    s.notify.countdown.methods = [NotifyMethod::EdgeGlow, NotifyMethod::OsToast].into();
    s.notify.alarm.sound = false;
    settings::save(d.path(), &s).unwrap();
    assert_eq!(
        files(d.path()),
        vec!["settings.json".to_string()],
        "임시 파일 없음"
    );
    let raw: Value = serde_json::from_slice(&fs::read(settings::path(d.path())).unwrap()).unwrap();
    assert_eq!(
        raw["notify"]["countdown"]["methods"],
        json!(["edge_glow", "os_toast"])
    );
    assert_eq!(raw["closeAction"], json!("tray"));
    assert_eq!(settings::load(d.path()).settings, s);
    // 덮어쓰기도 같은 경로.
    s.close_action = CloseAction::Quit;
    settings::save(d.path(), &s).unwrap();
    assert_eq!(
        settings::load(d.path()).settings.close_action,
        CloseAction::Quit
    );
    assert_eq!(files(d.path()), vec!["settings.json".to_string()]);
}

#[test]
fn save_creates_missing_directory_automatically() {
    // N12A-R1-2: Store::open 없이 미존재 KANSEITO_HOME에 settings::save를 직접 호출해도 성공해야 한다.
    let d = dir();
    let nested = d.path().join("new-home").join("nested");
    assert!(!nested.exists());
    let s = Settings {
        close_action: CloseAction::Quit,
        reuse_finished: false,
        ..Default::default()
    };
    settings::save(&nested, &s).unwrap();
    assert!(settings::path(&nested).is_file());
    let loaded = settings::load(&nested);
    assert_eq!(loaded.error, None);
    assert_eq!(loaded.settings, s);
}

// ---- N14: 외부 명령 승인 팝업 토글(`autoApprovalPopup`) ----

#[test]
fn auto_approval_popup_serializes_camel_case_and_defaults_true() {
    let d = dir();
    let s = Settings::default();
    assert!(s.auto_approval_popup);
    settings::save(d.path(), &s).unwrap();
    let raw: Value = serde_json::from_slice(&fs::read(settings::path(d.path())).unwrap()).unwrap();
    assert_eq!(raw["autoApprovalPopup"], json!(true), "정규 키는 camelCase");
    assert!(
        raw.get("auto_approval_popup").is_none(),
        "snake_case로 쓰지 않음"
    );

    // 다른 필드만 있는 이전 파일은 기본 true.
    let d2 = dir();
    fs::write(settings::path(d2.path()), r#"{"closeAction": "tray"}"#).unwrap();
    let l = settings::load(d2.path());
    assert_eq!(l.error, None);
    assert!(l.settings.auto_approval_popup);
}

#[test]
fn auto_approval_popup_loads_canonical_and_snake_case_alias() {
    for text in [
        r#"{"autoApprovalPopup": false}"#,
        r#"{"auto_approval_popup": false}"#,
    ] {
        let d = dir();
        fs::write(settings::path(d.path()), text).unwrap();
        let l = settings::load(d.path());
        assert_eq!(l.error, None, "{text}");
        assert!(!l.settings.auto_approval_popup, "{text}");
        assert!(
            l.settings.extra.is_empty(),
            "별칭 키는 미지 필드(extra)로 새지 않음: {text}"
        );
        // 다시 저장하면 정규 camelCase 키 하나만 남는다.
        settings::save(d.path(), &l.settings).unwrap();
        let raw: Value =
            serde_json::from_slice(&fs::read(settings::path(d.path())).unwrap()).unwrap();
        assert_eq!(raw["autoApprovalPopup"], json!(false), "{text}");
        assert!(raw.get("auto_approval_popup").is_none(), "{text}");
    }
}

#[test]
fn auto_approval_popup_atomic_roundtrip_preserves_unknown_fields() {
    let d = dir();
    fs::write(
        settings::path(d.path()),
        r#"{"closeAction": "quit", "futureThing": {"k": [3]}, "autoApprovalPopup": true}"#,
    )
    .unwrap();
    let mut s = settings::load(d.path()).settings;
    assert!(s.auto_approval_popup);
    s.auto_approval_popup = false;
    settings::save(d.path(), &s).unwrap();
    assert_eq!(
        files(d.path()),
        vec!["settings.json".to_string()],
        "임시 파일 없음(원자적 저장)"
    );
    let raw: Value = serde_json::from_slice(&fs::read(settings::path(d.path())).unwrap()).unwrap();
    assert_eq!(raw["autoApprovalPopup"], json!(false));
    assert_eq!(
        raw["futureThing"],
        json!({"k": [3]}),
        "최상위 미지 필드 보존"
    );
    assert_eq!(raw["closeAction"], json!("quit"));
    let back = settings::load(d.path()).settings;
    assert_eq!(back, s);
    assert!(!back.auto_approval_popup);
}

// ---- 타이머별 오버라이드 + 이전 timers.json 호환 ----

fn spec() -> CommandSpec {
    CommandSpec {
        command: "exit 0".into(),
        cwd: None,
        timeout_secs: 10,
    }
}

/// N12 이전 형식(`notify` 필드 없음) 그대로의 `timers.json`.
fn legacy_timers_json() -> String {
    let h = spec().hash().0;
    format!(
        r#"{{
  "t1": {{
    "title": "old notify",
    "schedule": {{ "countdown": {{ "secs": 60 }} }},
    "command": null,
    "state": {{ "phase": "active", "command": null, "approved": null, "running": 0, "failures": 0, "retryWait": 0, "last": null }},
    "createdAt": "2026-12-10T00:00:00Z",
    "lastDue": null,
    "retryAt": null,
    "approvedAt": null
  }},
  "t2": {{
    "title": "old command",
    "schedule": {{ "interval": {{ "secs": 600 }} }},
    "command": {{ "command": "exit 0", "cwd": null, "timeoutSecs": 10 }},
    "state": {{ "phase": "active", "command": "{h}", "approved": "{h}", "running": 0, "failures": 0, "retryWait": 0, "last": "success" }},
    "createdAt": "2026-12-10T00:00:00Z",
    "lastDue": "2026-12-10T00:10:00Z",
    "retryAt": null,
    "approvedAt": "2026-12-10T00:01:00Z"
  }}
}}"#
    )
}

#[test]
fn legacy_timers_json_loads_unchanged_and_saves_without_notify_key() {
    let d = dir();
    let p = d.path().join("timers.json");
    fs::write(&p, legacy_timers_json()).unwrap();
    let s = Store::open(d.path()).unwrap();
    let now = Timestamp::now();
    let timers = s.list(now).unwrap();
    assert_eq!(timers.len(), 2);
    for t in timers.values() {
        assert!(t.notify.is_empty(), "오버라이드 없음 = 종류 기본값");
    }
    let t2 = &timers["t2"];
    assert_eq!(t2.state.phase, Phase::Active, "강등 없음(승인 유지)");
    assert_eq!(t2.state.approved, Some(spec().hash()));
    assert!(s.history().unwrap().is_empty(), "로드 검증 강등 없음");

    // 다른 필드 변경 후 저장해도 `notify` 키는 생기지 않는다(이전 버전이 읽는 형식 그대로).
    s.pause("t1", now).unwrap();
    let raw: Value = serde_json::from_slice(&fs::read(&p).unwrap()).unwrap();
    for id in ["t1", "t2"] {
        assert!(raw[id].get("notify").is_none(), "{id}");
    }
}

#[test]
fn notify_override_does_not_touch_approval_and_resolves_over_kind_default() {
    let d = dir();
    let s = Store::open(d.path()).unwrap();
    let c = spec();
    let now = Timestamp::now();
    let id = s
        .add("c", Schedule::Interval { secs: 600 }, Some(c.clone()), now)
        .unwrap();
    let approved = s
        .approve(&id, &c.hash(), &now.to_zoned(TimeZone::UTC))
        .unwrap();
    assert_eq!(approved.state.phase, Phase::Active);

    let o = NotifyOverride {
        sound: Some(false),
        methods: Some([NotifyMethod::Banner].into()),
        ..Default::default()
    };
    let t = s.set_notify(&id, o.clone(), now).unwrap();
    assert_eq!(t.notify, o);
    assert_eq!(t.state, approved.state, "상태·승인 해시 그대로");
    assert_eq!(t.approved_at, approved.approved_at);
    assert_eq!(
        t.command.as_ref().map(CommandSpec::hash),
        Some(c.hash()),
        "승인 해시 입력 불변"
    );
    // 다시 로드해도 강등 없음(오버라이드는 로드 검증의 해시 재계산에 들어가지 않음).
    let reloaded = s.get(&id, now).unwrap().unwrap();
    assert_eq!(reloaded.state, approved.state);
    assert_eq!(reloaded.notify, o);
    let raw: Value =
        serde_json::from_slice(&fs::read(d.path().join("timers.json")).unwrap()).unwrap();
    assert_eq!(
        raw[&id]["notify"],
        json!({"sound": false, "methods": ["banner"]})
    );

    // 해석: 오버라이드 항목만 바뀌고 나머지는 종류(interval) 기본값.
    let mut cfg = Settings::default();
    cfg.notify.interval.methods = [NotifyMethod::EdgeGlow].into();
    let eff = cfg.notify_for(&reloaded);
    assert_eq!(
        (eff.sound, eff.methods.clone()),
        (false, [NotifyMethod::Banner].into())
    );
    let half = NotifyOverride {
        sound: Some(false),
        methods: None,
        ..Default::default()
    };
    let t = s.set_notify(&id, half, now).unwrap();
    assert_eq!(cfg.notify_for(&t).methods, [NotifyMethod::EdgeGlow].into());
    let red = NotifyOverride {
        alert: Some(kanseito::settings::AlertStyle {
            tone: kanseito::settings::AlertTone::Code102,
            ..Default::default()
        }),
        ..t.notify
    };
    let saved = s.set_notify(&id, red.clone(), now).unwrap();
    assert_eq!(saved.state, approved.state);
    assert_eq!(saved.approved_at, approved.approved_at);
    assert_eq!(s.get(&id, now).unwrap().unwrap().notify, red);
    // 지우면 키도 사라진다.
    let t = s.set_notify(&id, NotifyOverride::default(), now).unwrap();
    assert_eq!(cfg.notify_for(&t), cfg.notify.interval);
    let raw: Value =
        serde_json::from_slice(&fs::read(d.path().join("timers.json")).unwrap()).unwrap();
    assert!(raw[&id].get("notify").is_none());
}

#[test]
fn alert_presets_preserve_legacy_methods_and_roundtrip_independent_choices() {
    use kanseito::settings::{
        AlertScreen, AlertStyle, AlertTone, KindNotify, NotifyOverride, Volume,
    };
    use serde_json::{from_str, to_string};

    let old: KindNotify = from_str(r#"{"sound":true,"methods":["banner"]}"#).unwrap();
    assert_eq!(old.alert.effective_screen(), AlertScreen::Channels);
    let mut base = old.clone();
    assert_eq!(
        <AlertTone as clap::ValueEnum>::value_variants(),
        &[AlertTone::Ding, AlertTone::Standard, AlertTone::Code102]
    );
    base.alert.tone = from_str(r#""siren""#).unwrap();
    assert_eq!(base.alert.tone, AlertTone::Code102);
    assert_eq!(
        serde_json::to_string(&base.alert.tone).unwrap(),
        r#""code102""#
    );
    assert_eq!(base.alert.effective_screen(), AlertScreen::Red);
    let muted: NotifyOverride = from_str(r#"{"sound":false}"#).unwrap();
    assert!(!muted.resolve(&base).sound);
    assert_eq!(muted.resolve(&base).alert, base.alert);
    let custom: NotifyOverride = from_str(r#"{"methods":["banner"]}"#).unwrap();
    assert_eq!(custom.resolve(&base), old);
    assert_eq!(to_string(&custom).unwrap(), r#"{"methods":["banner"]}"#);
    let mut style = AlertStyle {
        tone: AlertTone::Ding,
        volume: Volume::Low,
        ..Default::default()
    };
    assert_eq!(style.effective_screen(), AlertScreen::Popup);
    for screen in [AlertScreen::Popup, AlertScreen::Red, AlertScreen::Channels] {
        style.screen = screen;
        let ov = NotifyOverride {
            alert: Some(style),
            ..Default::default()
        };
        assert!(!ov.is_empty());
        let saved: NotifyOverride = from_str(&to_string(&ov).unwrap()).unwrap();
        assert_eq!(saved.resolve(&base).alert, style);
        assert_eq!(style.effective_screen(), screen);
    }
}

fn touch(d: &std::path::Path, rel: &str) {
    let p = d.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, b"").unwrap();
}

fn effective(d: &std::path::Path) -> (Mode, Option<String>) {
    settings::effective_mode(d, &settings::load(d))
}

#[test]
fn legacy_settings_infer_the_mode_from_data_files_without_writing() {
    let d = dir();
    let legacy = br#"{"closeAction":"quit","future":{"x":1}}"#;
    let p = settings::path(d.path());
    fs::write(&p, legacy).unwrap();
    let loaded = settings::load(d.path());
    assert_eq!(loaded.error, None);
    assert_eq!(
        loaded.settings.mode, None,
        "명시되지 않은 모드는 저장 모델에 없음"
    );
    assert_eq!(loaded.settings.close_action, CloseAction::Quit);
    assert_eq!(loaded.settings.extra.get("future"), Some(&json!({"x":1})));

    assert_eq!(effective(d.path()), (Mode::Local, None));
    touch(d.path(), "managed.sqlite");
    assert_eq!(effective(d.path()), (Mode::Client, None));
    fs::remove_file(d.path().join("managed.sqlite")).unwrap();
    touch(d.path(), "server/server.sqlite");
    assert_eq!(effective(d.path()), (Mode::Server, None));
    touch(d.path(), "managed.sqlite");
    let (mode, warning) = effective(d.path());
    assert_eq!(mode, Mode::Local, "둘 다 있으면 자동으로 고르지 않음");
    assert!(warning.is_some());

    assert_eq!(
        fs::read(&p).unwrap(),
        legacy,
        "추론은 설정 파일을 쓰지 않음"
    );
    assert_eq!(
        files(d.path()),
        ["managed.sqlite", "server", "settings.json"]
    );
}

#[test]
fn explicit_mode_wins_and_round_trips_with_unknown_fields() {
    let d = dir();
    touch(d.path(), "managed.sqlite");
    touch(d.path(), "server/server.sqlite");
    let p = settings::path(d.path());
    fs::write(&p, r#"{"mode":"client","future":1}"#).unwrap();
    assert_eq!(
        effective(d.path()),
        (Mode::Client, None),
        "명시 값은 경고 없이 이김"
    );
    fs::remove_file(d.path().join("managed.sqlite")).unwrap();
    assert_eq!(effective(d.path()).0, Mode::Client, "파일이 없어도 명시 값");

    let mut s = settings::load(d.path()).settings;
    s.mode = Some(Mode::Server);
    settings::save(d.path(), &s).unwrap();
    let v: Value = serde_json::from_slice(&fs::read(&p).unwrap()).unwrap();
    assert_eq!(v["mode"], "server");
    assert_eq!(v["future"], 1);
    assert_eq!(effective(d.path()), (Mode::Server, None));
}

#[test]
fn unknown_mode_value_is_local_with_error_and_file_untouched_until_save() {
    let d = dir();
    touch(d.path(), "managed.sqlite");
    let p = settings::path(d.path());
    let bad = br#"{"mode":"hybrid","language":"en"}"#;
    fs::write(&p, bad).unwrap();
    let loaded = settings::load(d.path());
    assert!(loaded.error.is_some());
    assert_eq!(
        settings::effective_mode(d.path(), &loaded),
        (Mode::Local, None),
        "managed.sqlite가 있어도 알 수 없는 값은 local"
    );
    assert_eq!(fs::read(&p).unwrap(), bad);
    settings::save(d.path(), &loaded.settings).unwrap();
    let backup = files(d.path())
        .into_iter()
        .find(|n| n.starts_with("settings.json.bad-"))
        .expect("원본은 .bad-<ms>로 보존");
    assert_eq!(fs::read(d.path().join(backup)).unwrap(), bad);
}
