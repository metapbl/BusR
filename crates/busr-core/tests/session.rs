//! 작업 스레드 (계획 2 작업 3): 가짜 서버·가짜 시계로 기록 시작·중지·예약·깨어남·노선 준비를 확인한다.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::thread;

use busr_core::analyze::RouteRules;
use busr_core::api::{Client, TIMEOUT};
use busr_core::corp::{self, CorpError};
use busr_core::judge::Event;
use busr_core::search::{RouteRow, SearchError};
use busr_core::session::{Command, Download, Session, Settings, Update};
use busr_core::xlsx::read_done;
use calamine::{Reader, Xlsx, open_workbook};
use chrono::{NaiveDate, NaiveDateTime, TimeDelta};

/// 경로 끝(예: `getBusPosByRtid`)마다 정해 둔 응답을 주는 서버. 없는 경로는 "결과 없음", `FAIL`이면 HTTP 500.
/// 노선 검색은 `getBusRouteList?{검색어}`, 노선마다 다른 응답은 `{경로 끝}?{노선 ID}`로 따로 정한다. 받은 요청 경로를 남긴다.
#[derive(Clone, Default)]
struct Server {
    base: String,
    answers: Arc<Mutex<HashMap<String, String>>>,
    seen: Arc<Mutex<Vec<String>>>,
}

const FAIL: &str = "FAIL";

impl Server {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("시험 서버");
        let server = Self {
            base: format!(
                "http://{}/api/rest",
                listener.local_addr().expect("시험 서버")
            ),
            ..Self::default()
        };
        let s = server.clone();
        thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.expect("시험 서버");
                let mut head = Vec::new();
                let mut byte = [0; 1];
                while !head.ends_with(b"\r\n\r\n")
                    && stream.read(&mut byte).expect("시험 서버") == 1
                {
                    head.push(byte[0]);
                }
                let line = String::from_utf8_lossy(&head);
                let target = line.split(' ').nth(1).unwrap_or_default();
                let (path, query) = target.split_once('?').unwrap_or((target, ""));
                let name = path.rsplit('/').next().unwrap_or_default().to_owned();
                s.seen.lock().expect("시험 서버").push(name.clone());
                let search = query
                    .split('&')
                    .find_map(|kv| {
                        kv.strip_prefix("strSrch=")
                            .or_else(|| kv.strip_prefix("busRouteId="))
                    })
                    .map(|q| format!("{name}?{q}"));
                let answers = s.answers.lock().expect("시험 서버");
                let body = search
                    .and_then(|k| answers.get(&k))
                    .or_else(|| answers.get(&name))
                    .cloned()
                    .unwrap_or_else(no_data);
                drop(answers);
                let status = if body == FAIL { 500 } else { 200 };
                let head = format!(
                    "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                stream.write_all(head.as_bytes()).expect("시험 서버");
                stream.write_all(body.as_bytes()).expect("시험 서버");
            }
        });
        server
    }

    fn answer(&self, key: &str, body: String) {
        self.answers
            .lock()
            .expect("시험 서버")
            .insert(key.to_owned(), body);
    }

    /// 지금까지 받은 요청 중 이 경로 끝의 수
    fn count(&self, name: &str) -> usize {
        let seen = self.seen.lock().expect("시험 서버");
        seen.iter().filter(|n| *n == name).count()
    }
}

fn no_data() -> String {
    "<ServiceResult><msgHeader><headerCd>4</headerCd><headerMsg>결과가 없습니다.</headerMsg></msgHeader><msgBody/></ServiceResult>".into()
}

fn ok(items: &[Vec<(&str, &str)>]) -> String {
    let body = items
        .iter()
        .map(|fields| {
            let inner = fields
                .iter()
                .map(|(k, v)| format!("<{k}>{v}</{k}>"))
                .collect::<Vec<_>>()
                .concat();
            format!("<itemList>{inner}</itemList>")
        })
        .collect::<Vec<_>>()
        .concat();
    format!(
        "<ServiceResult><msgHeader><headerCd>0</headerCd><headerMsg>정상</headerMsg></msgHeader><msgBody>{body}</msgBody></ServiceResult>"
    )
}

fn at(h: u32, m: u32) -> NaiveDateTime {
    NaiveDate::from_ymd_opt(2026, 12, 9)
        .expect("시각")
        .and_hms_opt(h, m, 0)
        .expect("시각")
}

/// 노선 R1("가") 하나: 정류소 3개, 04:30~23:00. 버스 위치는 `bus`면 서울1이 2번째 정류소에.
fn one_route(server: &Server, bus: bool) {
    server.answer(
        "getStaionByRoute",
        ok(&[
            vec![
                ("seq", "1"),
                ("station", "ST1"),
                ("stationNm", "A"),
                ("arsId", "01001"),
            ],
            vec![
                ("seq", "2"),
                ("station", "ST2"),
                ("stationNm", "B"),
                ("arsId", "01002"),
            ],
            vec![
                ("seq", "3"),
                ("station", "ST3"),
                ("stationNm", "C"),
                ("arsId", "01003"),
            ],
        ]),
    );
    server.answer(
        "getRouteInfo",
        ok(&[vec![
            ("firstBusTm", "20261209043000"),
            ("lastBusTm", "20261209230000"),
        ]]),
    );
    if bus {
        server.answer(
            "getBusPosByRtid",
            ok(&[vec![
                ("plainNo", "서울1"),
                ("lastStnId", "ST1"),
                ("lastStTm", "5"),
                ("dataTm", ""),
            ]]),
        );
    }
}

