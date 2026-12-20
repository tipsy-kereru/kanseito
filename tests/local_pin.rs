//! 로컬 PIN(계획 §2·§6·§7 2단계) 통합 테스트. 데이터 폴더는 항상 임시 폴더이고 키는 고정 테스트 키다
//! (OS 보호 저장소·사용자 데이터를 쓰지 않는다). 시각은 실제 시계보다 먼 미래로 고정해 잠금 계산과 섞이지 않게 한다.

use std::sync::{Arc, Mutex};

use jiff::civil::time;
use jiff::{SignedDuration, Timestamp, Zoned};
use kanseito::cli::{CliError, svc_fire};
use kanseito::local_pin::{
    self, Draft, Key, MAX_SLOTS, PinError, Verdict, check_pins, occurrences, valid_pin, wait_after,
};
use kanseito::runner::{due, fire};
use kanseito::schedule::Schedule;
use kanseito::scheduler::{Notify, Scheduler};
use kanseito::settings::NotifyOverride;
use kanseito::store::{CommandSpec, Store};
use tempfile::TempDir;

fn store() -> (TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let s = Store::open(dir.path()).unwrap();
    (dir, s)
}

fn key() -> Key {
    Key::from_bytes([7; 32])
}

/// 2030-01-07(월) 17:00 서울.
fn base() -> Zoned {
    "2030-01-07T17:00:00+09:00[Asia/Seoul]".parse().unwrap()
}

fn at(z: &Zoned, s: i64) -> Zoned {
    z.checked_add(SignedDuration::from_secs(s)).unwrap()
}

fn zoned(t: Timestamp, like: &Zoned) -> Zoned {
    t.to_zoned(like.time_zone().clone())
}

fn draft(schedule: Schedule) -> Draft {
    let mut notify = NotifyOverride::default();
    notify.set_message("밥먹어").unwrap();
    Draft {
        title: "저녁 식사".into(),
        schedule,
        notify,
    }
}

fn daily_1800() -> Schedule {
    Schedule::Alarm {
        time: time(18, 0, 0, 0),
        days: (1..=7).collect(),
    }
}

/// 새 보호 타이머: 화면에 보일 회차를 `now`에서 계산해 그대로 넘긴다(GUI와 같은 경로).
fn add(s: &Store, d: Draft, pins: &[&str], now: &Zoned) -> (String, Vec<Timestamp>) {
    let rows = occurrences(&d.preview(now.timestamp()), now, pins.len());
    let id = local_pin::add_timer(s, &key(), d, &rows, pins, now).unwrap();
    (id, rows)
}

fn shown_pending(s: &Store) -> Vec<local_pin::Alert> {
    let list = local_pin::pending(s, Timestamp::now()).unwrap();
    for a in &list {
        local_pin::mark_shown(s, &a.timer, a.at).unwrap();
    }
    local_pin::pending(s, Timestamp::now()).unwrap()
}

fn read(s: &Store, name: &str) -> String {
    std::fs::read_to_string(s.dir().join(name)).unwrap_or_default()
}

#[test]
fn pin_format_is_exactly_four_ascii_digits_and_unique() {
    assert!(valid_pin("0042"));
    for bad in [
        "042",
        "00420",
        " 042",
        "042 ",
        "-042",
        "+042",
        "4a42",
        "０４２２",
        "",
    ] {
        assert!(!valid_pin(bad), "{bad:?}");
    }
    assert_eq!(check_pins(&["0042", "", "1234"]), Ok(()));
    assert_eq!(
        check_pins(&["0042", "1234", "0042"]),
        Err(PinError::Duplicate(2))
    );
    assert_eq!(check_pins(&["0042", "12a4"]), Err(PinError::Format(1)));
}

