//! 판정 (계획 1 작업 9): 기록한 실제 응답을 재생해 파이썬판 v1.24 기대 기록과 행 단위로 맞추고,
//! 기록에 없는 경우(dataTm 없음, 깨진 XML, 30분 중복, 운행 종료 뒤 조회 정지)는 만든 응답으로 확인한다.

use std::collections::{HashMap, VecDeque};
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::thread;

use busr_core::api::{Client, Item, TIMEOUT};
use busr_core::judge::{Event, Judge};
use busr_core::xlsx::Record;
use chrono::{NaiveDate, NaiveDateTime};
use flate2::read::GzDecoder;
use serde_json::Value;

/// 기대하는 호출 하나와 그 응답. `answer`가 None이면 응답 없이 연결을 끊는다.
struct Call {
    path: String,
    params: Vec<(String, String)>,
    status: u16,
    answer: Option<String>,
}

const SRCH: &str = "/api/rest/busRouteInfo/getBusRouteList";

/// 기대 호출을 차례로 받아 응답하는 가짜 서버. 순서·경로·인자(인증키 빼고)가 다르면 오류로 남긴다.
struct Server {
    base: String,
    queue: Arc<Mutex<VecDeque<Call>>>,
    errors: Arc<Mutex<Vec<String>>>,
}

impl Server {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("시험 서버");
        let base = format!(
            "http://{}/api/rest",
            listener.local_addr().expect("시험 서버")
        );
        let queue: Arc<Mutex<VecDeque<Call>>> = Arc::default();
        let errors: Arc<Mutex<Vec<String>>> = Arc::default();
        let (q, e) = (Arc::clone(&queue), Arc::clone(&errors));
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
                let params: Vec<(String, String)> = query
                    .split('&')
                    .filter_map(|kv| kv.split_once('='))
                    .filter(|(k, _)| *k != "ServiceKey")
                    .map(|(k, v)| (k.to_owned(), v.to_owned()))
                    .collect();
                let mut got = params.clone();
                got.sort();
                let same = |c: &Call| {
                    let mut want = c.params.clone();
                    want.sort();
                    c.path == path && want == got
                };
                let call = {
                    let mut queue = q.lock().expect("시험 서버");
                    // 노선 검색은 동시에 부르므로(DBR D025) 맨 앞에 이어진 노선 검색끼리는 순서를 보지 않는다
                    let at = queue
                        .iter()
                        .take_while(|c| c.path == SRCH && path == SRCH)
                        .position(same)
                        .unwrap_or(0);
                    queue.remove(at)
                };
                let Some(call) = call else {
                    e.lock()
                        .expect("시험 서버")
                        .push(format!("기대하지 않은 호출: {path} {params:?}"));
                    continue;
                };
                if !same(&call) {
                    e.lock().expect("시험 서버").push(format!(
                        "호출이 다릅니다: {path} {params:?} ≠ {} {:?}",
                        call.path, call.params
                    ));
                }
                if let Some(body) = call.answer {
                    let head = format!(
                        "HTTP/1.1 {} X\r\nContent-Type: text/xml;charset=UTF-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        call.status,
                        body.len()
                    );
                    stream.write_all(head.as_bytes()).expect("시험 서버");
                    stream.write_all(body.as_bytes()).expect("시험 서버");
                }
            }
        });
        Self {
            base,
            queue,
            errors,
        }
    }

    fn client(&self) -> Client {
        Client::new(&self.base, "KEY1", "KEY2", TIMEOUT)
    }

    fn expect(&self, calls: Vec<Call>) {
        self.queue.lock().expect("시험 서버").extend(calls);
    }

    /// 기대 호출이 모두 쓰였고 틀린 호출이 없었는지.
    fn check(&self, when: &str) {
        let errors = self.errors.lock().expect("시험 서버");
        assert!(errors.is_empty(), "{when}: {}", errors[0]);
        let left = self.queue.lock().expect("시험 서버").len();
        assert_eq!(left, 0, "{when}: 기대 호출 {left}개가 쓰이지 않았습니다");
    }
}

fn records(events: &[Event]) -> Vec<Record> {
    events
        .iter()
        .filter_map(|e| {
            if let Event::Record { record, .. } = e {
                Some(record.clone())
            } else {
                None
            }
        })
        .collect()
}

fn fixture(name: &str) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/judge")
        .join(name)
}

/// 기록 때 고른 3개 노선 (ID는 기록 파일의 노선 검색 응답에서).
fn capture_routes() -> Vec<(String, String)> {
    [
        ("100100097", "650"),
        ("100100389", "9401"),
        ("100100307", "6630"),
    ]
    .iter()
    .map(|(id, name)| ((*id).to_owned(), (*name).to_owned()))
    .collect()
}

const CAPTURE: &str = "capture_20261217_135752";

#[test]
#[expect(clippy::too_many_lines, reason = "기록 한 줄씩 재생하고 끝에서 견준다")]
fn replay_matches_python() {
    let reader = BufReader::new(GzDecoder::new(
        File::open(fixture(&format!("{CAPTURE}.jsonl.gz"))).unwrap(),
    ));
    let mut lines = reader
        .lines()
        .map(|l| serde_json::from_str::<Value>(&l.unwrap()).unwrap());
    let meta = lines.next().unwrap();
    assert_eq!(meta["type"], "meta");
    // 기록 때 키 1개: 실패한 호출을 보조 키로 다시 하지 않는다
    assert_eq!(meta["keys"], 1);
    assert_eq!(meta["interval"], 25);
    let server = Server::start();
    let mut client = Client::new(&server.base, "KEY1", "", TIMEOUT);
    let mut judge: Option<Judge> = None;
    let mut got = Vec::new();
    let mut fixed = Vec::new();
    let (mut loaded, mut map_buses) = (Vec::new(), 0);
    for line in lines {
        let kind = line["type"].as_str().unwrap();
        if kind == "records" {
            continue;
        }
        let now: NaiveDateTime = line["now"].as_str().unwrap().parse().unwrap();
        let calls = line["calls"]
            .as_array()
            .unwrap()
            .iter()
            // 노선 이름 검색(SRCH)은 기록 도구가 이름→ID를 찾은 것. busr는 ini의 노선 ID로 바로 불러온다 (D014)
            .filter(|c| !c["url"].as_str().unwrap().ends_with("getBusRouteList"))
            .map(|c| Call {
                path: c["url"]
                    .as_str()
                    .unwrap()
                    .trim_start_matches("http://ws.bus.go.kr")
                    .to_owned(),
                params: c["params"]
                    .as_object()
                    .unwrap()
                    .iter()
                    .map(|(k, v)| (k.clone(), v.as_str().unwrap().to_owned()))
                    .collect(),
                status: c["status"]
                    .as_u64()
                    .map_or(0, |s| u16::try_from(s).unwrap()),
                answer: c.get("text").map(|t| t.as_str().unwrap().to_owned()),
            })
            .collect();
        server.expect(calls);
        let judge = judge.get_or_insert_with(|| Judge::new(now));
        let events = if kind == "init" {
            judge.init_routes(&mut client, &capture_routes())
        } else {
            judge.step(&mut client, now)
        };
        server.check(line["now"].as_str().unwrap());
        got.extend(records(&events));
        assert!(
            !events
                .iter()
                .any(|e| matches!(e, Event::DepartureCancelled(_)))
        );
        for e in &events {
            if let Event::DepartureFixed { old, new } = e {
                fixed.push([new.car.clone(), old.time.clone(), new.time.clone()]);
            }
        }
        for e in &events {
            if let Event::RouteLoaded(r) = e {
                loaded.push((r.name.clone(), r.stations.len(), r.rtype.clone()));
            } else if let Event::Map { buses, .. } = e {
                map_buses += buses.len();
            }
        }
    }
    // 앞차가 늦어 간격이 4분인 650 한 대만, 첫 정류소에 서 있던 57초만큼 고친다 (DBR D160)
    assert_eq!(
        fixed,
        [["서울74사9325", "2026-12-17 14:01:03", "2026-12-17 14:02:00"]]
    );
    // 지도 자료: 3개 노선 모두 정류소를 받았고, 버스 위치가 지도로 갔다
    assert_eq!(loaded.len(), 3, "{loaded:?}");
    assert!(
        loaded.iter().all(|(_, n, t)| *n > 0 && !t.is_empty()),
        "{loaded:?}"
    );
    assert!(map_buses > 0);
    let expected: Vec<[String; 5]> =
        serde_json::from_reader(File::open(fixture(&format!("{CAPTURE}.expected.json"))).unwrap())
            .unwrap();
    // DBR D094: 켰을 때 2번째 이후에 있던 버스는 출발이 없다. 파이썬판의 그 행(켤 때 9401 주공4단지의 1대)을 빼고,
    // 순번 글자를 지우면 같다
    let mut cars = std::collections::HashSet::new();
    let (expected, dropped): (Vec<[String; 5]>, Vec<[String; 5]>) =
        expected.into_iter().partition(|e| {
            let first = cars.insert((e[3].clone(), e[4].clone()));
            !(first && e[1] == "운행시작" && got.iter().all(|g| g.car != e[4] || g.time != e[0]))
        });
    assert_eq!(
        dropped
            .iter()
            .map(|e| [e[2].as_str(), e[3].as_str()])
            .collect::<Vec<_>>(),
        [["주공4단지 (47170)", "9401"]]
    );
    let got: Vec<[String; 5]> = got
        .into_iter()
        .map(|r| {
            let stop = r.stop.split(" · ").next().unwrap().to_owned();
            [r.time, r.kind, stop, r.route, r.car]
        })
        .collect();
    assert_eq!(got.len(), 40);
    assert_eq!(got.len(), expected.len());
    for (i, (g, e)) in got.iter().zip(&expected).enumerate() {
        assert_eq!(g, e, "{i}번째 행");
    }
}