/// 시험 하나의 세션: 가짜 시계(바꿀 수 있음), 알림 받는 곳, 임시 폴더.
struct Rig {
    session: Session,
    clock: Arc<Mutex<NaiveDateTime>>,
    updates: Receiver<Update>,
    dir: PathBuf,
}

impl Rig {
    fn new(server: &Server, name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("busr_session_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("임시 폴더");
        let clock = Arc::new(Mutex::new(at(10, 0)));
        let c = Arc::clone(&clock);
        let (tx, updates) = mpsc::channel();
        let session = Session::new(
            Client::new(&server.base, "KEY1", "", TIMEOUT),
            Settings {
                dir: dir.clone(),
                program: "Seoul_Bus_Drive_Recorder 시험".into(),
                interval: 25,
                source_sheet: false,
                rules: RouteRules::new(),
            },
            Box::new(move || *c.lock().expect("시계")),
            Box::new(move |u| tx.send(u).expect("알림")),
        );
        Self {
            session,
            clock,
            updates,
            dir,
        }
    }

    fn set(&self, t: NaiveDateTime) {
        *self.clock.lock().expect("시계") = t;
    }

    fn advance(&self, d: TimeDelta) {
        *self.clock.lock().expect("시계") += d;
    }

    fn take(&self) -> Vec<Update> {
        self.updates.try_iter().collect()
    }

    /// 노선 준비 후 기록 시작, 실시간 파일 경로
    fn start(&mut self) -> PathBuf {
        self.session
            .command(Command::LoadRoutes(vec![("R1".into(), "가".into())]));
        self.session.command(Command::Start);
        let path = self
            .take()
            .into_iter()
            .find_map(started_path)
            .expect("기록 시작");
        assert!(path.exists(), "시작 때 실시간 파일을 만든다");
        path
    }
}

fn started_path(u: Update) -> Option<PathBuf> {
    if let Update::Started { path, .. } = u {
        Some(path)
    } else {
        None
    }
}

fn started(updates: &[Update]) -> usize {
    updates
        .iter()
        .filter(|u| matches!(u, Update::Started { .. }))
        .count()
}

fn rows(path: &Path) -> usize {
    read_done(path).expect("실시간 파일").0.len()
}

#[test]
fn scheduled_start_starts_without_asking() {
    let server = Server::start();
    one_route(&server, false);
    let mut rig = Rig::new(&server, "sched_start");
    rig.session
        .command(Command::LoadRoutes(vec![("R1".into(), "가".into())]));
    rig.session
        .command(Command::ScheduleStart(Some(at(10, 30))));
    rig.take();
    rig.set(at(10, 29));
    rig.session.poll();
    assert_eq!(started(&rig.take()), 0);
    rig.set(at(10, 30));
    rig.session.poll();
    let updates = rig.take();
    assert!(matches!(
        updates[0],
        Update::ScheduleReached {
            start: true,
            applied: true
        }
    ));
    // 시작 알림은 한 번 (화면은 이때 절전 안내를 찍는다)
    assert_eq!(started(&updates), 1);
    rig.advance(TimeDelta::seconds(25));
    rig.session.poll();
    assert_eq!(started(&rig.take()), 0);
    // 이미 기록 중이면 예약만 풀린다
    rig.session.command(Command::ScheduleStart(Some(at(10, 1))));
    rig.set(at(10, 1));
    rig.session.poll();
    assert!(matches!(
        rig.take()[0],
        Update::ScheduleReached {
            start: true,
            applied: false
        }
    ));
}

#[test]
fn scheduled_stop_saves_then_stops() {
    let server = Server::start();
    one_route(&server, true);
    let mut rig = Rig::new(&server, "sched_stop");
    let live = rig.start();
    rig.session.command(Command::ScheduleStop(Some(at(10, 1))));
    rig.session.poll(); // 첫 갱신: 서울1 운행시작
    assert_eq!(rows(&live), 1);
    rig.take();
    let pos = server.count("getBusPosByRtid");
    rig.set(at(10, 1));
    rig.session.poll();
    let updates = rig.take();
    assert!(matches!(
        updates[0],
        Update::ScheduleReached {
            start: false,
            applied: true
        }
    ));
    assert!(updates.iter().any(|u| matches!(u, Update::Stopped)));
    // 멈췄으니 더 부르지 않는다
    rig.advance(TimeDelta::minutes(5));
    rig.session.poll();
    assert_eq!(server.count("getBusPosByRtid"), pos);
    assert_eq!(rows(&live), 1);
}

#[test]
fn stop_saves_records_that_failed_to_save() {
    let server = Server::start();
    one_route(&server, true);
    let mut rig = Rig::new(&server, "stop_unsaved");
    let live = rig.start();
    // 실시간 파일 자리를 폴더로 막아 자동 저장을 실패시킨다
    std::fs::remove_file(&live).expect("실시간 파일");
    std::fs::create_dir(&live).expect("막기");
    rig.session.poll();
    let updates = rig.take();
    assert!(
        updates.iter().any(|u| matches!(u, Update::SaveFailed(_))),
        "{updates:?}"
    );
    std::fs::remove_dir(&live).expect("막기");
    rig.session.command(Command::Stop);
    // 운행 중인 서울1은 도착 누락이 아니다 (DBR D119)
    assert!(matches!(rig.take()[..], [Update::Stopped]));
    assert_eq!(rows(&live), 1, "저장 못 한 기록을 중지 때 저장");
}

#[test]
fn refresh_tells_when_it_ran_and_when_next() {
    // 화면 상태 줄(DBR D083)이 마지막 갱신·다음 갱신 시각을 보이게 갱신마다 알린다
    let server = Server::start();
    one_route(&server, false);
    let mut rig = Rig::new(&server, "refreshed");
    rig.start();
    rig.take();
    rig.session.poll();
    let updates = rig.take();
    let Some(Update::Refreshed { at, next, resume }) = updates
        .iter()
        .find(|u| matches!(u, Update::Refreshed { .. }))
    else {
        panic!("{updates:?}");
    };
    assert_eq!(*next - *at, TimeDelta::seconds(25));
    assert_eq!(*resume, None, "운행 중");
}

#[test]
fn wake_logs_gap_refreshes_now_and_runs_missed_schedule() {
    let server = Server::start();
    one_route(&server, false);
    let mut rig = Rig::new(&server, "wake");
    rig.start();
    rig.session.poll();
    rig.take();
    // 주기+60초 안은 깨어남이 아니다
    rig.advance(TimeDelta::seconds(25 + 60));
    rig.session.poll();
    assert!(!rig.take().iter().any(|u| matches!(u, Update::Woke { .. })));
    // 40분 잠듦: 공백 알림, 바로 조회
    let pos = server.count("getBusPosByRtid");
    rig.advance(TimeDelta::minutes(40));
    rig.session.poll();
    assert!(matches!(rig.take()[0], Update::Woke { minutes: 40 }));
    assert_eq!(server.count("getBusPosByRtid"), pos + 1);
    // 잠든 사이 지난 중지 예약은 깨어나자마자
    rig.session.command(Command::ScheduleStop(Some(at(12, 0))));
    rig.set(at(13, 0));
    rig.session.poll();
    let updates = rig.take();
    assert!(matches!(updates[0], Update::Woke { .. }), "{updates:?}");
    assert!(matches!(
        updates[1],
        Update::ScheduleReached {
            start: false,
            applied: true
        }
    ));
    assert!(matches!(updates[2], Update::Stopped));
}

#[test]
fn routes_load_from_saved_ids_in_saved_order() {
    let server = Server::start();
    let mut rig = Rig::new(&server, "saved_order");
    // 고른 순서 그대로, 노선 검색 없이 (D014)
    let saved = vec![
        ("R2".to_owned(), "나".to_owned()),
        ("R1".into(), "가".into()),
    ];
    rig.session.command(Command::LoadRoutes(saved.clone()));
    let Some(Update::RoutesReady { selected, .. }) = rig.take().pop() else {
        panic!("노선 준비");
    };
    assert_eq!(selected, saved);
    assert_eq!(server.count("getBusRouteList"), 0);
}

#[test]
fn three_routes_record_into_one_file_with_a_tab_each() {
    let server = Server::start();
    one_route(&server, true);
    // 노선마다 종류가 다르다: 파일 이름 태그는 첫 노선(고른 순서)의 종류·번호 + `_외2` (D012)
    for (id, rtype) in [("R650", "3"), ("R9401", "6"), ("R6630", "4")] {
        server.answer(
            &format!("getRouteInfo?{id}"),
            ok(&[vec![
                ("firstBusTm", "20261209043000"),
                ("lastBusTm", "20261209230000"),
                ("routeType", rtype),
            ]]),
        );
    }
    let mut rig = Rig::new(&server, "three_routes");
    let routes = [("R650", "650"), ("R9401", "9401"), ("R6630", "6630")];
    let routes: Vec<(String, String)> = routes
        .iter()
        .map(|(i, n)| ((*i).to_owned(), (*n).to_owned()))
        .collect();
    rig.session.command(Command::LoadRoutes(routes));
    rig.session.command(Command::Start);
    let live = rig
        .take()
        .into_iter()
        .find_map(started_path)
        .expect("기록 시작");
    assert_eq!(
        live.file_name().and_then(|n| n.to_str()),
        Some("운행기록_간선_650_외2_20261209_100000.xlsx")
    );
    rig.session.poll();
    assert_eq!(rows(&live), 3, "세 노선의 출발이 한 파일에");
    // 다음 날 03:00이 지나면 `_완료`로 바뀌고 노선마다 분석 탭이 생긴다
    rig.set(at(10, 0) + TimeDelta::hours(17) + TimeDelta::minutes(1));
    rig.session.poll();
    let done = rig
        .take()
        .into_iter()
        .find_map(|u| {
            if let Update::Completed { done, .. } = u {
                Some(done)
            } else {
                None
            }
        })
        .expect("완료 전환");
    assert_eq!(
        done.file_name().and_then(|n| n.to_str()),
        Some("운행기록_간선_650_외2_20261209_완료.xlsx")
    );
    let tabs: Xlsx<_> = open_workbook(&done).expect("완료 파일");
    let tabs = tabs.sheet_names();
    assert!(
        ["650", "9401", "6630"]
            .iter()
            .all(|t| tabs.iter().any(|n| n == t)),
        "{tabs:?}"
    );
}

#[test]
fn start_needs_ready_routes() {
    let server = Server::start();
    one_route(&server, false);
    let mut rig = Rig::new(&server, "not_ready");
    rig.session.command(Command::Start);
    assert!(matches!(rig.take()[..], [Update::NotReady]));
    rig.session.command(Command::LoadRoutes(Vec::new()));
    rig.take();
    rig.session.command(Command::Start);
    assert!(matches!(rig.take()[..], [Update::NoRoutes]));
    assert_eq!(std::fs::read_dir(&rig.dir).expect("폴더").count(), 0);
}

#[test]
fn runs_on_its_own_thread() {
    let server = Server::start();
    one_route(&server, true);
    let dir = std::env::temp_dir().join(format!("busr_session_thread_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("임시 폴더");
    let (tx, updates) = mpsc::channel();
    let session = Session::new(
        Client::new(&server.base, "KEY1", "", TIMEOUT),
        Settings {
            dir: dir.clone(),
            program: String::new(),
            interval: 25,
            source_sheet: false,
            rules: RouteRules::new(),
        },
        Box::new(|| at(10, 0)),
        Box::new(move |u| {
            let _ = tx.send(u);
        }),
    );
    let (commands, rx) = mpsc::channel();
    let handle = session.spawn(rx);
    commands
        .send(Command::LoadRoutes(vec![("R1".into(), "가".into())]))
        .expect("명령");
    commands.send(Command::Start).expect("명령");
    let live = updates.iter().find_map(started_path).expect("기록 시작");
    // 첫 갱신의 기록이 저장될 때까지
    for u in &updates {
        if matches!(u, Update::Judge(Event::Record { .. })) {
            break;
        }
    }
    commands.send(Command::Quit).expect("명령");
    handle.join().expect("작업 스레드");
    assert_eq!(rows(&live), 1);
}

#[test]
fn check_keys_skips_empty_back_key() {
    use busr_core::api::{Endpoint, KeyCheck};
    let server = Server::start();
    let mut rig = Rig::new(&server, "check_keys");
    rig.session.command(Command::CheckKeys {
        main: "M".into(),
        back: String::new(),
    });
    rig.session.command(Command::CheckKeys {
        main: "M".into(),
        back: "B".into(),
    });
    let results: Vec<_> = rig
        .take()
        .into_iter()
        .filter_map(|u| {
            if let Update::KeysChecked { main, back } = u {
                Some((main, back))
            } else {
                None
            }
        })
        .collect();
    assert_eq!(
        results,
        [
            (KeyCheck::Valid, None),
            (KeyCheck::Valid, Some(KeyCheck::Valid))
        ]
    );
    assert_eq!(server.count("getBusRouteList"), 3);
    assert_eq!(rig.session.client().stats_today[Endpoint::Srch as usize], 3);
}

/// 이번까지 만든 `_완료` 경로들
fn completed(updates: Vec<Update>) -> Vec<PathBuf> {
    updates
        .into_iter()
        .filter_map(|u| {
            if let Update::Completed { done, .. } = u {
                Some(done)
            } else {
                None
            }
        })
        .collect()
}

#[test]
fn day_completes_when_every_route_has_closed() {
    let server = Server::start();
    one_route(&server, true);
    let mut rig = Rig::new(&server, "day_over");
    rig.set(at(23, 0));
    rig.start();
    rig.session.poll(); // 서울1 운행시작
    // 막차가 종점에 들어가며 POS1에서 빠진다: 아직 운행 시간(막차 23:00 + 30분) 안
    server.answer("getBusPosByRtid", no_data());
    server.answer(
        "getBusPosByRouteSt",
        ok(&[vec![
            ("plainNo", "서울1"),
            ("lastStnId", "ST3"),
            ("dataTm", ""),
        ]]),
    );
    rig.set(at(23, 29));
    rig.session.poll();
    assert_eq!(completed(rig.take()), [] as [PathBuf; 0]);
    // 운행이 끝나면 다음 날 첫차를 기다리지 않고 만든다 (DBR D109)
    rig.set(at(23, 31));
    rig.session.poll();
    let done = completed(rig.take());
    assert_eq!(done.len(), 1);
    assert!(done[0].ends_with("운행기록_간선_가_20261209_완료.xlsx"));
    assert_eq!(rows(&done[0]), 2);
    rig.advance(TimeDelta::minutes(5));
    rig.session.poll();
    assert_eq!(completed(rig.take()), [] as [PathBuf; 0], "한 번만");
    // 그 뒤 같은 영업일에 기록이 또 생겨도 버리지 않고 `_완료_1`에 남긴다
    server.answer("getBusPosByRouteSt", no_data());
    one_route(&server, true);
    let next = at(23, 0) + TimeDelta::minutes(70);
    rig.set(next);
    rig.session.poll();
    server.answer("getBusPosByRtid", no_data());
    rig.set(next + TimeDelta::minutes(170)); // 다음 날 03:00
    rig.session.poll();
    let late = completed(rig.take());
    assert_eq!(late.len(), 1);
    assert!(late[0].ends_with("운행기록_간선_가_20261209_완료_1.xlsx"));
    assert_eq!(rows(&late[0]), 1);
    assert_eq!(rows(&done[0]), 2, "먼저 만든 파일은 그대로");
}

#[test]
fn day_completes_at_three_when_closing_is_unknown() {
    let server = Server::start();
    one_route(&server, true);
    let mut rig = Rig::new(&server, "day_three");
    rig.set(at(23, 0));
    rig.start();
    rig.session.poll();
    server.answer("getBusPosByRtid", no_data());
    server.answer(
        "getBusPosByRouteSt",
        ok(&[vec![
            ("plainNo", "서울1"),
            ("lastStnId", "ST3"),
            ("dataTm", ""),
        ]]),
    );
    rig.set(at(23, 10));
    rig.session.poll(); // 도착
    // 위치 조회가 계속 실패하면 끝났는지 알 수 없다
    server.answer("getBusPosByRtid", FAIL.into());
    rig.set(at(23, 59) + TimeDelta::minutes(180));
    rig.session.poll();
    assert_eq!(completed(rig.take()), [] as [PathBuf; 0]);
    // 새 기록이 없어도 03:00에 만든다 (DBR D109)
    rig.set(at(23, 0) + TimeDelta::hours(4));
    rig.session.poll();
    let done = completed(rig.take());
    assert_eq!(done.len(), 1);
    assert_eq!(rows(&done[0]), 2);
}

#[cfg(windows)]
#[test]
fn failed_completion_is_retried_after_ten_minutes() {
    use std::os::windows::fs::OpenOptionsExt;
    let server = Server::start();
    one_route(&server, true);
    let mut rig = Rig::new(&server, "day_retry");
    let live = rig.start();
    rig.session.poll(); // 서울1 운행시작
    server.answer("getBusPosByRtid", no_data());
    server.answer(
        "getBusPosByRouteSt",
        ok(&[vec![
            ("plainNo", "서울1"),
            ("lastStnId", "ST3"),
            ("dataTm", ""),
        ]]),
    );
    rig.advance(TimeDelta::minutes(5));
    rig.session.poll(); // 도착: 03:00에 새로 남을 기록이 없다
    server.answer("getBusPosByRtid", FAIL.into());
    // 엑셀이 열고 있는 실시간 파일: 03:00 완료 전환 실패
    let guard = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&live)
        .expect("잠금");
    let three = at(23, 0) + TimeDelta::hours(4);
    let failed = |rig: &mut Rig, t| {
        rig.set(t);
        rig.session.poll();
        let updates = rig.take();
        updates
            .iter()
            .filter(|u| matches!(u, Update::CompleteFailed(_)))
            .count()
    };
    assert_eq!(failed(&mut rig, three), 1);
    // 새 기록이 없는 동안 갱신마다 다시 하지 않는다 (DBR D109)
    assert_eq!(failed(&mut rig, three + TimeDelta::minutes(9)), 0);
    assert_eq!(failed(&mut rig, three + TimeDelta::minutes(10)), 1);
    drop(guard);
    rig.set(three + TimeDelta::minutes(20));
    rig.session.poll();
    assert_eq!(completed(rig.take()).len(), 1);
}

#[test]
fn rules_and_route_info_reach_the_done_file() {
    let server = Server::start();
    one_route(&server, true);
    let mut rig = Rig::new(&server, "rules");
    rig.start();
    rig.session.poll(); // 서울1 운행시작
    let rules = RouteRules::from([("가".into(), (2, 1))]);
    rig.session.command(Command::SetRules(rules));
    rig.set(at(23, 0) + TimeDelta::hours(4));
    rig.session.poll();
    let (done, analysis) = rig
        .take()
        .into_iter()
        .find_map(|u| {
            if let Update::Completed { done, analysis, .. } = u {
                Some((done, analysis))
            } else {
                None
            }
        })
        .expect("완료 전환");
    assert_eq!(analysis.expect("분석"), Some((0, 0)));
    let mut wb: Xlsx<_> = open_workbook(&done).expect("완료 파일");
    let tab = wb.worksheet_range("가").expect("노선 탭");
    let cell = |r, c| tab.get_value((r, c)).map(ToString::to_string);
    assert_eq!(cell(2, 2).as_deref(), Some("3개"));
    assert_eq!(cell(2, 3).as_deref(), Some("A (01001)"));
    assert_eq!(cell(2, 5).as_deref(), Some("C (01003)"));
}

#[test]
fn record_files_are_listed_and_reanalyzed_while_recording() {
    let server = Server::start();
    one_route(&server, true);
    let mut rig = Rig::new(&server, "reanalyze");
    let live = rig.start();
    rig.session.poll(); // 서울1 운행시작
    rig.take();
    rig.session.command(Command::RecordFiles);
    let files = rig.take();
    assert!(matches!(&files[..], [Update::RecordFiles(f)] if *f == [live.clone()]));
    rig.session.command(Command::Reanalyze(live.clone()));
    let mut updates = rig.take();
    let Some(Update::Reanalyzed { src, result }) = updates.pop() else {
        panic!("{updates:?}");
    };
    assert_eq!(src, live);
    let done = result.expect("다시 분석");
    assert!(
        done.path
            .ends_with("운행기록_간선_가_20261209_완료_v2.xlsx")
    );
    assert_eq!(rows(&done.path), 1);
    let mut wb: Xlsx<_> = open_workbook(&done.path).expect("v2 파일");
    let tab = wb.worksheet_range("가").expect("노선 탭");
    let stops = tab.get_value((2, 2)).map(ToString::to_string);
    assert_eq!(stops.as_deref(), Some("3개"), "지금 노선 정보");
    assert_eq!(rows(&live), 1, "기록은 이어진다");
}

#[test]
fn scheduled_start_and_stop_record_only_between() {
    // 시작 예약과 함께 정한 중지 시각까지만 기록한다 (DBR D122)
    let server = Server::start();
    one_route(&server, false);
    let mut rig = Rig::new(&server, "sched_span");
    rig.session
        .command(Command::LoadRoutes(vec![("R1".into(), "가".into())]));
    rig.session
        .command(Command::ScheduleStart(Some(at(10, 30))));
    rig.session.command(Command::ScheduleStop(Some(at(11, 0))));
    rig.take();
    let mut seen = Vec::new();
    for t in [at(10, 29), at(10, 30), at(10, 59), at(11, 0), at(11, 30)] {
        rig.set(t);
        rig.session.poll();
        for u in rig.take() {
            if matches!(u, Update::Started { .. }) {
                seen.push((t, "시작"));
            } else if matches!(u, Update::Stopped) {
                seen.push((t, "중지"));
            }
        }
    }
    assert_eq!(seen, [(at(10, 30), "시작"), (at(11, 0), "중지")]);
}

fn route(id: &str, name: &str, corp: &str) -> Vec<(&'static str, String)> {
    [
        ("busRouteId", id),
        ("busRouteNm", name),
        ("routeType", "3"),
        ("stStationNm", " 기점 "),
        ("edStationNm", "종점"),
        ("firstBusTm", "20261209041000"),
        ("lastBusTm", "20261209223000"),
        ("term", "12"),
        ("length", "42.4"),
        ("corpNm", corp),
    ]
    .map(|(k, v)| (k, v.to_owned()))
    .to_vec()
}

fn routes(server: &Server, digit: &str, items: &[Vec<(&'static str, String)>]) {
    let items: Vec<Vec<(&str, &str)>> = items
        .iter()
        .map(|it| it.iter().map(|(k, v)| (*k, v.as_str())).collect())
        .collect();
    server.answer(&format!("getBusRouteList?{digit}"), ok(&items));
}

/// 검색하고 (결과, 함께 온 다른 알림)을 돌려준다.
fn search(rig: &mut Rig, query: &str) -> (Result<Vec<RouteRow>, SearchError>, Vec<Update>) {
    rig.session.command(Command::Search(query.into()));
    let mut rest = rig.take();
    let Some(Update::SearchDone { query: q, result }) = rest.pop() else {
        panic!("검색 결과가 마지막 알림");
    };
    assert_eq!(q, query);
    (result, rest)
}

fn names(result: Result<Vec<RouteRow>, SearchError>) -> Vec<String> {
    let rows = result.expect("검색 결과");
    rows.iter()
        .map(|r| r["name"].as_str().expect("이름").to_owned())
        .collect()
}

/// 회사 표 받기가 끝날 때까지 `poll`하고 알림을 모은다.
fn wait_corps(rig: &mut Rig, done: impl Fn(&mut Rig, &[Update]) -> bool) {
    let mut got = Vec::new();
    for _ in 0..200 {
        rig.session.poll();
        got.extend(rig.take());
        if done(rig, &got) {
            return;
        }
        thread::sleep(std::time::Duration::from_millis(20));
    }
    panic!("회사 표 받기: {got:?}");
}

fn rig_with(server: &Server, name: &str, download: Download) -> Rig {
    let mut rig = Rig::new(server, name);
    rig.session = rig.session.with_download(download);
    // 파일 시각과 견주므로 실제 시각으로
    rig.set(chrono::Local::now().naive_local());
    rig
}

/// 11월판 모양의 표: 8221의 공동배차 회사 하나가 이름을 바꿨다
fn renamed_table() -> Vec<u8> {
    let mut book = rust_xlsxwriter::Workbook::new();
    let ws = book.add_worksheet();
    ws.write_row(0, 0, ["업체명", "노선번호"]).expect("엑셀");
    ws.write_row(1, 0, ["새이름운수", "8221"]).expect("엑셀");
    for i in 0..600 {
        ws.write_row(i + 2, 0, ["가나운수".to_owned(), format!("X{i}")])
            .expect("엑셀");
    }
    book.save_to_buffer().expect("엑셀")
}

#[test]
fn search_by_number_like_original() {
    let server = Server::start();
    routes(&server, "650", &[route("100100097", " 650 ", "영인운수")]);
    server.answer("getBusRouteList?1", FAIL.into());
    let mut rig = rig_with(&server, "search_number", || {
        panic!("검색은 표를 받지 않는다")
    });
    let rows = search(&mut rig, "650").0.expect("검색 결과");
    let want = serde_json::json!({
        "route_id": "100100097", "name": "650", "type": "간선", "route_type_raw": "3",
        "st": "기점", "ed": "종점", "first": "20261209041000", "last": "20261209223000",
        "term": "12", "length": "42.4",
    });
    assert_eq!(rows.len(), 1);
    assert_eq!(Some(&rows[0]), want.as_object());
    assert_eq!(server.count("getBusRouteList"), 1);
    assert_eq!(search(&mut rig, "999").0, Ok(Vec::new()), "결과 없음");
    assert_eq!(
        search(&mut rig, "1").0,
        Err(SearchError::Failed { warn_limit: false })
    );
    // 인증키가 없으면 부르지 않는다
    rig.session.command(Command::SetKeys {
        main: String::new(),
        back: String::new(),
    });
    let calls = server.count("getBusRouteList");
    for q in ["650", "영인"] {
        assert_eq!(search(&mut rig, q).0, Err(SearchError::NoKey));
    }
    assert_eq!(server.count("getBusRouteList"), calls);
}

#[test]
fn search_by_company_finds_joint_routes_and_renames() {
    let server = Server::start();
    let (a, b, c) = (
        route("1", "8221", "태릉교통"),
        route("2", "650", "영인운수"),
        route("3", "N37", "진관Bus운수"),
    );
    routes(&server, "2", std::slice::from_ref(&a));
    routes(&server, "6", &[b]);
    routes(&server, "7", &[c]);
    routes(&server, "8", &[a]);
    let mut rig = rig_with(&server, "search_corp", || Ok(renamed_table()));
    // 두 번호에 걸린 노선은 한 번만, 노선 번호 순
    assert_eq!(names(search(&mut rig, "운수").0), ["650", "8221", "N37"]);
    assert_eq!(server.count("getBusRouteList"), 10);
    // API에 없는 공동배차 회사, 노선 이름(소문자)
    assert_eq!(names(search(&mut rig, "상진").0), ["8221"]);
    assert_eq!(names(search(&mut rig, "n").0), ["N37"]);
    assert_eq!(names(search(&mut rig, "bUs").0), ["N37"]);
    assert_eq!(search(&mut rig, "새이름").0, Ok(Vec::new()));
    rig.session.update_corps();
    // 새 표가 오면 새 이름으로, API 회사로는 그대로 찾는다. 노선은 다시 부르지 않는다
    wait_corps(&mut rig, |rig, got| {
        assert!(got.is_empty(), "성공하면 알리지 않는다: {got:?}");
        !names(search(rig, "새이름").0).is_empty()
    });
    assert_eq!(search(&mut rig, "상진").0, Ok(Vec::new()));
    assert_eq!(names(search(&mut rig, "태릉").0), ["8221"]);
    assert_eq!(server.count("getBusRouteList"), 10);
    assert!(rig.dir.join(corp::FILE).exists());
    // 다음 실행: 받아 둔 표를 읽고 같은 날에는 받지 않는다
    let mut next = rig_with(&server, "search_corp_next", || panic!("같은 날"));
    std::fs::copy(rig.dir.join(corp::FILE), next.dir.join(corp::FILE)).expect("복사");
    next.session.update_corps();
    assert_eq!(names(search(&mut next, "새이름").0), ["8221"]);
    for _ in 0..5 {
        next.session.poll();
        thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(next.take().is_empty());
}

#[test]
fn search_keeps_old_table_when_download_fails() {
    for (name, download, want) in [
        (
            "net",
            (|| Err(CorpError::Network)) as Download,
            CorpError::Network,
        ),
        ("html", || Ok(b"<html>".to_vec()), CorpError::Format),
        ("panic", || panic!("시험용 패닉"), CorpError::Format),
    ] {
        let server = Server::start();
        routes(&server, "8", &[route("1", "8221", "태릉교통")]);
        let mut rig = rig_with(&server, &format!("search_fail_{name}"), download);
        rig.session.update_corps();
        assert_eq!(names(search(&mut rig, "상진").0), ["8221"]);
        wait_corps(&mut rig, |_, got| match got {
            [] => false,
            [Update::CorpTableFailed(e)] => {
                assert_eq!(*e, want);
                true
            }
            other => panic!("{other:?}"),
        });
        // 검색해도 다시 받지 않는다 (줄도 한 번만)
        assert_eq!(names(search(&mut rig, "상진").0), ["8221"]);
        thread::sleep(std::time::Duration::from_millis(100));
        rig.session.poll();
        assert!(rig.take().is_empty());
        assert!(!rig.dir.join(corp::FILE).exists());
    }
}

#[test]
fn search_by_company_does_not_keep_partial_routes() {
    let server = Server::start();
    routes(&server, "8", &[route("1", "8221", "태릉교통")]);
    server.answer("getBusRouteList?3", FAIL.into());
    let mut rig = rig_with(&server, "search_partial", || Err(CorpError::Network));
    assert_eq!(
        search(&mut rig, "태릉").0,
        Err(SearchError::Failed { warn_limit: false })
    );
    server.answer("getBusRouteList?3", no_data());
    assert_eq!(names(search(&mut rig, "태릉").0), ["8221"]);
    // 모든 키가 한도 초과면 경고도 함께
    let limit = "<r><headerCd>22</headerCd><headerMsg>LIMITED NUMBER</headerMsg></r>";
    server.answer("getBusRouteList?650", limit.into());
    let (result, rest) = search(&mut rig, "650");
    assert_eq!(result, Err(SearchError::Failed { warn_limit: true }));
    assert!(
        rest.iter()
            .any(|u| matches!(u, Update::Judge(Event::LimitWarning))),
        "{rest:?}"
    );
}

/// 공동배차 노선은 API가 준 회사 하나 대신 회사 표의 회사를 모두 (전화번호 없이), 다른 노선은 API 값 그대로 (D027)
#[test]
fn joint_route_shows_every_company() {
    let server = Server::start();
    one_route(&server, false);
    let mut rig = Rig::new(&server, "joint_corps");
    let pair = |id: &str, name: &str| (id.to_owned(), name.to_owned());
    let list = vec![pair("A", "9401"), pair("B", "143")];
    rig.session.command(Command::LoadRoutes(list));
    let (id, name) = pair("C", "101");
    rig.session.command(Command::AddRoute { id, name });
    let corps: Vec<String> = rig
        .take()
        .into_iter()
        .filter_map(|u| {
            let Update::Judge(Event::RouteLoaded(r)) = u else {
                return None;
            };
            Some(r.corp)
        })
        .collect();
    assert_eq!(
        corps,
        [
            "동성교통, 남성버스 공동배차",
            "서울시내버스",
            "한성운수, 동아운수 공동배차"
        ]
    );
}

/// 체크를 풀었다 켠 노선은 목록의 제자리로, 지웠다 다시 넣은 노선은 맨 뒤로: 첫 노선이 파일 이름이 된다 (D012·D023)
#[test]
fn added_routes_keep_their_place() {
    let server = Server::start();
    one_route(&server, false);
    let start = |name: &str, relist: Option<&[&str]>| {
        let mut rig = Rig::new(&server, name);
        let pair = |id: &str| (id.to_owned(), format!("노선{id}"));
        let list = |ids: &[&str]| Command::SetRouteList(ids.iter().map(|i| pair(i)).collect());
        let add = |id: &str| {
            let (id, name) = pair(id);
            Command::AddRoute { id, name }
        };
        rig.session.command(Command::LoadRoutes(Vec::new()));
        rig.session.command(list(&["B", "C"]));
        rig.session.command(add("B"));
        rig.session.command(add("C"));
        rig.session.command(Command::RemoveRoute("B".into()));
        if let Some(ids) = relist {
            rig.session.command(list(ids));
        }
        rig.session.command(add("B"));
        rig.take();
        rig.session.command(Command::Start);
        let path = rig.take().into_iter().find_map(started_path);
        path.expect("기록 시작").display().to_string()
    };
    let path = start("added_check", None);
    assert!(path.contains("노선B_외1_"), "{path}");
    let path = start("added_delete", Some(&["C", "B"]));
    assert!(path.contains("노선C_외1_"), "{path}");
}

/// 노선 여러 개를 한꺼번에 더하는 사이 예약 시각이 되어도, 줄 선 노선을 다 더한 뒤 시작한다 (D005·D012)
#[test]
fn schedule_waits_for_queued_routes() {
    let server = Server::start();
    one_route(&server, false);
    let dir = std::env::temp_dir().join(format!("busr_session_queue_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("임시 폴더");
    let (tx, updates) = mpsc::channel();
    let session = Session::new(
        Client::new(&server.base, "KEY1", "", TIMEOUT),
        Settings {
            dir: dir.clone(),
            program: String::new(),
            interval: 25,
            source_sheet: false,
            rules: RouteRules::new(),
        },
        Box::new(|| at(10, 0)),
        Box::new(move |u| {
            let _ = tx.send(u);
        }),
    );
    let (commands, rx) = mpsc::channel();
    let add = |id: &str| Command::AddRoute {
        id: id.into(),
        name: format!("노선{id}"),
    };
    for cmd in [
        Command::LoadRoutes(Vec::new()),
        Command::ScheduleStart(Some(at(10, 0))),
        add("A"),
        add("B"),
        add("C"),
    ] {
        commands.send(cmd).expect("명령");
    }
    let handle = session.spawn(rx);
    let live = updates
        .iter()
        .find(|u| matches!(u, Update::Started { .. } | Update::NoRoutes))
        .and_then(started_path);
    commands.send(Command::Quit).expect("명령");
    handle.join().expect("작업 스레드");
    let live = live.expect("노선을 더하기 전에 시작함");
    assert!(
        live.display().to_string().contains("노선A_외2_"),
        "{live:?}"
    );
}