#[test]
fn wait_grows_per_block_and_caps_at_five_minutes() {
    let w = |f, l| wait_after(f, l).map(|d: SignedDuration| d.as_secs());
    assert_eq!(w(0, 5), None);
    assert_eq!(w(4, 5), None);
    assert_eq!(w(5, 5), Some(30));
    assert_eq!(w(6, 5), None);
    assert_eq!(w(10, 5), Some(60));
    assert_eq!(w(15, 5), Some(120));
    assert_eq!(w(20, 5), Some(240));
    assert_eq!(w(25, 5), Some(300));
    // u32::MAX는 5의 배수다: 넘침 없이 상한.
    assert_eq!(w(u32::MAX, 5), Some(300));
    assert_eq!(w(10, 10), Some(30));
}

#[test]
fn occurrences_are_future_local_dates_and_one_for_one_shot() {
    let now = base();
    let d = draft(daily_1800());
    let rows = occurrences(&d.preview(now.timestamp()), &now, 3);
    let want: Vec<Timestamp> = [
        "2030-01-07T09:00:00Z",
        "2030-01-08T09:00:00Z",
        "2030-01-09T09:00:00Z",
    ]
    .iter()
    .map(|s| s.parse().unwrap())
    .collect();
    assert_eq!(rows, want);
    // 18:00 직후에 열면 오늘이 아니라 내일부터.
    let late = at(&now, 3601);
    assert_eq!(
        occurrences(&d.preview(late.timestamp()), &late, 1)[0],
        want[1]
    );
    let once = draft(Schedule::Countdown { secs: 600 });
    assert_eq!(
        occurrences(&once.preview(now.timestamp()), &now, 5).len(),
        1
    );
    assert_eq!(
        occurrences(&once.preview(now.timestamp()), &now, MAX_SLOTS).len(),
        1
    );
}

#[test]
fn due_opens_pin_occurrence_without_notice_and_only_the_right_pin_closes_it() {
    let (_d, s) = store();
    let now = base();
    let (id, rows) = add(&s, draft(daily_1800()), &["0042", "1234", "9876"], &now);
    // 비밀은 타이머 저장·장부·기록 어디에도 원문으로 남지 않는다.
    for file in ["timers.json", local_pin::FILE] {
        let text = read(&s, file);
        for pin in ["0042", "1234", "9876"] {
            assert!(!text.contains(&format!("\"{pin}\"")), "{file} has {pin}");
        }
    }
    assert!(!read(&s, "timers.json").contains("tag"));

    // 앱 스케줄러 한 박자: 보호 타이머는 일반 알림(Notice)·fire 스레드로 가지 않는다.
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = seen.clone();
    let notify: Notify = Arc::new(move |n| sink.lock().unwrap().push(n));
    let first = zoned(rows[0], &now);
    Scheduler::new(s.clone(), notify).tick(&at(&first, 1));
    assert!(seen.lock().unwrap().is_empty());

    let list = local_pin::pending(&s, Timestamp::now()).unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!((list[0].timer.as_str(), list[0].at), (id.as_str(), rows[0]));
    assert_eq!(list[0].message.as_deref(), Some("밥먹어"));
    assert!(!list[0].shown);
    // 표시 전에는 정답도 닫지 못한다(Lean receipt: queued에서 validPin 불변).
    assert!(local_pin::verify(&s, &key(), &id, rows[0], "0042").is_err());
    local_pin::mark_shown(&s, &id, rows[0]).unwrap();
    // 다른 회차의 PIN은 이 회차를 닫지 못한다.
    assert_eq!(
        local_pin::verify(&s, &key(), &id, rows[0], "1234").unwrap(),
        Verdict::Wrong { left: 4 }
    );
    // 같은 박자를 다시 돌려도 같은 회차를 다시 열지 않는다.
    assert!(due(&s, &at(&first, 2)).unwrap().is_empty());
    assert_eq!(local_pin::pending(&s, Timestamp::now()).unwrap().len(), 1);
    assert_eq!(
        local_pin::verify(&s, &key(), &id, rows[0], "0042").unwrap(),
        Verdict::Confirmed { remaining: 2 }
    );
    // 단일 소비: 닫힌 회차는 다시 확인할 수 없다.
    assert!(local_pin::verify(&s, &key(), &id, rows[0], "0042").is_err());
    assert!(local_pin::pending(&s, Timestamp::now()).unwrap().is_empty());
    assert!(read(&s, local_pin::LOG).contains("confirmed_by_local_pin"));
    // 다른 키로는 같은 PIN도 맞지 않는다(태그는 키·타이머·회차에 묶임).
    let second = zoned(rows[1], &now);
    due(&s, &at(&second, 1)).unwrap();
    local_pin::mark_shown(&s, &id, rows[1]).unwrap();
    let other = Key::from_bytes([8; 32]);
    assert_eq!(
        local_pin::verify(&s, &other, &id, rows[1], "1234").unwrap(),
        Verdict::Wrong { left: 4 }
    );
}