// ── 만든 응답 ──

const STATIONS: [(&str, &str, &str); 6] = [
    ("ST1", "A", "01001"),
    ("ST2", "B", "01002"),
    ("ST3", "C", "01003"),
    ("ST4", "D", "01004"),
    ("ST5", "E", "01005"),
    ("ST6", "F", "01006"),
];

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
        "<ServiceResult><msgHeader><headerCd>0</headerCd><headerMsg>정상적으로 처리되었습니다.</headerMsg></msgHeader><msgBody>{body}</msgBody></ServiceResult>"
    )
}

fn call(path: &str, params: &[(&str, &str)], answer: String) -> Call {
    Call {
        path: format!("/api/rest{path}"),
        params: params
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect(),
        status: 200,
        answer: Some(answer),
    }
}

fn no_data(path: &str, params: &[(&str, &str)]) -> Call {
    call(
        path,
        params,
        "<ServiceResult><msgHeader><headerCd>4</headerCd><headerMsg>결과가 없습니다.</headerMsg></msgHeader><msgBody/></ServiceResult>".into(),
    )
}

fn slst(rid: &str) -> Call {
    let items: Vec<Vec<(&str, &str)>> = STATIONS
        .iter()
        .enumerate()
        .map(|(i, (id, name, ars))| {
            vec![
                ("seq", ["1", "2", "3", "4", "5", "6"][i]),
                ("station", *id),
                ("stationNm", *name),
                ("arsId", *ars),
            ]
        })
        .collect();
    call(
        "/busRouteInfo/getStaionByRoute",
        &[("busRouteId", rid)],
        ok(&items),
    )
}

/// 앞차(서울0, 13:50)와 14:00의 간격 10분이 짧은 배차간격
fn rinf(rid: &str) -> Call {
    rinf_term(rid, "30")
}

fn rinf_term(rid: &str, term: &str) -> Call {
    call(
        "/busRouteInfo/getRouteInfo",
        &[("busRouteId", rid)],
        ok(&[vec![
            ("firstBusTm", "20261209043000"),
            ("lastBusTm", "20261209230000"),
            ("term", term),
        ]]),
    )
}

/// 노선 준비: 검색 "0"에 노선들, 나머지는 결과 없음, 노선마다 정류소·노선 정보.
fn init(server: &Server, client: &mut Client, judge: &mut Judge, routes: &[(&str, &str)]) {
    init_with(server, client, judge, routes, rinf);
}

/// `info`: 노선 정보(첫차·막차) 응답
fn init_with(
    server: &Server,
    client: &mut Client,
    judge: &mut Judge,
    routes: &[(&str, &str)],
    info: fn(&str) -> Call,
) {
    let mut calls = Vec::new();
    for (id, _) in routes {
        calls.push(slst(id));
        calls.push(info(id));
    }
    server.expect(calls);
    let selected: Vec<(String, String)> = routes
        .iter()
        .map(|(i, n)| ((*i).to_owned(), (*n).to_owned()))
        .collect();
    let events = judge.init_routes(client, &selected);
    let names: Vec<String> = selected.iter().map(|(_, n)| n.clone()).collect();
    let loaded: Vec<String> = events
        .iter()
        .map(|e| {
            let Event::RouteLoaded(r) = e else {
                panic!("노선 준비 이벤트가 아님: {e:?}");
            };
            r.name.clone()
        })
        .collect();
    assert_eq!(loaded, names);
    server.check("노선 준비");
}

/// 버스: (차량번호, 마지막 정류소 ID, dataTm)
fn buses(list: &[(&str, &str, &str)]) -> String {
    let items: Vec<Vec<(&str, &str)>> = list
        .iter()
        .map(|(car, stn, tm)| {
            vec![
                ("plainNo", *car),
                ("lastStnId", *stn),
                ("lastStTm", "5"),
                ("dataTm", *tm),
            ]
        })
        .collect();
    ok(&items)
}

fn pos1(rid: &str, list: &[(&str, &str, &str)]) -> Call {
    call(
        "/buspos/getBusPosByRtid",
        &[("busRouteId", rid)],
        buses(list),
    )
}

fn pos2(rid: &str, list: &[(&str, &str, &str)]) -> Call {
    call(
        "/buspos/getBusPosByRouteSt",
        &[("busRouteId", rid), ("startOrd", "1"), ("endOrd", "6")],
        buses(list),
    )
}

fn at(h: u32, m: u32) -> NaiveDateTime {
    NaiveDate::from_ymd_opt(2026, 12, 9)
        .expect("시각")
        .and_hms_opt(h, m, 0)
        .expect("시각")
}

fn rec(time: &str, kind: &str, stop: &str, route: &str, car: &str) -> Record {
    Record {
        time: time.into(),
        kind: kind.into(),
        stop: stop.into(),
        route: route.into(),
        car: car.into(),
    }
}

/// 노선 하나(정류소 2개: 순번 뒤섞임, 회차·거리, 노선 정보 전부)를 준비한다.
fn init_detail(server: &Server, client: &mut Client, judge: &mut Judge) -> Vec<Event> {
    // 노선 검색 없이 고른 노선 ID로 바로 불러온다 (D014)
    // 정류소는 순번 순으로 정렬, transYn 소문자도 회차
    let mut calls = vec![call(
        "/busRouteInfo/getStaionByRoute",
        &[("busRouteId", "R1")],
        ok(&[
            vec![
                ("seq", "2"),
                ("station", "ST2"),
                ("stationNm", "B"),
                ("arsId", "01002"),
                ("transYn", "y"),
                ("fullSectDist", "350"),
            ],
            vec![
                ("seq", "1"),
                ("station", "ST1"),
                ("stationNm", "A"),
                ("arsId", ""),
                ("transYn", "N"),
                ("fullSectDist", "0"),
            ],
        ]),
    )];
    calls.push(call(
        "/busRouteInfo/getRouteInfo",
        &[("busRouteId", "R1")],
        ok(&[vec![
            ("corpNm", "영인운수(주)"),
            ("firstBusTm", "20261209043000"),
            ("lastBusTm", "20261209230000"),
            ("routeType", " 4 "),
            ("length", "12.5"),
            ("stStationNm", " 정릉 "),
            ("edStationNm", "개포동"),
        ]]),
    ));
    server.expect(calls);
    let events = judge.init_routes(client, &[("R1".into(), "가".into())]);
    server.check("노선 준비");
    events
}