#[test]
fn wrong_attempts_lock_per_occurrence_and_survive_restart() {
    let dir = tempfile::tempdir().unwrap();
    let now = base();
    let (id, rows) = {
        let s = Store::open(dir.path()).unwrap();
        let (id, rows) = add(&s, draft(Schedule::Countdown { secs: 60 }), &["5555"], &now);
        due(&s, &at(&now, 61)).unwrap();
        shown_pending(&s);
        for left in [4, 3, 2, 1] {
            assert_eq!(
                local_pin::verify(&s, &key(), &id, rows[0], "0000").unwrap(),
                Verdict::Wrong { left }
            );
        }
        assert!(matches!(
            local_pin::verify(&s, &key(), &id, rows[0], "0000").unwrap(),
            Verdict::Locked { .. }
        ));
        (id, rows)
    };
    // 재시작(새 Store) 뒤에도 잠금이 남고, 정답도 판정하지 않는다.
    let s = Store::open(dir.path()).unwrap();
    let list = local_pin::pending(&s, Timestamp::now()).unwrap();
    let until = list[0].locked_until.expect("잠금 유지");
    let wait = until.duration_since(Timestamp::now()).as_secs();
    assert!((1..=30).contains(&wait), "{wait}");
    assert_eq!(
        local_pin::verify(&s, &key(), &id, rows[0], "5555").unwrap(),
        Verdict::Locked { until }
    );
    assert_eq!(local_pin::pending(&s, Timestamp::now()).unwrap().len(), 1);
}

#[test]
fn device_wide_limit_locks_other_occurrences() {
    let (_d, s) = store();
    let now = base();
    let mut open = Vec::new();
    for pin in ["1111", "2222", "3333"] {
        let (id, rows) = add(&s, draft(Schedule::Countdown { secs: 60 }), &[pin], &now);
        open.push((id, rows[0]));
    }
    due(&s, &at(&now, 61)).unwrap();
    assert_eq!(shown_pending(&s).len(), 3);
    // 회차 A·B에 4번씩(각 회차 한도 5 미만), C에 2번 = 기기 합산 10.
    for (i, n) in [(0, 4), (1, 4), (2, 1)] {
        for _ in 0..n {
            let (id, slot) = &open[i];
            assert!(matches!(
                local_pin::verify(&s, &key(), id, *slot, "9999").unwrap(),
                Verdict::Wrong { .. }
            ));
        }
    }
    let (id, slot) = &open[2];
    assert!(matches!(
        local_pin::verify(&s, &key(), id, *slot, "9999").unwrap(),
        Verdict::Locked { .. }
    ));
    // 기기 잠금은 다른 회차의 정답도 막는다.
    let (id, slot) = &open[0];
    assert!(matches!(
        local_pin::verify(&s, &key(), id, *slot, "1111").unwrap(),
        Verdict::Locked { .. }
    ));
    assert!(
        local_pin::pending(&s, Timestamp::now())
            .unwrap()
            .iter()
            .all(|a| a.locked_until.is_some())
    );
}

#[test]
fn last_pin_holds_next_occurrence_until_refill_from_future() {
    let (_d, s) = store();
    let now = base();
    let (id, rows) = add(&s, draft(Schedule::Interval { secs: 600 }), &["4321"], &now);
    assert_eq!(rows, vec![at(&now, 600).timestamp()]);
    due(&s, &at(&now, 601)).unwrap();
    shown_pending(&s);
    assert_eq!(
        local_pin::verify(&s, &key(), &id, rows[0], "4321").unwrap(),
        Verdict::Confirmed { remaining: 0 }
    );
    // PIN이 없는 회차는 울리지 않는다(일반 확인으로 낮추지 않음).
    assert!(due(&s, &at(&now, 1201)).unwrap().is_empty());
    assert!(local_pin::pending(&s, Timestamp::now()).unwrap().is_empty());
    // 보충은 지금 뒤의 회차부터. 직전 PIN은 다시 쓸 수 없다.
    let later = at(&now, 1300);
    let t = s.get(&id, later.timestamp()).unwrap().unwrap();
    let visible = |t: &kanseito::store::Timer| {
        kanseito::cli::view_json(&id, t, &later, &Default::default()).unwrap()["nextDue"].clone()
    };
    assert!(visible(&t).is_null());
    assert!(visible(&kanseito::cli::svc_list(&s, &later).unwrap()[&id]).is_null());
    let next = occurrences(&t, &later, 2);
    assert_eq!(
        next,
        vec![at(&now, 1800).timestamp(), at(&now, 2400).timestamp()]
    );
    let dup = local_pin::assign(&s, &key(), &id, &next, &["4321", "8765"], &later).unwrap_err();
    assert_eq!(
        dup.downcast_ref::<PinError>(),
        Some(&PinError::Duplicate(0))
    );
    let armed = local_pin::assign(&s, &key(), &id, &next, &["1357", "8765"], &later).unwrap();
    assert_eq!(armed.slots, next);
    assert_eq!(
        visible(&kanseito::cli::svc_list(&s, &later).unwrap()[&id]),
        serde_json::json!(next[0])
    );
    due(&s, &at(&now, 1801)).unwrap();
    let list = shown_pending(&s);
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].at, next[0]);
    assert_eq!(
        local_pin::verify(&s, &key(), &id, next[0], "1357").unwrap(),
        Verdict::Confirmed { remaining: 1 }
    );
}

#[test]
fn missed_occurrence_keeps_its_own_date_pin() {
    let (_d, s) = store();
    let now = base();
    let (id, rows) = add(&s, draft(daily_1800()), &["1111", "2222", "3333"], &now);
    // 앱이 꺼져 첫 회차를 놓치고 둘째 날 19:00에 켜짐: 가장 최근 회차(둘째)만 늦게, 그 날짜의 PIN으로.
    let back = at(&zoned(rows[1], &now), 3600);
    assert!(due(&s, &back).unwrap().is_empty());
    let list = shown_pending(&s);
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].at, rows[1]);
    assert_eq!(
        local_pin::verify(&s, &key(), &id, rows[1], "1111").unwrap(),
        Verdict::Wrong { left: 4 }
    );
    assert_eq!(
        local_pin::verify(&s, &key(), &id, rows[1], "2222").unwrap(),
        Verdict::Confirmed { remaining: 1 }
    );
    let armed = local_pin::armed(&s, &id, back.timestamp())
        .unwrap()
        .unwrap();
    assert_eq!(armed.slots, vec![rows[2]]);
}