#[test]
fn route_details_for_log_and_map() {
    let server = Server::start();
    let mut client = server.client();
    let mut judge = Judge::new(at(14, 0));
    let events = init_detail(&server, &mut client, &mut judge);
    let [Event::RouteLoaded(route)] = events.as_slice() else {
        panic!("{events:?}");
    };
    // 노선 목록 묶음(DBR D085)은 노선 정보의 종류
    assert_eq!(judge.route_types().get("R1").map(String::as_str), Some("4"));
    assert_eq!(
        (
            route.corp.as_str(),
            route.rtype.as_str(),
            route.length.as_str()
        ),
        ("영인운수(주)", "4", "12.5")
    );
    // 지도 머리 줄의 기점·종점
    assert_eq!((&*route.start, &*route.end), ("정릉", "개포동"));
    assert_eq!(
        (route.first_bus.as_deref(), route.last_bus.as_deref()),
        (Some("04:30"), Some("23:00"))
    );
    let stops: Vec<_> = route
        .stations
        .iter()
        .map(|s| {
            (
                s.seq,
                s.name.as_str(),
                s.ars.as_str(),
                s.id.as_str(),
                s.turn,
                s.dist.as_str(),
            )
        })
        .collect();
    assert_eq!(
        stops,
        [
            (1, "A", "", "ST1", false, "0"),
            (2, "B", "01002", "ST2", true, "350")
        ]
    );
    // 원본 로그: 첫 정류소 번호가 비면 "?"
    assert_eq!(
        (
            route.first_stop().name.as_str(),
            route.first_stop().ars.as_str()
        ),
        ("A", "?")
    );
    assert_eq!(
        (
            route.last_stop().name.as_str(),
            route.last_stop().ars.as_str()
        ),
        ("B", "01002")
    );
}

#[test]
fn map_data_from_positions_and_speeds() {
    let server = Server::start();
    let mut client = server.client();
    let mut judge = Judge::new(at(14, 0));
    init_detail(&server, &mut client, &mut judge);
    let bus = [
        ("vehId", "111"),
        ("plainNo", "서울1"),
        ("busType", "1"),
        ("lastStnId", "ST9"),
        ("sectDist", "120"),
        ("islastyn", "0"),
        ("lastStTm", "5"),
        ("congetion", "3"),
    ];
    server.expect(vec![
        call(
            "/buspos/getBusPosByRtid",
            &[("busRouteId", "R1")],
            ok(&[bus.to_vec()]),
        ),
        // 구간 속도: 비면 -1, 순번이 없으면 0, 순번·속도가 숫자가 아니면 뺀다 (원본 【6-38】)
        call(
            "/busRouteInfo/getStaionByRoute",
            &[("busRouteId", "R1")],
            ok(&[
                vec![("seq", "1"), ("sectSpd", "8.5")],
                vec![("seq", "2"), ("sectSpd", "")],
                vec![("sectSpd", "30")],
                vec![("seq", " "), ("sectSpd", "1")],
                vec![("seq", "x"), ("sectSpd", "1")],
                vec![("seq", "3"), ("sectSpd", "abc")],
            ]),
        ),
        call(
            "/buspos/getBusPosByRouteSt",
            &[("busRouteId", "R1"), ("startOrd", "1"), ("endOrd", "2")],
            ok(&[]),
        ),
    ]);
    let events = judge.step(&mut client, at(14, 0));
    server.check("갱신");
    let want_bus: Item = bus
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect();
    assert_eq!(
        events,
        [Event::Map {
            route: "가".into(),
            speeds: HashMap::from([(1, 8.5), (2, -1.0), (0, 30.0)]),
            buses: vec![want_bus],
        }]
    );

    // 구간 속도를 못 받으면 빈 속도로 지도만 갱신 (원본 sect_speeds = {}). 깨진 응답은 보조 키로 한 번 더
    let broken = || {
        call(
            "/busRouteInfo/getStaionByRoute",
            &[("busRouteId", "R1")],
            "<broken".into(),
        )
    };
    server.expect(vec![
        call(
            "/buspos/getBusPosByRtid",
            &[("busRouteId", "R1")],
            ok(&[bus.to_vec()]),
        ),
        broken(),
        broken(),
        call(
            "/buspos/getBusPosByRouteSt",
            &[("busRouteId", "R1"), ("startOrd", "1"), ("endOrd", "2")],
            ok(&[]),
        ),
    ]);
    let events = judge.step(&mut client, at(14, 1));
    server.check("속도 실패");
    assert!(
        matches!(&events[..], [Event::Map { speeds, .. }] if speeds.is_empty()),
        "{events:?}"
    );
}

#[test]
fn departure_arrival_and_missing_data_time() {
    let server = Server::start();
    let mut client = server.client();
    let mut judge = Judge::new(at(14, 0));
    init(&server, &mut client, &mut judge, &[("R1", "가")]);
    look_once(&server, &mut client, &mut judge);
    server.expect(vec![
        // 서울1: 2번째 정류소, dataTm 없음 → 지금 시각 / 서울3: 처음 본 5번째 정류소에서 출발 (DBR D094)
        pos1(
            "R1",
            &[("서울1", "ST2", ""), ("서울3", "ST5", "20261209135900")],
        ),
        slst("R1"),
        // 서울3은 종점 도착, 서울9는 본 적 없는 바퀴라 기록 안 함
        pos2(
            "R1",
            &[
                ("서울3", "ST6", "20261209140030"),
                ("서울9", "ST6", "20261209140031"),
            ],
        ),
    ]);
    let events = judge.step(&mut client, at(14, 0));
    server.check("갱신");
    assert_eq!(
        records(&events),
        [
            rec(
                "2026-12-09 14:00:00",
                "운행시작",
                "B (01002) · 2번째 정류소",
                "가",
                "서울1"
            ),
            rec(
                "2026-12-09 13:59:00",
                "운행시작",
                "E (01005) · 5번째 정류소",
                "가",
                "서울3"
            ),
            rec(
                "2026-12-09 14:00:30",
                "운행종료",
                "F (01006)",
                "가",
                "서울3"
            ),
        ]
    );
    let Event::Record { status, .. } = &events[0] else {
        panic!()
    };
    assert_eq!(status, "[B(01002) 출발 - 2번째 정류소 감지]");
}

#[test]
fn broken_xml_skips_only_that_route() {
    let server = Server::start();
    let mut client = server.client();
    let mut judge = Judge::new(at(14, 0));
    init(
        &server,
        &mut client,
        &mut judge,
        &[("R1", "가"), ("R2", "나")],
    );
    let broken = |rid| {
        call(
            "/buspos/getBusPosByRtid",
            &[("busRouteId", rid)],
            "<ServiceResult><msgHeader>".into(),
        )
    };
    server.expect(vec![
        broken("R1"), // 메인 키
        broken("R1"), // 보조 키 → 이 노선은 도착 조회도 하지 않는다
        pos1("R2", &[("서울2", "ST1", "20261209140000")]),
        slst("R2"),
        pos2("R2", &[]),
    ]);
    let events = judge.step(&mut client, at(14, 0));
    server.check("갱신");
    assert_eq!(
        records(&events),
        [rec(
            "2026-12-09 14:00:00",
            "운행시작",
            "A (01001)",
            "나",
            "서울2"
        )]
    );
    assert!(events.contains(&Event::Skipped {
        route: "가".into()
    }));
    // 다음 갱신은 계속된다: 이번에는 가 노선의 도착 조회가 깨짐 → 출발은 기록하고 건너뛴다
    server.expect(vec![
        pos1("R1", &[("서울1", "ST1", "20261209140100")]),
        slst("R1"),
        broken_pos2("R1"),
        broken_pos2("R1"),
        pos1("R2", &[]),
        pos2("R2", &[]),
    ]);
    let events = judge.step(&mut client, at(14, 1));
    server.check("다음 갱신");
    assert_eq!(
        records(&events),
        [rec(
            "2026-12-09 14:01:00",
            "운행시작",
            "A (01001)",
            "가",
            "서울1"
        )]
    );
    assert!(events.contains(&Event::Skipped {
        route: "가".into()
    }));
    assert!(!events.contains(&Event::Skipped {
        route: "나".into()
    }));
}

fn broken_pos2(rid: &str) -> Call {
    call(
        "/buspos/getBusPosByRouteSt",
        &[("busRouteId", rid), ("startOrd", "1"), ("endOrd", "6")],
        "<ServiceResult><msgHeader>".into(),
    )
}

/// 버스: (차량번호, 마지막 정류소 ID, 종점까지 남은 분)
fn pos1_eta(rid: &str, list: &[(&str, &str, i64)]) -> Call {
    let secs: Vec<String> = list.iter().map(|(_, _, m)| (m * 60).to_string()).collect();
    let items: Vec<Vec<(&str, &str)>> = list
        .iter()
        .zip(&secs)
        .map(|((car, stn, _), s)| {
            vec![
                ("plainNo", *car),
                ("lastStnId", *stn),
                ("lastStTm", s.as_str()),
                ("dataTm", ""),
            ]
        })
        .collect();
    call(
        "/buspos/getBusPosByRtid",
        &[("busRouteId", rid)],
        ok(&items),
    )
}

/// 첫 갱신: 노선 위치를 처음 받는다 (그때 본 버스는 1번째만 출발, DBR D094).
/// 서울0이 1번째에 있어 한 바퀴 시간은 120분.
fn look_once(server: &Server, client: &mut Client, judge: &mut Judge) {
    server.expect(vec![
        pos1_eta("R1", &[("서울0", "ST1", 120)]),
        slst("R1"),
        pos2("R1", &[]),
    ]);
    let got = records(&judge.step(client, at(13, 50)));
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].car, "서울0");
    server.check("첫 갱신");
}

/// 기록과 도착 누락 관찰을 (시각 HH:MM, 구분, 정류소)로
fn rows(events: &[Event]) -> Vec<(String, String, String)> {
    events
        .iter()
        .filter_map(|e| {
            if let Event::Record { record, .. } | Event::Observed(record) = e {
                Some(record.clone())
            } else if let Event::DepartureFixed { new, .. } = e {
                Some(Record {
                    kind: "출발 고침".into(),
                    ..new.clone()
                })
            } else if let Event::DepartureCancelled(record) = e {
                Some(Record {
                    kind: "출발 지움".into(),
                    ..record.clone()
                })
            } else {
                None
            }
        })
        .map(|r| (r.time[11..16].to_owned(), r.kind.clone(), r.stop.clone()))
        .collect()
}

/// 서울1 한 대를 차례로 보며 기록·관찰된 (시각, 구분, 정류소)를 모은다. 정류소가 `ST6`이면 POS2 종점 도착, `-`이면 안 보임.
fn trip_records(steps: &[((u32, u32), &str, i64)]) -> Vec<(String, String, String)> {
    let server = Server::start();
    let mut client = server.client();
    let mut judge = Judge::new(at(14, 0));
    init(&server, &mut client, &mut judge, &[("R1", "가")]);
    look_once(&server, &mut client, &mut judge);
    let mut got = Vec::new();
    for &((h, m), stn, eta) in steps {
        let arrive = stn == "ST6" || stn == "-";
        // 종점이면 POS1에 버스가 없어 지도용 정류소 조회도 없다
        server.expect(if arrive {
            vec![pos1_eta("R1", &[]), pos2("R1", &[("서울1", stn, "")])]
        } else {
            vec![
                pos1_eta("R1", &[("서울1", stn, eta)]),
                slst("R1"),
                pos2("R1", &[]),
            ]
        });
        got.extend(rows(&judge.step(&mut client, at(h, m))));
        server.check("갱신");
    }
    got
}

fn row(time: &str, kind: &str, stop: &str) -> (String, String, String) {
    (time.into(), kind.into(), stop.into())
}

#[test]
fn departure_once_per_trip_from_first_seen_stop() {
    // 3번째에서 처음 봄 → 출발 1건, 앞으로 가거나 1개 뒤로 튀어도 같은 바퀴, 도착 뒤 1번째 → 새 바퀴
    let got = trip_records(&[
        ((14, 0), "ST3", 60),
        ((14, 1), "ST4", 59),
        ((14, 2), "ST3", 58),
        ((14, 50), "ST5", 5),
        ((14, 55), "ST6", 0),
        ((15, 0), "ST1", 60),
    ]);
    assert_eq!(
        got,
        [
            row("14:00", "운행시작", "C (01003) · 3번째 정류소"),
            row("14:55", "운행종료", "F (01006)"),
            row("15:00", "운행시작", "A (01001)"),
        ]
    );
}

#[test]
fn bus_already_running_at_first_look_has_no_departure() {
    // 처음 받은 위치: 6번째의 서울1은 출발 없이 바퀴만 열려 도착은 남는다.
    // 다음 갱신에 새로 나타난 서울2는 6번째여도 출발 (DBR D094). 2~5번째도 6번째와 같다 (첫 시험의 서울3)
    let server = Server::start();
    let mut client = server.client();
    let mut judge = Judge::new(at(14, 0));
    init(&server, &mut client, &mut judge, &[("R1", "가")]);
    let mut got = Vec::new();
    for (m, car, arrived) in [
        (0, "서울1", &[][..]),
        (1, "서울2", &[("서울1", "ST6", "")][..]),
    ] {
        server.expect(vec![
            pos1_eta("R1", &[(car, "ST6", 1)]),
            slst("R1"),
            pos2("R1", arrived),
        ]);
        got.extend(
            records(&judge.step(&mut client, at(14, m)))
                .into_iter()
                .map(|r| (r.time[11..16].to_owned(), r.kind, r.stop, r.car)),
        );
        server.check("갱신");
    }
    let row = |t: &str, k: &str, s: &str, c: &str| (t.into(), k.into(), s.into(), c.into());
    assert_eq!(
        got,
        [
            row("14:01", "운행시작", "F (01006) · 6번째 정류소", "서울2"),
            row("14:01", "운행종료", "F (01006)", "서울1"),
        ]
    );
}

#[test]
fn open_trip_is_observed_at_service_end() {
    // 22:50 처음 본 서울0(1번째, 출발)·서울1(3번째, 출발 없이 바퀴만) → 23:40 버스 없고 운행 시간 밖,
    // 종점 도착도 없고 남은 시간+30분이 지남: 둘 다 도착 누락
    let server = Server::start();
    let mut client = server.client();
    let mut judge = Judge::new(at(22, 50));
    init(&server, &mut client, &mut judge, &[("R1", "가")]);
    server.expect(vec![
        pos1_eta("R1", &[("서울0", "ST1", 10), ("서울1", "ST3", 5)]),
        slst("R1"),
        pos2("R1", &[]),
    ]);
    assert_eq!(
        rows(&judge.step(&mut client, at(22, 50))),
        [row("22:50", "운행시작", "A (01001)")]
    );
    server.check("22:50");
    server.expect(closed_calls());
    let events = judge.step(&mut client, at(23, 40));
    server.check("23:40");
    assert_eq!(
        rows(&events),
        [
            row("22:50", "종점도착 누락", "A (01001)"),
            row("22:50", "종점도착 누락", "C (01003) · 3번째 정류소"),
        ]
    );
    // 운행 종료를 알리기 전에 닫는다
    let [_, _, Event::Observed(r), Event::Suspended { .. }] = &events[..] else {
        panic!("{events:?}")
    };
    assert_eq!((r.route.as_str(), r.car.as_str()), ("가", "서울1"));
    // 다시 닫지 않는다
    assert_eq!(rows(&judge.finish(at(23, 59))), []);
}