#[test]
fn edit_future_keeps_blank_rows_rejects_reuse_gap_and_stale_dates() {
    let (_d, s) = store();
    let now = base();
    let (id, rows) = add(&s, draft(daily_1800()), &["1111", "2222"], &now);
    let rows3 = occurrences(&s.get(&id, now.timestamp()).unwrap().unwrap(), &now, 3);
    assert_eq!(rows3[..2], rows[..]);
    let e = local_pin::assign(&s, &key(), &id, &rows, &["", "", "3333"], &now).unwrap_err();
    assert_eq!(e.downcast_ref::<PinError>(), Some(&PinError::Stale));
    // 빈 칸은 기존 유지, 셋째 추가. 셋째에 첫째 PIN을 쓰면 거부.
    let e = local_pin::assign(&s, &key(), &id, &rows3, &["", "", "1111"], &now).unwrap_err();
    assert_eq!(e.downcast_ref::<PinError>(), Some(&PinError::Duplicate(2)));
    let armed = local_pin::assign(&s, &key(), &id, &rows3, &["", "", "3333"], &now).unwrap();
    assert_eq!(armed.slots, rows3);
    // 비어 있는 회차 뒤 입력은 거부.
    let rows5 = occurrences(&s.get(&id, now.timestamp()).unwrap().unwrap(), &now, 5);
    let e =
        local_pin::assign(&s, &key(), &id, &rows5, &["", "", "", "", "5555"], &now).unwrap_err();
    assert_eq!(e.downcast_ref::<PinError>(), Some(&PinError::Gap(4)));
    // 하루 지난 화면(첫 행이 이미 지남)은 위치가 어긋나므로 거부.
    let tomorrow = at(&zoned(rows[0], &now), 60);
    let e = local_pin::assign(&s, &key(), &id, &rows3, &["", "", ""], &tomorrow).unwrap_err();
    assert_eq!(e.downcast_ref::<PinError>(), Some(&PinError::Stale));
    // 기존 행은 그대로 확인된다.
    due(&s, &at(&zoned(rows[0], &now), 1)).unwrap();
    shown_pending(&s);
    assert_eq!(
        local_pin::verify(&s, &key(), &id, rows[0], "1111").unwrap(),
        Verdict::Confirmed { remaining: 2 }
    );
}

#[test]
fn fire_command_and_plain_reuse_are_refused_and_reuse_needs_new_pin() {
    let (_d, s) = store();
    let now = base();
    let (id, rows) = add(&s, draft(Schedule::Countdown { secs: 30 }), &["1111"], &now);
    // 창 없이 회차를 소비하는 경로는 모두 거부(CLI는 상태 오류 exit 2).
    assert!(fire(&s, &id).unwrap_err().to_string().contains("fire"));
    match svc_fire(&s, &id) {
        Err(e @ CliError::State(_)) => assert_eq!(e.code(), 2),
        Err(e) => panic!("{e:?}"),
        Ok(_) => panic!("보호 타이머가 fire로 소비됨"),
    }
    let spec = CommandSpec {
        command: "exit 0".into(),
        cwd: None,
        timeout_secs: 10,
    };
    assert_eq!(
        s.set_command(&id, spec, now.timestamp())
            .unwrap_err()
            .to_string(),
        local_pin::ERR_COMMAND
    );
    assert!(
        s.get(&id, now.timestamp())
            .unwrap()
            .unwrap()
            .command
            .is_none()
    );

    due(&s, &at(&now, 31)).unwrap();
    shown_pending(&s);
    assert_eq!(
        local_pin::verify(&s, &key(), &id, rows[0], "1111").unwrap(),
        Verdict::Confirmed { remaining: 0 }
    );
    let later = at(&now, 120);
    assert_eq!(
        s.reuse(&id, &later).unwrap_err().to_string(),
        local_pin::ERR_REUSE
    );
    let t = s.get(&id, later.timestamp()).unwrap().unwrap();
    let mut probe = t.clone();
    probe.created_at = later.timestamp();
    probe.last_due = None;
    let next = occurrences(&probe, &later, 1);
    let e = local_pin::reuse(&s, &key(), &id, &next, &["2468", "3579"], &later).unwrap_err();
    assert_eq!(e.downcast_ref::<PinError>(), Some(&PinError::Stale));
    let e = local_pin::reuse(&s, &key(), &id, &next, &["1111"], &later).unwrap_err();
    assert_eq!(e.downcast_ref::<PinError>(), Some(&PinError::Duplicate(0)));
    // 실패한 재사용은 타이머를 바꾸지 않는다.
    assert_eq!(s.get(&id, later.timestamp()).unwrap().unwrap(), t);
    let reused = local_pin::reuse(&s, &key(), &id, &next, &["2468"], &later).unwrap();
    assert_eq!(reused.created_at, later.timestamp());
    due(&s, &at(&later, 31)).unwrap();
    shown_pending(&s);
    assert_eq!(
        local_pin::verify(&s, &key(), &id, next[0], "2468").unwrap(),
        Verdict::Confirmed { remaining: 0 }
    );
}