#[test]
fn last_bus_arrival_is_recorded_before_service_end() {
    // 막차가 종점에 들어가면 POS1에서 빠지고 같은 갱신의 POS2에 종점으로 나온다: 도착 누락이 아니라 운행종료
    let server = Server::start();
    let mut client = server.client();
    let mut judge = Judge::new(at(22, 50));
    init(&server, &mut client, &mut judge, &[("R1", "가")]);
    server.expect(vec![
        pos1_eta("R1", &[("서울1", "ST5", 2)]),
        slst("R1"),
        pos2("R1", &[]),
    ]);
    assert_eq!(rows(&judge.step(&mut client, at(22, 50))), []);
    server.check("22:50");
    server.expect(vec![
        pos1_eta("R1", &[]),
        pos2("R1", &[("서울1", "ST6", "")]),
    ]);
    let events = judge.step(&mut client, at(23, 40));
    server.check("23:40");
    assert_eq!(rows(&events), [row("23:40", "운행종료", "F (01006)")]);
    assert!(
        matches!(events.last(), Some(Event::Suspended { .. })),
        "{events:?}"
    );
}

#[test]
fn service_end_waits_for_arrival_until_eta_plus_30_minutes() {
    // 23:00 3번째에서 본 서울1(남은 20분) → 23:40 운행 시간 밖이지만 종점 도착을 23:50까지 기다린다 (정지 안 함)
    let server = Server::start();
    let mut client = server.client();
    let mut judge = Judge::new(at(23, 0));
    init(&server, &mut client, &mut judge, &[("R1", "가")]);
    server.expect(vec![
        pos1_eta("R1", &[("서울1", "ST3", 20)]),
        slst("R1"),
        pos2("R1", &[]),
    ]);
    assert_eq!(rows(&judge.step(&mut client, at(23, 0))), []);
    server.check("23:00");
    server.expect(closed_calls());
    assert_eq!(judge.step(&mut client, at(23, 40)), [cleared()]);
    server.check("23:40");
    server.expect(closed_calls());
    let events = judge.step(&mut client, at(23, 51));
    server.check("23:51");
    assert_eq!(
        rows(&events),
        [row("23:00", "종점도착 누락", "C (01003) · 3번째 정류소")]
    );
    assert!(
        matches!(events.last(), Some(Event::Suspended { .. })),
        "{events:?}"
    );
}

#[test]
fn service_end_waits_at_most_10_minutes_after_route_is_empty() {
    // 23:00 2번째에서 본 서울1(남은 180분)이 노선 중간에서 사라짐: 남은 시간과 상관없이 버스 0대가 10분 이어지면 끝낸다 (DBR D139)
    let server = Server::start();
    let mut client = server.client();
    let mut judge = Judge::new(at(23, 0));
    init(&server, &mut client, &mut judge, &[("R1", "가")]);
    // 23:20에 비었다가 23:25에 다시 보이면 10분을 새로 센다
    for (m, seen) in [(0, true), (20, false), (25, true), (40, false), (49, false)] {
        if seen {
            server.expect(vec![
                pos1_eta("R1", &[("서울1", "ST2", 180)]),
                slst("R1"),
                pos2("R1", &[]),
            ]);
        } else {
            server.expect(closed_calls());
        }
        let events = judge.step(&mut client, at(23, m));
        server.check("기다림");
        assert_eq!(rows(&events), [], "23:{m}");
        assert!(
            !events.iter().any(|e| matches!(e, Event::Suspended { .. })),
            "23:{m}"
        );
    }
    server.expect(closed_calls());
    let events = judge.step(&mut client, at(23, 50));
    server.check("23:50");
    assert_eq!(
        rows(&events),
        [row("23:25", "종점도착 누락", "B (01002) · 2번째 정류소")]
    );
    assert!(
        matches!(events.last(), Some(Event::Suspended { .. })),
        "{events:?}"
    );
}

#[test]
fn stop_observes_only_trips_past_eta_plus_30_minutes() {
    // 13:50에 본 서울0(남은 120분): 15:50+30분 = 16:20 전에 끄면 운행 중이라 누락이 아니다 (DBR D119)
    for (stop, want) in [
        (at(13, 51), vec![]),
        (at(16, 19), vec![]),
        (at(16, 20), vec![row("13:50", "종점도착 누락", "A (01001)")]),
    ] {
        let server = Server::start();
        let mut client = server.client();
        let mut judge = Judge::new(at(14, 0));
        init(&server, &mut client, &mut judge, &[("R1", "가")]);
        look_once(&server, &mut client, &mut judge);
        assert_eq!(rows(&judge.finish(stop)), want, "{stop}");
        assert_eq!(rows(&judge.finish(at(23, 0))), []);
    }
}

#[test]
fn open_trip_is_observed_when_business_day_changes() {
    // 02:50에 본 서울1(2번째)이 03:00 영업일이 바뀔 때 도착 누락. 그때 새로 나타난 서울2는 출발
    let server = Server::start();
    let mut client = server.client();
    let mut judge = Judge::new(at(2, 50));
    init(&server, &mut client, &mut judge, &[("R1", "가")]);
    let mut got = Vec::new();
    for (m, car, stn) in [((2, 50), "서울1", "ST2"), ((3, 0), "서울2", "ST1")] {
        server.expect(vec![
            pos1_eta("R1", &[(car, stn, 60)]),
            slst("R1"),
            pos2("R1", &[]),
        ]);
        got.extend(rows(&judge.step(&mut client, at(m.0, m.1))));
        server.check("갱신");
    }
    assert_eq!(
        got,
        [
            row("02:50", "종점도착 누락", "B (01002) · 2번째 정류소"),
            row("03:00", "운행시작", "A (01001)"),
        ]
    );
}

#[test]
fn bus_waiting_at_first_stop_departs_once() {
    let got = trip_records(&[
        ((14, 0), "ST1", 60),
        ((14, 20), "ST1", 60),
        ((14, 40), "ST1", 60),
    ]);
    assert_eq!(got, [row("14:00", "운행시작", "A (01001)")]);
}

#[test]
fn early_departure_moves_to_last_look_at_first_stop() {
    // 차고지에서 출발로 잡히고 26분 뒤 2번째: 1번째에 마지막으로 잡힌 때로 (DBR D145)
    let got = trip_records(&[
        ((14, 0), "ST1", 60),
        ((14, 1), "ST1", 0),
        ((14, 24), "ST1", 60),
        ((14, 26), "ST2", 58),
        ((14, 40), "ST3", 50),
    ]);
    assert_eq!(
        got,
        [
            row("14:00", "운행시작", "A (01001)"),
            row("14:24", "출발 고침", "A (01001)"),
        ]
    );
    // 1번째에 다시 잡히지 않았으면 2번째에 잡힌 때로
    let got = trip_records(&[((14, 0), "ST1", 60), ((14, 25), "ST2", 58)]);
    assert_eq!(
        got[1..],
        [row("14:25", "출발 고침", "B (01002) · 2번째 정류소")]
    );
    // 3·4번째면 그곳까지 갈 시간(줄어든 남은 시간)보다 10분 넘게 걸렸을 때 (DBR D148)
    for (stn, place) in [
        ("ST3", "C (01003) · 3번째 정류소"),
        ("ST4", "D (01004) · 4번째 정류소"),
    ] {
        let got = trip_records(&[((14, 0), "ST1", 60), ((14, 30), stn, 55)]);
        assert_eq!(got[1..], [row("14:30", "출발 고침", place)]);
    }
    // 1번째에 다시 잡힌 뒤 바로 3번째면 1번째에 마지막으로 잡힌 때
    let got = trip_records(&[
        ((14, 0), "ST1", 60),
        ((14, 24), "ST1", 60),
        ((14, 29), "ST3", 55),
    ]);
    assert_eq!(got[1..], [row("14:24", "출발 고침", "A (01001)")]);
}

/// (분, [(차, 정류소, 정류소에서 이동한 km)])
type Step<'a> = (u32, &'a [(&'a str, &'a str, &'a str)]);

/// 앞차 서울0이 13:50에 떠난 노선(배차간격 `term`분)에서 갱신마다 `steps`를 본다.
fn looks(term: &'static str, steps: &[Step]) -> Vec<Event> {
    let server = Server::start();
    let mut client = server.client();
    let mut judge = Judge::new(at(14, 0));
    let info = match term {
        "15" => |rid: &str| rinf_term(rid, "15"),
        "30" => |rid: &str| rinf_term(rid, "30"),
        _ => |rid: &str| rinf_term(rid, ""),
    };
    init_with(&server, &mut client, &mut judge, &[("R1", "가")], info);
    look_once(&server, &mut client, &mut judge);
    let mut got = Vec::new();
    for &(m, cars) in steps {
        let items: Vec<Vec<(&str, &str)>> = cars
            .iter()
            .map(|&(car, stn, dist)| {
                vec![
                    ("plainNo", car),
                    ("lastStnId", stn),
                    ("lastStTm", "3600"),
                    ("sectDist", dist),
                    ("dataTm", ""),
                ]
            })
            .collect();
        let mut calls = vec![call(
            "/buspos/getBusPosByRtid",
            &[("busRouteId", "R1")],
            ok(&items),
        )];
        if !cars.is_empty() {
            calls.push(slst("R1"));
        }
        calls.push(pos2("R1", &[]));
        server.expect(calls);
        got.extend(judge.step(&mut client, at(14, m)));
        server.check("갱신");
    }
    got
}

#[test]
fn bus_moving_before_second_stop_is_not_early() {
    let start = [row("14:00", "운행시작", "A (01001)")];
    // 앞차 간격이 짧아도, 길이 막혀 2번째까지 오래 걸려도 바로 달리기 시작했으면 그대로
    let got = looks(
        "30",
        &[
            (0, &[("서울1", "ST1", "0")]),
            (2, &[("서울1", "ST1", "0.225")]),
            (8, &[("서울1", "ST1", "0.785")]),
            (12, &[("서울1", "ST1", "0.855")]),
            (13, &[("서울1", "ST2", "0.029")]),
        ],
    );
    assert_eq!(rows(&got), start);
    // 달리는 것을 본 뒤 10분 넘게 안 보여도 그대로
    for stn in ["ST2", "ST3"] {
        let got = looks(
            "30",
            &[
                (0, &[("서울1", "ST1", "0")]),
                (2, &[("서울1", "ST1", "0.225")]),
                (14, &[("서울1", stn, "0")]),
            ],
        );
        assert_eq!(rows(&got), start, "{stn}");
    }
    // 차고지에 서 있다가 떠났으면 움직이기 전 마지막으로 잡힌 때로. 차고지에서 자리를 옮긴 것(0.11)은 서 있던 것
    let got = looks(
        "30",
        &[
            (0, &[("서울1", "ST1", "0")]),
            (5, &[("서울1", "ST1", "0.11")]),
            (6, &[("서울1", "ST1", "0.11")]),
            (7, &[("서울1", "ST1", "0.451")]),
            (8, &[("서울1", "ST2", "0.029")]),
        ],
    );
    assert_eq!(
        rows(&got),
        [start[0].clone(), row("14:06", "출발 고침", "A (01001)")]
    );
}

#[test]
fn departure_with_normal_gap_is_not_moved() {
    // 떠나자마자 막혀 150m 안에 12분 있었던 정상 버스 (12-30 BusR 361). 앞차와 10분, 배차간격 15분
    let stuck: &[Step] = &[
        (0, &[("서울1", "ST1", "0")]),
        (6, &[("서울1", "ST1", "0.05")]),
        (12, &[("서울1", "ST1", "0.12")]),
        (13, &[("서울1", "ST2", "0.029")]),
    ];
    let start = [row("14:00", "운행시작", "A (01001)")];
    assert_eq!(rows(&looks("15", stuck)), start);
    // 배차간격을 모르면 고치지 않는다
    assert_eq!(rows(&looks("", stuck)), start);
    // 앞차와의 간격이 배차간격의 절반보다 짧으면 고친다
    assert_eq!(
        rows(&looks("30", stuck))[1..],
        [row("14:12", "출발 고침", "A (01001)")]
    );
    // 간격이 정상이어도 그사이 다른 버스가 먼저 떠났으면 고친다
    let got = looks(
        "15",
        &[
            (0, &[("서울1", "ST1", "0")]),
            (8, &[("서울1", "ST1", "0"), ("서울2", "ST1", "0")]),
            (12, &[("서울1", "ST1", "0"), ("서울2", "ST2", "0")]),
            (14, &[("서울1", "ST2", "0"), ("서울2", "ST2", "0.3")]),
        ],
    );
    assert_eq!(
        rows(&got),
        [
            start[0].clone(),
            row("14:08", "운행시작", "A (01001)"),
            row("14:12", "출발 고침", "A (01001)"),
        ]
    );
    // 고친 출발이 다음 차의 앞차 간격이 된다: 14:12에서 6분 뒤라 배차간격 15분의 절반보다 짧음
    let got = looks(
        "15",
        &[
            (0, &[("서울1", "ST1", "0")]),
            (8, &[("서울1", "ST1", "0"), ("서울2", "ST2", "0")]),
            (12, &[("서울1", "ST1", "0")]),
            (13, &[("서울1", "ST2", "0")]),
            (18, &[("서울3", "ST1", "0")]),
        ],
    );
    let gap = got.iter().find_map(|e| {
        if let Event::Watched(w) = e
            && w.car == "서울3"
        {
            w.gap
        } else {
            None
        }
    });
    assert_eq!(gap, Some(chrono::TimeDelta::minutes(6)));
}

#[test]
fn strange_departure_is_watched_until_fifth_stop() {
    let seen = |events: &[Event]| -> Vec<(String, usize)> {
        events
            .iter()
            .filter_map(|e| {
                if let Event::Watched(w) = e {
                    Some(
                        w.look
                            .as_ref()
                            .map_or(("-".into(), 0), |l| (l.time[11..16].to_owned(), l.nth)),
                    )
                } else {
                    None
                }
            })
            .collect()
    };
    let want = |list: &[(&str, usize)]| -> Vec<(String, usize)> {
        list.iter().map(|(t, n)| ((*t).to_owned(), *n)).collect()
    };
    // 앞차 간격이 짧으면 처음부터. 안 보이면 한 번만 남긴다
    let got = looks(
        "30",
        &[
            (0, &[("서울1", "ST1", "0")]),
            (1, &[]),
            (2, &[]),
            (3, &[("서울1", "ST1", "0")]),
            (4, &[("서울1", "ST4", "0")]),
            (5, &[("서울1", "ST5", "0")]),
            (6, &[("서울1", "ST5", "0.1")]),
        ],
    );
    assert_eq!(
        seen(&got),
        want(&[
            ("14:00", 1),
            ("-", 0),
            ("14:03", 1),
            ("14:04", 4),
            ("14:05", 5)
        ])
    );
    // 간격이 정상이면 제자리에 3분 넘게 머문 때부터
    let got = looks(
        "15",
        &[
            (0, &[("서울1", "ST1", "0")]),
            (3, &[("서울1", "ST1", "0")]),
            (4, &[("서울1", "ST1", "0")]),
            (5, &[("서울1", "ST2", "0")]),
        ],
    );
    assert_eq!(seen(&got), want(&[("14:04", 1), ("14:05", 2)]));
    // 정상 버스는 남기지 않는다
    let got = looks(
        "15",
        &[
            (0, &[("서울1", "ST1", "0")]),
            (1, &[("서울1", "ST1", "0.3")]),
            (2, &[("서울1", "ST2", "0")]),
        ],
    );
    assert_eq!(seen(&got), []);
}

/// `from`부터 `to`까지 10분마다 버스가 안 보이는 갱신
fn unseen(from: u32, to: u32) -> impl Iterator<Item = ((u32, u32), &'static str, i64)> {
    (from..to).step_by(10).map(|m| ((m / 60, m % 60), "-", 0))
}

#[test]
fn departure_that_never_left_first_stop_is_removed() {
    // 14:00 차고지에서 잡힌 뒤 한 바퀴(120분)보다 오래 안 보이다 다시 출발 → 앞의 출발은 지우고 새 출발만 (DBR D147)
    let mut steps = vec![((14, 0), "ST1", 60)];
    steps.extend(unseen(850, 980));
    steps.extend([((16, 20), "ST1", 60), ((16, 22), "ST2", 58)]);
    let got = trip_records(&steps);
    assert_eq!(
        got,
        [
            row("14:00", "운행시작", "A (01001)"),
            row("14:00", "출발 지움", "A (01001)"),
            row("16:20", "운행시작", "A (01001)"),
        ]
    );
    // 그동안 위치를 못 받았으면(절전·통신 끊김) 떠났을 수 있으므로 지우지 않고 도착 누락
    let got = trip_records(&[((14, 0), "ST1", 60), ((16, 20), "ST1", 60)]);
    assert_eq!(got[1], row("14:00", "종점도착 누락", "A (01001)"));
    // 끊긴 뒤 다시 받아 왔어도 마찬가지
    let mut steps = vec![((14, 0), "ST1", 60)];
    steps.extend(unseen(880, 980));
    steps.push(((16, 20), "ST1", 60));
    assert_eq!(
        trip_records(&steps)[1],
        row("14:00", "종점도착 누락", "A (01001)")
    );
    // 1번째를 떠난 바퀴는 그대로 도착 누락
    let mut steps = vec![((14, 0), "ST1", 60), ((14, 2), "ST2", 58)];
    steps.extend(unseen(850, 980));
    steps.push(((16, 20), "ST1", 60));
    assert_eq!(
        trip_records(&steps)[1],
        row("14:02", "종점도착 누락", "B (01002) · 2번째 정류소")
    );
}

#[test]
fn departure_that_never_left_first_stop_is_removed_at_stop() {
    // 하루가 끝날 때까지 떠나지 않은 출발: 끝낼 때 지운다. 끊겼다가 끄면 도착 누락 (DBR D147)
    for (last, kind) in [(1000, "출발 지움"), (950, "종점도착 누락")] {
        let server = Server::start();
        let mut client = server.client();
        let mut judge = Judge::new(at(14, 0));
        init(&server, &mut client, &mut judge, &[("R1", "가")]);
        look_once(&server, &mut client, &mut judge);
        for ((h, m), stn, _) in unseen(840, last) {
            server.expect(vec![pos1_eta("R1", &[]), pos2("R1", &[("서울0", stn, "")])]);
            assert_eq!(rows(&judge.step(&mut client, at(h, m))), []);
        }
        assert_eq!(
            rows(&judge.finish(at(16, 35))),
            [row("13:50", kind, "A (01001)")]
        );
    }
}

#[test]
fn normal_departure_is_not_moved() {
    let start = [row("14:00", "운행시작", "A (01001)")];
    // 안 보이다 10분 안에 2번째에 나타나면 그대로
    let got = trip_records(&[((14, 0), "ST1", 60), ((14, 10), "ST2", 58)]);
    assert_eq!(got, start);
    // 신호가 끊겼다가 3번째 이후에 나타나도 그곳까지 갈 시간만큼 지났으면 그대로 (DBR D148)
    for (m, stn, eta) in [
        (30, "ST4", 30),
        (15, "ST3", 55),
        // 남은 시간이 1번째에서보다 늘어난 이상한 값, 5번째 이후는 비교하지 않는다
        (30, "ST3", 90),
        (30, "ST5", 55),
    ] {
        let got = trip_records(&[((14, 0), "ST1", 60), ((14, m), stn, eta)]);
        assert_eq!(got, start, "{stn} {eta}");
    }
    // 1번째 다음에 바로 종점 도착이 잡힌 바퀴는 끝났으므로 그대로
    let got = trip_records(&[
        ((14, 0), "ST1", 60),
        ((14, 50), "ST6", 0),
        ((14, 51), "ST5", 1),
    ]);
    assert_eq!(
        got,
        [start[0].clone(), row("14:50", "운행종료", "F (01006)")]
    );
}

#[test]
fn missed_arrival_new_trip_when_stop_goes_back_3() {
    // 5번째(남은 10분) 뒤 도착을 놓치고 20분 뒤 2번째 → 새 바퀴 (DBR D094 ②)
    let got = trip_records(&[((14, 0), "ST5", 10), ((14, 20), "ST2", 60)]);
    assert_eq!(
        got,
        [
            row("14:00", "운행시작", "E (01005) · 5번째 정류소"),
            row("14:00", "종점도착 누락", "E (01005) · 5번째 정류소"),
            row("14:20", "운행시작", "B (01002) · 2번째 정류소"),
        ]
    );
}

#[test]
fn missed_arrival_new_trip_after_one_trip_time() {
    // 2번째에서 사라졌다가 4번째로: 한 바퀴(120분) 안이면 같은 바퀴, 넘으면 새 바퀴 (DBR D094 ③)
    let same = trip_records(&[((14, 0), "ST2", 10), ((16, 0), "ST4", 10)]);
    assert_eq!(same, [row("14:00", "운행시작", "B (01002) · 2번째 정류소")]);
    let new = trip_records(&[((14, 0), "ST2", 10), ((16, 1), "ST4", 10)]);
    assert_eq!(
        new,
        [
            row("14:00", "운행시작", "B (01002) · 2번째 정류소"),
            row("14:00", "종점도착 누락", "B (01002) · 2번째 정류소"),
            row("16:01", "운행시작", "D (01004) · 4번째 정류소"),
        ]
    );
}

#[test]
fn too_short_trip_time_does_not_restart_every_bus() {
    // 1번째 정류소 버스가 남은 시간을 0에 가깝게(1분) 보내도, 2분마다 보이는 버스는 같은 바퀴 (DBR D134)
    let server = Server::start();
    let mut client = server.client();
    let mut judge = Judge::new(at(14, 0));
    init(&server, &mut client, &mut judge, &[("R1", "가")]);
    look_once(&server, &mut client, &mut judge);
    let mut got = Vec::new();
    for m in [0, 2, 4] {
        server.expect(vec![
            pos1_eta("R1", &[("서울9", "ST1", 1), ("서울1", "ST3", 60)]),
            slst("R1"),
            pos2("R1", &[]),
        ]);
        got.extend(rows(&judge.step(&mut client, at(14, m))));
        server.check("갱신");
    }
    assert_eq!(
        got,
        [
            row("14:00", "운행시작", "A (01001)"),
            row("14:00", "운행시작", "C (01003) · 3번째 정류소"),
        ]
    );
}

#[test]
fn detour_skipping_stops_stays_one_trip() {
    // 3번째(남은 20분)에서 사라져 우회, 55분 뒤 정류소를 건너뛰고 5번째에서 다시 나타나 종점 도착
    let got = trip_records(&[
        ((14, 0), "ST3", 20),
        ((14, 55), "ST5", 5),
        ((15, 5), "ST6", 0),
    ]);
    assert_eq!(
        got,
        [
            row("14:00", "운행시작", "C (01003) · 3번째 정류소"),
            row("15:05", "운행종료", "F (01006)"),
        ]
    );
}

#[test]
fn detour_back_to_earlier_stop_soon_stays_one_trip() {
    // 5번째(남은 60분)에서 10분 뒤 2번째로: 종점에 다녀올 시간(남은 시간의 절반)이 안 돼 같은 바퀴 (DBR D094 ②)
    let got = trip_records(&[((14, 0), "ST5", 60), ((14, 10), "ST2", 60)]);
    assert_eq!(got, [row("14:00", "운행시작", "E (01005) · 5번째 정류소")]);
}

#[test]
fn without_trip_time_falls_back_to_eta_plus_30_minutes() {
    // 1번째 정류소 버스를 아직 못 봐 한 바퀴 시간을 모름: 남은 10분+30분을 넘긴 41분 뒤면 새 바퀴
    let server = Server::start();
    let mut client = server.client();
    let mut judge = Judge::new(at(14, 0));
    init(&server, &mut client, &mut judge, &[("R1", "가")]);
    let mut got = Vec::new();
    for ((h, m), stn) in [((14, 0), "ST2"), ((14, 41), "ST4")] {
        server.expect(vec![
            pos1_eta("R1", &[("서울1", stn, 10)]),
            slst("R1"),
            pos2("R1", &[]),
        ]);
        got.extend(rows(&judge.step(&mut client, at(h, m))));
        server.check("갱신");
    }
    assert_eq!(
        got,
        [
            row("14:00", "종점도착 누락", "B (01002) · 2번째 정류소"),
            row("14:41", "운행시작", "D (01004) · 4번째 정류소"),
        ]
    );
}

#[test]
fn closed_route_stops_polling_until_5_minutes_before_first_bus() {
    let server = Server::start();
    let mut client = server.client();
    let mut judge = Judge::new(at(1, 0));
    init(&server, &mut client, &mut judge, &[("R1", "가")]);
    // 01:00 버스 없음, 운행 시간(04:25~23:30) 밖 → 04:25까지 정지. 도착 조회 결과 없음이면 원본처럼 첫차를 묻는다
    server.expect(vec![
        no_data("/buspos/getBusPosByRtid", &[("busRouteId", "R1")]),
        no_data(
            "/buspos/getBusPosByRouteSt",
            &[("busRouteId", "R1"), ("startOrd", "1"), ("endOrd", "6")],
        ),
        rinf("R1"),
    ]);
    let events = judge.step(&mut client, at(1, 0));
    server.check("01:00");
    assert_eq!(
        events,
        [
            cleared(),
            Event::Suspended {
                route: "가".into(),
                first: "04:30".into()
            }
        ]
    );
    // 정지 중에는 아무것도 부르지 않는다
    assert_eq!(judge.step(&mut client, at(4, 24)), []);
    server.check("04:24");
    server.expect(vec![
        pos1("R1", &[("서울1", "ST1", "")]),
        slst("R1"),
        pos2("R1", &[]),
    ]);
    let events = judge.step(&mut client, at(4, 25));
    server.check("04:25");
    assert_eq!(records(&events).len(), 1);
}

/// 버스가 없어 지도에서 버스를 지운다 (원본 `sig_clear_map`)
fn cleared() -> Event {
    Event::MapCleared {
        route: "가".into()
    }
}

fn closed_calls() -> Vec<Call> {
    vec![
        no_data("/buspos/getBusPosByRtid", &[("busRouteId", "R1")]),
        no_data(
            "/buspos/getBusPosByRouteSt",
            &[("busRouteId", "R1"), ("startOrd", "1"), ("endOrd", "6")],
        ),
        rinf("R1"),
    ]
}

fn on(day: u32, h: u32, m: u32) -> NaiveDateTime {
    NaiveDate::from_ymd_opt(2026, 12, day)
        .expect("날짜")
        .and_hms_opt(h, m, 0)
        .expect("시각")
}

#[test]
fn new_day_releases_suspended_routes() {
    let server = Server::start();
    let mut client = server.client();
    let mut judge = Judge::new(on(9, 23, 50));
    init(&server, &mut client, &mut judge, &[("R1", "가")]);
    server.expect(closed_calls());
    let suspended = Event::Suspended {
        route: "가".into(),
        first: "04:30".into(),
    };
    assert_eq!(
        judge.step(&mut client, on(9, 23, 50)),
        [cleared(), suspended.clone()]
    );
    assert_eq!(judge.resume_at(), Some(on(10, 4, 25)));
    server.check("23:50");
    // 다음 날 04:25까지 정지였지만 날짜가 바뀌면 원본처럼 풀고 다시 묻는다
    server.expect(closed_calls());
    assert_eq!(
        judge.step(&mut client, on(10, 0, 10)),
        [Event::NewDay, cleared(), suspended]
    );
    server.check("00:10");
}

#[test]
fn unknown_first_bus_is_asked_and_bad_one_waits_30_minutes() {
    // 노선 정보에 첫차·막차가 없으면 버스가 없을 때 첫차를 물어 그 5분 전까지 정지
    let server = Server::start();
    let mut client = server.client();
    let mut judge = Judge::new(at(14, 0));
    let empty = |rid: &str| {
        call(
            "/busRouteInfo/getRouteInfo",
            &[("busRouteId", rid)],
            ok(&[vec![("routeType", "3")]]),
        )
    };
    init_with(&server, &mut client, &mut judge, &[("R1", "가")], empty);
    // 운행 종료는 도착 판정 뒤에 보므로 첫차 조회는 마지막 (DBR D099)
    let mut calls = closed_calls();
    calls.push(rinf("R1"));
    server.expect(calls);
    assert_eq!(
        judge.step(&mut client, at(14, 0)),
        [
            cleared(),
            Event::Suspended {
                route: "가".into(),
                first: "04:30".into(),
            }
        ]
    );
    server.check("첫차 조회");

    // 첫차 형식이 틀리면 30분 정지 (로그 없음)
    let server = Server::start();
    let mut client = server.client();
    let mut judge = Judge::new(at(14, 0));
    let bad = |rid: &str| {
        call(
            "/busRouteInfo/getRouteInfo",
            &[("busRouteId", rid)],
            ok(&[vec![("firstBusTm", "9999")]]),
        )
    };
    init_with(&server, &mut client, &mut judge, &[("R1", "가")], bad);
    server.expect(closed_calls());
    assert_eq!(judge.step(&mut client, at(14, 0)), [cleared()]);
    server.check("14:00");
    assert_eq!(judge.step(&mut client, at(14, 29)), []);
    server.check("14:29");
    server.expect(closed_calls());
    assert_eq!(judge.step(&mut client, at(14, 30)), [cleared()]);
    server.check("14:30");
}

#[test]
fn limit_warning_reaches_caller() {
    let server = Server::start();
    let mut client = server.client();
    let mut judge = Judge::new(at(14, 0));
    init(&server, &mut client, &mut judge, &[("R1", "가")]);
    let limit = || {
        call(
            "/buspos/getBusPosByRtid",
            &[("busRouteId", "R1")],
            "<ServiceResult><msgHeader><headerCd>22</headerCd><headerMsg>LIMITED NUMBER OF SERVICE REQUESTS EXCEEDS ERROR.</headerMsg></msgHeader></ServiceResult>".into(),
        )
    };
    server.expect(vec![limit(), limit()]);
    assert_eq!(
        judge.step(&mut client, at(14, 0)),
        [
            Event::LimitWarning,
            Event::Skipped {
                route: "가".into()
            }
        ]
    );
    server.check("한도 초과");
}

#[test]
fn checked_route_goes_back_to_its_list_place() {
    let server = Server::start();
    let mut client = server.client();
    let mut judge = Judge::new(at(10, 0));
    init(
        &server,
        &mut client,
        &mut judge,
        &[("R1", "1"), ("R2", "2"), ("R3", "3")],
    );
    let ids = |j: &Judge| j.routes().iter().map(|r| r.id.clone()).collect::<Vec<_>>();
    judge.remove_route("R2");
    assert_eq!(ids(&judge), ["R1", "R3"]);
    server.expect(vec![slst("R2"), rinf("R2"), slst("RX"), rinf("RX")]);
    let events = judge.add_route(&mut client, "R2", "2");
    assert!(matches!(&events[..], [Event::RouteLoaded(r)] if r.name == "2"));
    // 목록에 없는 노선은 맨 뒤
    judge.add_route(&mut client, "RX", "X");
    server.check("노선 추가");
    assert_eq!(ids(&judge), ["R1", "R2", "R3", "RX"]);
}