#[test]
fn delete_keeps_open_confirmation_and_mute_survives_restart() {
    let dir = tempfile::tempdir().unwrap();
    let now = base();
    let (id, rows) = {
        let s = Store::open(dir.path()).unwrap();
        let (id, rows) = add(&s, draft(daily_1800()), &["1111", "2222"], &now);
        due(&s, &at(&zoned(rows[0], &now), 1)).unwrap();
        shown_pending(&s);
        local_pin::set_muted(&s, &id, rows[0], true).unwrap();
        assert!(s.remove(&id, now.timestamp()).unwrap());
        assert!(!local_pin::guarded(&s, &id).unwrap());
        (id, rows)
    };
    let s = Store::open(dir.path()).unwrap();
    let list = local_pin::pending(&s, Timestamp::now()).unwrap();
    assert_eq!(list.len(), 1);
    assert!(list[0].muted && list[0].shown);
    assert_eq!(list[0].title, "저녁 식사");
    // 남은 회차는 지워져 더 울리지 않는다.
    assert!(due(&s, &at(&zoned(rows[1], &now), 1)).unwrap().is_empty());
    assert_eq!(local_pin::pending(&s, Timestamp::now()).unwrap().len(), 1);
    assert_eq!(
        local_pin::verify(&s, &key(), &id, rows[0], "1111").unwrap(),
        Verdict::Confirmed { remaining: 0 }
    );
}

#[test]
fn ineligible_schedules_and_empty_setups_are_rejected() {
    let (_d, s) = store();
    let now = base();
    let fast = draft(Schedule::Interval { secs: 30 });
    let rows = occurrences(&fast.preview(now.timestamp()), &now, 1);
    let e = local_pin::add_timer(&s, &key(), fast, &rows, &["1111"], &now).unwrap_err();
    assert_eq!(e.downcast_ref::<PinError>(), Some(&PinError::Ineligible));
    let d = draft(daily_1800());
    let rows = occurrences(&d.preview(now.timestamp()), &now, 2);
    let e = local_pin::add_timer(&s, &key(), d.clone(), &rows[..1], &["1234", "5678"], &now)
        .unwrap_err();
    assert_eq!(e.downcast_ref::<PinError>(), Some(&PinError::Stale));
    let e = local_pin::add_timer(&s, &key(), d, &rows, &["", ""], &now).unwrap_err();
    assert_eq!(e.downcast_ref::<PinError>(), Some(&PinError::Empty));
    // 거부된 등록은 타이머를 남기지 않는다.
    assert!(s.list(now.timestamp()).unwrap().is_empty());
    // 일반 타이머는 그대로다: 보호 대상이 아니고 fire로 알린다.
    let plain = s
        .add(
            "물",
            Schedule::Countdown { secs: 60 },
            None,
            now.timestamp(),
        )
        .unwrap();
    assert!(!local_pin::guarded(&s, &plain).unwrap());
    assert_eq!(due(&s, &at(&now, 61)).unwrap(), vec![plain]);
}

#[test]
fn far_future_lock_from_clock_rollback_is_cut_to_five_minutes() {
    let (_d, s) = store();
    let now = base();
    let (id, rows) = add(&s, draft(Schedule::Countdown { secs: 60 }), &["1212"], &now);
    due(&s, &at(&now, 61)).unwrap();
    shown_pending(&s);
    // 시계가 크게 뒤로 간 것과 같다: 저장된 대기가 아주 먼 미래.
    let path = s.dir().join(local_pin::FILE);
    let mut book: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    book["open"][0]["retryAt"] = serde_json::json!("2100-01-01T00:00:00Z");
    std::fs::write(&path, serde_json::to_vec(&book).unwrap()).unwrap();
    let Verdict::Locked { until } = local_pin::verify(&s, &key(), &id, rows[0], "1212").unwrap()
    else {
        panic!("잠금이어야 함");
    };
    let wait = until.duration_since(Timestamp::now()).as_secs();
    assert!((0..=300).contains(&wait), "{wait}");
    let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_ne!(saved["open"][0]["retryAt"], "2100-01-01T00:00:00Z");
}
