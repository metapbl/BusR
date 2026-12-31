//! 운행 판정 (busr 원본 【6-21】 노선 불러오기, 【6-38】 `_process_routes`, 【6-39】 `_record`).
//!
//! 갱신마다 [`Judge::step`]을 부른다. 출발: 새 바퀴의 버스를 처음 본 정류소에서 운행시작 (한 바퀴에 한 번, DBR D094).
//! 도착: 운행 중인 바퀴의 버스가 종점에 있으면 운행종료 (30분 안 중복 없음). 운행 시간이 끝난 노선은 첫차 5분 전까지
//! 위치를 묻지 않는다.

use std::collections::HashMap;

use chrono::{NaiveDate, NaiveDateTime, NaiveTime, TimeDelta};

use crate::api::{Client, Endpoint, Item, Reply};
use crate::day::business_day_of;
use crate::xlsx::Record;

/// 노선 종류 코드 → 이름 (원본 【2-5】 `ROUTE_TYPE_LABEL`, 없는 코드는 "기타"). 파일 이름 태그와 지도 배지에 쓴다.
#[must_use]
pub fn type_label(rtype: &str) -> &'static str {
    match rtype {
        "1" => "공항",
        "2" => "마을",
        "3" => "간선",
        "4" => "지선",
        "5" => "순환",
        "6" => "광역",
        "7" => "인천",
        "8" => "경기",
        "9" => "폐지",
        "0" => "공용",
        _ => "기타",
    }
}

/// 판정이 알리는 일. 화면은 이것으로 로그·기록 표를 만든다.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// 운행 기록 한 행. `status`: 로그·기록 표에 쓰는 "[정류소(번호) 출발]" 같은 설명
    Record { record: Record, status: String },
    /// 도착을 놓친 바퀴 (DBR D093): 마지막으로 본 시각·정류소(순번). `kind`는 "종점도착 누락"
    Observed(Record),
    /// 이미 알린 운행시작 `old`가 차고지에서 일찍 잡힌 것이어서 `new`로 고친다 (DBR D145, DBR D148, DBR D160)
    DepartureFixed { old: Record, new: Record },
    /// 이미 알린 운행시작이 1번째 정류소를 떠나지 않아 지운다 (DBR D147)
    DepartureCancelled(Record),
    /// 출발이 이상한 버스의 이동 과정 (DBR D160). 로그 파일에만 남긴다
    Watched(Watched),
    /// 운행이 끝나 첫차 `first` 5분 전까지 위치 조회를 멈춘다
    Suspended { route: String, first: String },
    /// 모든 인증키가 호출 한도를 넘었다 (하루 1회)
    LimitWarning,
    /// 날짜가 바뀌어 호출 현황을 넘기고 조회 정지를 풀었다
    NewDay,
    /// 판정할 노선 하나를 준비했다 (원본 【6-21】·【6-22】 노선 정보 로그, 지도 정류소)
    RouteLoaded(Box<Route>),
    /// 버스가 있어 지도를 갱신한다 (원본 `sig_sect_speeds`·`sig_update_map`).
    /// `speeds`: 정류소 순번 → 구간 속도 km/h (값이 비면 -1), `buses`: 위치 조회(POS1) 항목 그대로
    Map {
        route: String,
        speeds: HashMap<i64, f64>,
        buses: Vec<Item>,
    },
    /// 버스가 없어 지도에서 버스를 지운다 (원본 `sig_clear_map`)
    MapCleared { route: String },
    /// 정류소 목록을 못 받아 이 노선은 출발·도착을 판정하지 못한다
    NoStations { route: String },
    /// 위치 조회가 실패해(깨진 응답·타임아웃 등) 이번 갱신에서 이 노선을 건너뛴다 (PRD F2, 원본은 로그 없이 건너뜀)
    Skipped { route: String },
}

/// 출발이 이상한 버스를 한 번 본 것 (DBR D160).
#[derive(Debug, Clone, PartialEq)]
pub struct Watched {
    pub route: String,
    pub car: String,
    /// 처음에 운행시작으로 적은 시각
    pub start: String,
    /// 그때 앞차 출발과의 간격
    pub gap: Option<TimeDelta>,
    /// 지금 위치. 안 보이면 없음
    pub look: Option<Look>,
}

/// 위치 한 번 (POS1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Look {
    pub time: String,
    /// 마지막으로 지난 정류소가 몇 번째인지. 모르는 정류소면 0
    pub nth: usize,
    /// 그 정류소에서 이동한 거리 km (`sectDist` 글자 그대로)
    pub dist: String,
    /// 종점 도착까지 남은 예상 초 (`lastStTm` 글자 그대로)
    pub eta: String,
}

/// 정류소 하나 (원본 【6-21】 `stops` 항목).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Stop {
    /// 순번 (`seq`, 숫자가 아니면 목록 위치)
    pub seq: u64,
    pub name: String,
    /// 정류소 번호 (`arsId`)
    pub ars: String,
    /// 정류소 ID (`station`, 위치 응답의 `lastStnId`와 비교)
    pub id: String,
    /// 회차 정류소 (`transYn`이 Y)
    pub turn: bool,
    /// 앞 정류소부터 거리 m (`fullSectDist` 글자 그대로)
    pub dist: String,
}

/// 노선 정보 (DBR 원본 `_load_route_detail`의 반환).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Route {
    pub name: String,
    pub id: String,
    /// 정류소 목록, 순번 순 (지도)
    pub stations: Vec<Stop>,
    /// 노선 종류 코드 (`routeType`, 없으면 "3")
    pub rtype: String,
    /// 노선 길이 (`length` 글자 그대로)
    pub length: String,
    /// 배차간격 분 (`term` 글자 그대로)
    pub term: String,
    /// 기점·종점 이름 (`stStationNm`·`edStationNm`, 지도 머리 줄). 종점은 돌아 나오는 곳이라 마지막 정류소와 다를 수 있다
    pub start: String,
    pub end: String,
    /// 운수사 (`corpNm`, 없으면 서울시내버스. 공동배차 노선은 `Session`이 모든 회사로 바꾼다)
    pub corp: String,
    /// 정류소 수, 목록을 못 받으면 100 (도착 조회 구간 끝)
    stop_count: usize,
    /// 첫 정류소 (로그·지도)
    first: Stop,
    /// 종점 (도착 판정)
    last: Stop,
    /// 첫차·막차 "HH:MM"
    pub first_bus: Option<String>,
    pub last_bus: Option<String>,
}

impl Route {
    /// 첫 정류소 (이름·번호가 비면 "?")
    #[must_use]
    pub fn first_stop(&self) -> &Stop {
        &self.first
    }

    /// 종점 (이름·번호가 비면 "?")
    #[must_use]
    pub fn last_stop(&self) -> &Stop {
        &self.last
    }

    /// 앞차와의 간격이 배차간격의 절반보다 짧은가. 배차간격을 모르면 아니다 (DBR D160)
    fn is_short(&self, gap: TimeDelta) -> bool {
        let term: i64 = self.term.trim().parse().unwrap_or(0);
        gap * 2 < TimeDelta::minutes(term)
    }
}

/// 하루 종일 도는 판정 상태.
#[derive(Debug)]
pub struct Judge {
    route_list: Vec<(String, String)>,
    /// 노선 ID → 검색 응답의 노선 종류 코드 (`routeType`, 노선 목록 묶음 DBR D085)
    route_types: HashMap<String, String>,
    routes: Vec<Route>,
    /// (노선 ID, 차량번호) → 마지막 도착 기록 시각 (30분 중복 방지)
    last_logs: HashMap<(String, String), NaiveDateTime>,
    /// (노선 ID, 차량번호) → 바퀴 상태 (DBR D094)
    trips: HashMap<(String, String), Trip>,
    /// 위치를 한 번이라도 받은 노선 ID (그때 본 버스는 1번째만 출발, DBR D094) → 끊김 없이 받아 온 (처음, 마지막) 시각 (DBR D147)
    watched: HashMap<String, (NaiveDateTime, NaiveDateTime)>,
    /// 노선 ID → 버스가 0대가 된 시각. 버스가 보이면 지운다 (DBR D139)
    empty_since: HashMap<String, NaiveDateTime>,
    /// 노선 ID → 한 바퀴 예상 초: 가장 최근 1번째 정류소 버스의 `lastStTm` (DBR D094 ③)
    full: HashMap<String, i64>,
    /// 노선 ID → 최근 2시간의 (출발 시각, 차량번호). 앞차와의 간격을 본다 (DBR D160)
    starts: HashMap<String, Vec<(NaiveDateTime, String)>>,
    /// 노선 ID → 위치 조회를 다시 할 시각
    suspend_until: HashMap<String, NaiveDateTime>,
    last_date: NaiveDate,
    events: Vec<Event>,
}

impl Judge {
    #[must_use]
    pub fn new(now: NaiveDateTime) -> Self {
        Self {
            route_list: Vec::new(),
            route_types: HashMap::new(),
            routes: Vec::new(),
            last_logs: HashMap::new(),
            trips: HashMap::new(),
            watched: HashMap::new(),
            empty_since: HashMap::new(),
            full: HashMap::new(),
            starts: HashMap::new(),
            suspend_until: HashMap::new(),
            last_date: now.date(),
            events: Vec::new(),
        }
    }

    /// 노선 ID → 노선 정보(RINF)의 노선 종류 코드 (없으면 "3").
    #[must_use]
    pub fn route_types(&self) -> &HashMap<String, String> {
        &self.route_types
    }

    /// 판정하는 노선들.
    #[must_use]
    pub fn routes(&self) -> &[Route] {
        &self.routes
    }

    /// 노선 준비 (원본 【6-21】을 고른 노선마다). `selected`: 기록할 노선 (ID, 이름), 고른 순서.
    /// 운수사 검색 없이 고른 노선 ID 그대로 불러온다 (D014, 원본은 노선 검색 창에서 한 노선을 고른다).
    pub fn init_routes(&mut self, api: &mut Client, selected: &[(String, String)]) -> Vec<Event> {
        self.routes = selected
            .iter()
            .map(|(id, name)| self.load_route(api, name, id))
            .collect();
        self.route_types = self
            .routes
            .iter()
            .map(|r| (r.id.clone(), r.rtype.clone()))
            .collect();
        self.route_list = selected.to_vec();
        std::mem::take(&mut self.events)
    }

    /// 노선 목록에서 체크한 노선 하나를 준비해 노선 목록 순서 자리에 넣는다 (DBR 원본 【6-20-3】·【6-20-1】, busr 원본은 노선 하나를 바꿔 끼움).
    pub fn add_route(&mut self, api: &mut Client, id: &str, name: &str) -> Vec<Event> {
        let route = self.load_route(api, name, id);
        // 목록에 없는 노선은 맨 뒤 (DBR 원본 `len(order)`)
        let order = |id: &str| {
            let list = &self.route_list;
            list.iter().position(|(r, _)| r == id).unwrap_or(list.len())
        };
        let at = self
            .routes
            .iter()
            .position(|r| order(&r.id) > order(id))
            .unwrap_or(self.routes.len());
        self.routes.insert(at, route);
        std::mem::take(&mut self.events)
    }

    /// 노선 목록이 바뀌었다: 체크한 노선이 들어갈 자리의 기준 (busr만, D023)
    pub fn set_route_list(&mut self, list: Vec<(String, String)>) {
        self.route_list = list;
    }

    /// 체크를 푼 노선을 뺀다 (DBR 원본 【6-20-3】).
    pub fn remove_route(&mut self, id: &str) {
        self.routes.retain(|r| r.id != id);
    }

    /// 노선 하나의 정류소·첫차·막차 (원본 【6-21】). 호출이 실패해도 기본값으로 계속한다.
    fn load_route(&mut self, api: &mut Client, name: &str, id: &str) -> Route {
        let items = match self.fetch(api, Endpoint::Slst, &[("busRouteId", id)]) {
            Reply::Items(items) => items,
            Reply::NoData | Reply::Failed { .. } => Vec::new(),
        };
        let mut stations: Vec<Stop> = Vec::new();
        for it in &items {
            let field = |tag: &str| text(it, tag).trim().to_owned();
            let seq = field("seq");
            let seq = if !seq.is_empty() && seq.bytes().all(|b| b.is_ascii_digit()) {
                seq.parse().unwrap_or(u64::MAX)
            } else {
                stations.len() as u64 + 1
            };
            let name = field("stationNm");
            stations.push(Stop {
                seq,
                name: if name.is_empty() { "?".into() } else { name },
                ars: field("arsId"),
                id: field("station"),
                turn: field("transYn").to_uppercase() == "Y",
                dist: field("fullSectDist"),
            });
        }
        stations.sort_by_key(|s| s.seq);
        let (mut first_bus, mut last_bus) = (None, None);
        let (mut start, mut end) = (String::new(), String::new());
        let mut term = String::new();
        let (mut corp, mut rtype, mut length) =
            ("서울시내버스".to_owned(), "3".to_owned(), String::new());
        if let Reply::Items(info) = self.fetch(api, Endpoint::Rinf, &[("busRouteId", id)]) {
            if let Some(c) = first_text(&info, "corpNm").filter(|c| !c.is_empty()) {
                corp = c;
            }
            first_bus = first_text(&info, "firstBusTm")
                .filter(|s| !s.is_empty())
                .map(format_hhmm);
            last_bus = first_text(&info, "lastBusTm")
                .filter(|s| !s.is_empty())
                .map(format_hhmm);
            rtype = first_text(&info, "routeType")
                .map(|t| t.trim().to_owned())
                .filter(|t| !t.is_empty())
                .unwrap_or(rtype);
            length = first_text(&info, "length").unwrap_or_default();
            term = first_text(&info, "term").unwrap_or_default();
            let name = |tag| first_text(&info, tag).map(|s| s.trim().to_owned());
            start = name("stStationNm").unwrap_or_default();
            end = name("edStationNm").unwrap_or_default();
        }
        if stations.is_empty() {
            self.events.push(Event::NoStations {
                route: name.to_owned(),
            });
        }
        let at = |i: Option<usize>| i.and_then(|i| stations.get(i));
        // 첫 정류소·종점은 이름·번호가 비어도 "?" (원본과 같게)
        let named = |s: Option<&Stop>| Stop {
            name: s.map_or("?", |s| &s.name).to_owned(),
            ars: s
                .map(|s| s.ars.as_str())
                .filter(|a| !a.is_empty())
                .unwrap_or("?")
                .to_owned(),
            ..s.cloned().unwrap_or_default()
        };
        let n = stations.len();
        let route = Route {
            name: name.to_owned(),
            id: id.to_owned(),
            rtype,
            length,
            term,
            start,
            end,
            corp,
            stop_count: if n == 0 { 100 } else { n },
            first: named(at(Some(0))),
            last: named(at(n.checked_sub(1))),
            first_bus,
            last_bus,
            stations,
        };
        self.events
            .push(Event::RouteLoaded(Box::new(route.clone())));
        route
    }

    /// 기록 중지·프로그램 종료: 도착할 시간이 지난 바퀴만 도착 누락으로 남기고 바퀴 상태를 비운다 (DBR D119).
    /// 다시 시작하면 노선 위치를 처음 받는 것과 같다 (DBR D093, DBR D094).
    pub fn finish(&mut self, now: NaiveDateTime) -> Vec<Event> {
        self.close_trips(now, |_, t| t.overdue(now));
        self.trips.clear();
        self.watched.clear();
        self.empty_since.clear();
        std::mem::take(&mut self.events)
    }

    /// 오늘 영업일의 운행이 모두 끝났는지: 모든 노선이 다음 영업일까지 위치 조회를 멈췄다 (DBR D109).
    /// 도착을 기다리는 바퀴가 있거나 첫차를 모르는 노선은 그렇게 멈추지 않는다.
    #[must_use]
    pub fn day_over(&self, now: NaiveDateTime) -> bool {
        let today = business_day_of(now);
        !self.routes.is_empty()
            && self.routes.iter().all(|r| {
                self.suspend_until
                    .get(&r.id)
                    .is_some_and(|t| business_day_of(*t) > today)
            })
    }

    /// 모든 노선의 위치 조회가 멈췄으면 가장 먼저 다시 조회할 시각 (DBR D129).
    #[must_use]
    pub fn resume_at(&self) -> Option<NaiveDateTime> {
        let until: Option<Vec<_>> = self
            .routes
            .iter()
            .map(|r| self.suspend_until.get(&r.id).copied())
            .collect();
        until?.into_iter().min()
    }

    /// 갱신 한 번 (원본 【6-38】). `now`: 이 갱신의 시각.
    pub fn step(&mut self, api: &mut Client, now: NaiveDateTime) -> Vec<Event> {
        if now.date() != self.last_date {
            self.last_date = now.date();
            self.suspend_until.clear();
            api.new_day();
            self.events.push(Event::NewDay);
        }
        // 영업일이 바뀌었거나 6시간 못 본 열린 바퀴는 도착 누락으로 닫고, 6시간 못 본 버스는 잊는다
        // (DBR D093, DBR D030: 원본 운행 중 목록과 같은 시간)
        let day_start = business_day_of(now).and_time(DAY_START);
        let stale = |t: &Trip| now - t.seen >= TimeDelta::hours(6);
        self.close_trips(now, |_, t| t.seen < day_start || stale(t));
        self.trips.retain(|_, t| !stale(t));
        // DBR D030: 30분 지난 중복 방지 기록은 원본에서도 없는 것과 같다
        self.last_logs
            .retain(|_, t| now - *t < TimeDelta::minutes(30));
        let routes = std::mem::take(&mut self.routes);
        for route in &routes {
            self.step_route(api, route, now);
        }
        self.routes = routes;
        std::mem::take(&mut self.events)
    }

    fn step_route(&mut self, api: &mut Client, route: &Route, now: NaiveDateTime) {
        let rid = route.id.as_str();
        if let Some(until) = self.suspend_until.get(rid) {
            if now < *until {
                return;
            }
            self.suspend_until.remove(rid);
        }
        let buses = match self.fetch(api, Endpoint::Pos1, &[("busRouteId", rid)]) {
            Reply::Failed { .. } => {
                self.events.push(Event::Skipped {
                    route: route.name.clone(),
                });
                return;
            }
            Reply::NoData => Vec::new(),
            Reply::Items(items) => items,
        };
        let since = self.watched.get(rid).copied();
        let first_look = since.is_none();
        let since = since.filter(|w| now - w.1 <= EARLY).map_or(now, |w| w.0);
        self.watched.insert(rid.to_owned(), (since, now));
        let empty = buses.is_empty();
        if empty {
            self.watch(route, &buses, now);
            self.empty_since.entry(rid.to_owned()).or_insert(now);
            self.events.push(Event::MapCleared {
                route: route.name.clone(),
            });
        } else {
            self.empty_since.remove(rid);
            self.departures(route, &buses, now, first_look);
            self.watch(route, &buses, now);
            // 구간 속도: 지도용 (원본도 판정에는 쓰지 않는다)
            let speeds = match self.fetch(api, Endpoint::Slst, &[("busRouteId", rid)]) {
                Reply::Items(items) => sect_speeds(&items),
                Reply::NoData | Reply::Failed { .. } => HashMap::new(),
            };
            self.events.push(Event::Map {
                route: route.name.clone(),
                speeds,
                buses,
            });
        }
        let end = route.stop_count.to_string();
        let params = [
            ("busRouteId", rid),
            ("startOrd", "1"),
            ("endOrd", end.as_str()),
        ];
        let arrived = match self.fetch(api, Endpoint::Pos2, &params) {
            Reply::Items(items) => items,
            Reply::NoData => {
                // 원본 fetch_api는 POS2 결과 없음이면 첫차를 묻는다 (값은 쓰지 않음)
                self.fetch(api, Endpoint::Rinf, &[("busRouteId", rid)]);
                Vec::new()
            }
            Reply::Failed { .. } => {
                self.events.push(Event::Skipped {
                    route: route.name.clone(),
                });
                return;
            }
        };
        for bus in &arrived {
            let (stn, car) = (text(bus, "lastStnId"), text(bus, "plainNo"));
            if route.last.id.is_empty() || stn != route.last.id {
                continue;
            }
            let key = (rid.to_owned(), car.to_owned());
            if self.last_logs.contains_key(&key) {
                continue;
            }
            // 열린 바퀴만 도착. 도착하면 바퀴를 닫고 종점에 둔다 (다음 바퀴는 순번이 뒤로 가면, DBR D094)
            let Some(trip) = self.trips.get_mut(&key).filter(|t| !t.arrived) else {
                continue;
            };
            trip.at = route.stations.len().saturating_sub(1);
            trip.seen = now;
            trip.eta = 0;
            trip.arrived = true;
            trip.start = None;
            let status = format!("[{}({}) 도착]", route.last.name, route.last.ars);
            let place = format!("{} ({})", route.last.name, route.last.ars);
            self.record(true, bus, route, place, status, now);
            self.last_logs.insert(key, now);
        }
        // 막차는 종점에 들어가며 POS1에서 빠지므로 운행 종료는 같은 갱신의 도착 판정 뒤에 본다 (DBR D099)
        if empty {
            self.suspend_if_closed(api, route, now);
        }
    }

    /// 출발 판정 (원본 【6-38】 POS1 버스 있음, DBR D094): 새 바퀴의 버스를 처음 본 정류소에서 운행시작.
    /// `first_look`: 이 노선 위치를 처음 받음. 그때 2번째 이후에 있는 버스는 이미 출발했으므로 출발을 남기지 않고 바퀴만 연다.
    fn departures(&mut self, route: &Route, buses: &[Item], now: NaiveDateTime, first_look: bool) {
        for bus in buses {
            let (stn, car) = (text(bus, "lastStnId"), text(bus, "plainNo"));
            let eta = py_int(text(bus, "lastStTm"));
            if eta <= 0 {
                continue;
            }
            let key = (route.id.clone(), car.to_owned());
            let Some(at) = route
                .stations
                .iter()
                .position(|s| !s.id.is_empty() && s.id == stn)
            else {
                continue;
            };
            let prev = self.trips.get(&key);
            if at == 0 {
                self.full.insert(route.id.clone(), eta);
            }
            let full = self.full.get(&route.id).copied();
            let new_trip = prev.is_none_or(|t| t.is_new_trip(at, now, full));
            let arrived = !new_trip && prev.is_some_and(|t| t.arrived);
            let stop = &route.stations[at];
            let ars = if stop.ars.is_empty() { "?" } else { &stop.ars };
            // 1번째가 아니면 순번을 붙인다 (DBR D093④·D094)
            let place = if at == 0 {
                format!("{} ({ars})", stop.name)
            } else {
                format!("{} ({ars}) · {}번째 정류소", stop.name, at + 1)
            };
            let last = Record {
                time: format_datetm(bus.get("dataTm").map(String::as_str), now),
                kind: "종점도착 누락".to_owned(),
                stop: place.clone(),
                route: route.name.clone(),
                car: car.to_owned(),
            };
            let mut start = None;
            let mut watch = prev.filter(|_| !new_trip).and_then(|t| t.watch.clone());
            let starts = self.starts.entry(route.id.clone()).or_default();
            if at == 0 {
                let dist = text(bus, "sectDist").parse().unwrap_or(0.0);
                let prev = prev.filter(|_| !new_trip);
                start = at_first_stop(route, prev, &last, dist, starts, &mut watch);
            } else if !new_trip
                && let Some((old, new)) = prev.and_then(|t| t.early(at, eta, &last, starts))
            {
                if let Some(s) = starts.iter_mut().rfind(|s| s.1 == car)
                    && let Some(time) = parse_time(&new.time)
                {
                    s.0 = time;
                }
                self.events.push(Event::DepartureFixed { old, new });
            }
            if new_trip
                && at < WATCH_STOPS
                && !(first_look && at >= FIRST_LOOK_STOPS)
                && let Some(time) = parse_time(&last.time)
            {
                starts.retain(|s| time - s.0 <= STARTS_KEPT);
                starts.push((time, car.to_owned()));
            }
            let trip = Trip {
                at,
                seen: now,
                eta,
                arrived,
                start,
                watch,
                last,
            };
            // 도착 없이 새 바퀴가 되면 지난 바퀴는 도착 누락 (DBR D093, DBR D094 ②·③)
            if let Some(old) = self.trips.insert(key, trip)
                && new_trip
                && !old.arrived
            {
                self.events
                    .push(old.close(self.watched.get(&route.id), now));
            }
            if !new_trip || (first_look && at >= FIRST_LOOK_STOPS) {
                continue;
            }
            let status = if at == 0 {
                format!("[{}({ars}) 출발]", stop.name)
            } else {
                format!("[{}({ars}) 출발 - {}번째 정류소 감지]", stop.name, at + 1)
            };
            self.record(false, bus, route, place, status, now);
        }
    }

    /// 출발이 이상한 버스의 위치를 알린다. 4번째 정류소를 지나면 그만 본다. 안 보이면 처음 한 번만 (DBR D160).
    fn watch(&mut self, route: &Route, buses: &[Item], now: NaiveDateTime) {
        let mut seen = Vec::new();
        for ((rid, car), trip) in &mut self.trips {
            if *rid != route.id || trip.arrived {
                continue;
            }
            let Some(w) = &mut trip.watch else {
                continue;
            };
            let bus = buses.iter().find(|b| text(b, "plainNo") == car);
            if bus.is_none() && w.lost {
                continue;
            }
            w.lost = bus.is_none();
            seen.push(Watched {
                route: route.name.clone(),
                car: car.clone(),
                start: w.start.clone(),
                gap: w.gap,
                look: bus.map(|b| Look {
                    time: format_datetm(b.get("dataTm").map(String::as_str), now),
                    nth: route
                        .stations
                        .iter()
                        .position(|s| !s.id.is_empty() && s.id == text(b, "lastStnId"))
                        .map_or(0, |i| i + 1),
                    dist: text(b, "sectDist").to_owned(),
                    eta: text(b, "lastStTm").to_owned(),
                }),
            });
            if trip.at >= WATCH_STOPS {
                trip.watch = None;
            }
        }
        seen.sort_by(|a, b| a.car.cmp(&b.car));
        self.events.extend(seen.into_iter().map(Event::Watched));
    }

    /// `pick`이 고른 열린 바퀴를 닫는다 (DBR D093, DBR D147). 시각·차량 순으로 알린다.
    /// 출발을 지운 바퀴는 없던 것이므로 상태도 지운다.
    fn close_trips(&mut self, now: NaiveDateTime, pick: impl Fn(&(String, String), &Trip) -> bool) {
        let mut closed = Vec::new();
        let watched = &self.watched;
        self.trips.retain(|k, t| {
            if t.arrived || !pick(k, t) {
                return true;
            }
            t.arrived = true;
            let event = t.close(watched.get(&k.0), now);
            let keep = matches!(event, Event::Observed(_));
            closed.push(((t.last.time.clone(), t.last.car.clone()), event));
            keep
        });
        closed.sort_by(|a, b| a.0.cmp(&b.0));
        self.events.extend(closed.into_iter().map(|(_, e)| e));
    }

    /// 버스가 없을 때: 운행 시간(첫차 5분 전 ~ 막차 30분 뒤) 밖이면 첫차 5분 전까지 위치 조회를 멈춘다.
    /// 열린 바퀴가 있으면 마지막으로 본 뒤 남은 예상 시간+30분까지 종점 도착을 기다리고, 지나면 도착 누락 (DBR D093, DBR D099).
    /// 버스 0대가 [`EMPTY`]만큼 이어지면 남은 시간과 상관없이 도착 누락 (DBR D139).
    fn suspend_if_closed(&mut self, api: &mut Client, route: &Route, now: NaiveDateTime) {
        if in_service(route, now) {
            return;
        }
        let gone = self
            .empty_since
            .get(&route.id)
            .is_some_and(|t| now - *t >= EMPTY);
        self.close_trips(now, |k, t| k.0 == route.id && (gone || t.overdue(now)));
        if self
            .trips
            .iter()
            .any(|(k, t)| k.0 == route.id && !t.arrived)
        {
            return;
        }
        let first = match &route.first_bus {
            Some(f) if !f.is_empty() => Some(f.clone()),
            _ => self.first_bus_time(api, &route.id),
        };
        let Some(first) = first.filter(|f| !f.is_empty()) else {
            self.suspend_until
                .insert(route.id.clone(), now + TimeDelta::minutes(30));
            return;
        };
        let Some(hm) = parse_hm(&first) else {
            self.suspend_until
                .insert(route.id.clone(), now + TimeDelta::minutes(30));
            return;
        };
        let mut base = now.date().and_time(hm);
        if base <= now {
            base += TimeDelta::days(1);
        }
        let resume = base - TimeDelta::minutes(5);
        if resume > now {
            self.suspend_until.insert(route.id.clone(), resume);
            self.events.push(Event::Suspended {
                route: route.name.clone(),
                first,
            });
        } else {
            self.suspend_until
                .insert(route.id.clone(), now + TimeDelta::minutes(1));
        }
    }

    /// 첫차 시각 조회 (원본 【6-24】).
    fn first_bus_time(&mut self, api: &mut Client, rid: &str) -> Option<String> {
        if rid.is_empty() {
            return None;
        }
        match self.fetch(api, Endpoint::Rinf, &[("busRouteId", rid)]) {
            Reply::Items(info) => first_text(&info, "firstBusTm")
                .filter(|s| !s.is_empty())
                .map(format_hhmm),
            Reply::NoData | Reply::Failed { .. } => None,
        }
    }

    /// 운행 기록 (원본 【6-39】).
    fn record(
        &mut self,
        arrival: bool,
        bus: &Item,
        route: &Route,
        place: String,
        status: String,
        now: NaiveDateTime,
    ) {
        let record = Record {
            time: format_datetm(bus.get("dataTm").map(String::as_str), now),
            kind: if arrival {
                "운행종료"
            } else {
                "운행시작"
            }
            .to_owned(),
            stop: place,
            route: route.name.clone(),
            car: text(bus, "plainNo").to_owned(),
        };
        self.events.push(Event::Record { record, status });
    }

    fn fetch(&mut self, api: &mut Client, endpoint: Endpoint, params: &[(&str, &str)]) -> Reply {
        let reply = api.fetch(endpoint, params);
        if matches!(reply, Reply::Failed { warn_limit: true }) {
            self.events.push(Event::LimitWarning);
        }
        reply
    }
}

/// 원본 `findtext(tag) or ""`.
/// 버스 한 대의 바퀴 상태 (DBR D094).
#[derive(Debug)]
struct Trip {
    /// 마지막으로 본 정류소의 목록 위치 (0부터)
    at: usize,
    /// 마지막으로 본 시각
    seen: NaiveDateTime,
    /// 그때 종점 도착까지 남은 예상 초 (`lastStTm`)
    eta: i64,
    /// 이 바퀴의 도착을 기록함(또는 도착 누락으로 닫음)
    arrived: bool,
    /// 1번째 정류소에서 운행시작으로 적은 바퀴. 2번째 이후에서 보이거나 도착하면 비운다 (DBR D145)
    start: Option<Start>,
    /// 출발이 이상해 이동을 남기는 중 (DBR D160)
    watch: Option<Watch>,
    /// 마지막으로 본 곳. 도착을 놓치면 이것을 도착 누락으로 남긴다 (DBR D093)
    last: Record,
}

/// 1번째 정류소에서 운행시작으로 적은 때.
#[derive(Debug, Clone)]
struct Start {
    /// 적은 시각
    time: String,
    /// 그때 정류소에서 이동한 거리 km (`sectDist`)
    dist: f64,
    /// 그 자리에서 [`MOVED`]보다 멀리 가기 전에 마지막으로 본 때
    waiting: Record,
    /// 앞차 출발과의 간격
    gap: Option<TimeDelta>,
    /// 그 간격이 배차간격의 절반보다 짧음
    short: bool,
}

impl Start {
    /// 출발로 적은 자리에 머문 시간
    fn waited(&self) -> Option<TimeDelta> {
        Some(parse_time(&self.waiting.time)? - parse_time(&self.time)?)
    }
}

/// [`Watched`]로 알릴 버스
#[derive(Debug, Clone)]
struct Watch {
    start: String,
    gap: Option<TimeDelta>,
    /// 안 보인다고 이미 알림
    lost: bool,
}

impl Watch {
    fn new(start: &str, gap: Option<TimeDelta>) -> Self {
        Self {
            start: start.to_owned(),
            gap,
            lost: false,
        }
    }
}

/// 영업일이 바뀌는 시각 (`day::business_day_of`)
const DAY_START: NaiveTime = NaiveTime::from_hms_opt(3, 0, 0).expect("03:00");

/// 노선 위치를 처음 받을 때 출발로 남기는 정류소 수 (1번째만)
const FIRST_LOOK_STOPS: usize = 1;
/// 정류소가 이만큼 뒤로 가면 종점을 지난 새 바퀴 (1~2개는 GPS 튐)
const BACK: usize = 3;
/// 남은 예상 시간에 더 주는 여유: 이만큼 지나도 도착이 없으면 도착 누락(DBR D099, DBR D119),
/// 한 바퀴 시간을 아직 모를 때(켠 직후) 이만큼 더 안 보였다가 나타나면 새 바퀴.
/// 한 바퀴 시간은 이보다 짧게 보지 않는다 (DBR D134)
const LATE: TimeDelta = TimeDelta::minutes(30);
/// 운행 시간이 끝난 노선에서 버스 0대가 이만큼 이어지면 종점 도착을 더 기다리지 않는다 (DBR D139)
const EMPTY: TimeDelta = TimeDelta::minutes(10);
/// 1번째 정류소에서 운행시작으로 적은 뒤 이보다 오래 안 보이다 2번째에서 잡히면 일찍 잡힌 것 (DBR D145).
/// 노선 위치를 이보다 오래 못 받았으면 끊긴 것 (DBR D147).
/// 1번째 다음에 3·4번째에서 잡히면, 지난 시간이 줄어든 남은 예상 시간보다 이만큼 넘게 길 때 일찍 잡힌 것 (DBR D148).
/// 정상 버스는 그 차이가 5.0분 이하(5번째부터는 이 값에 가까워 보지 않는다)
const EARLY: TimeDelta = TimeDelta::minutes(10);
/// 1번째 정류소에서 이보다 멀리(km) 갔으면 떠난 것. 2번째에 닿을 때까지 API는 1번째로 알려 주므로
/// 거리를 보지 않으면 길이 막힌 버스를 서 있는 것으로 잘못 본다 (DBR D158).
/// 차고지에서 자리를 옮기는 버스도 0.11, 드물게 0.155까지 움직인다 (12-09 응답 158번 중 21번, DBR D160)
const MOVED: f64 = 0.15;
/// 출발로 적은 자리에 이보다 오래 머물면 이동을 남긴다. 정상 버스는 길어도 2분 (DBR D160)
const STILL: TimeDelta = TimeDelta::minutes(3);
/// 이만큼의 정류소(1~4번째) 안에서만 앞차 간격을 재고 이동을 남긴다 (DBR D160)
const WATCH_STOPS: usize = 4;
/// 앞차 출발을 기억하는 시간
const STARTS_KEPT: TimeDelta = TimeDelta::hours(2);

impl Trip {
    /// 종점에 도착할 시간(마지막으로 본 뒤 남은 예상 시간+[`LATE`])이 지났는가 (DBR D099, DBR D119)
    fn overdue(&self, now: NaiveDateTime) -> bool {
        now >= self.seen + TimeDelta::seconds(self.eta.max(0)) + LATE
    }

    /// 도착 없이 닫는 바퀴: 도착 누락 (DBR D093). 1번째 정류소를 떠나는 것을 못 본 채 끝났으면 차고지에서 잘못 잡힌
    /// 출발이므로 지운다 (DBR D147). 그동안 노선 위치를 [`EARLY`]보다 오래 못 받았으면 떠났을 수 있어 지우지 않는다.
    /// `watched`: 노선 위치를 끊김 없이 받아 온 (처음, 마지막) 시각.
    fn close(&self, watched: Option<&(NaiveDateTime, NaiveDateTime)>, now: NaiveDateTime) -> Event {
        let sure = watched.is_some_and(|w| w.0 <= self.seen && now - w.1 <= EARLY);
        match &self.start {
            Some(start) if sure => Event::DepartureCancelled(Record {
                time: start.time.clone(),
                kind: "운행시작".to_owned(),
                ..self.last.clone()
            }),
            _ => Event::Observed(self.last.clone()),
        }
    }

    /// `at`에서 다시 본 버스가 새 바퀴인가 (DBR D094). `full`: 노선 한 바퀴 예상 초.
    /// ② 순번이 `BACK`개 이상 뒤로 갔고 남은 예상 시간의 절반 이상 안 보였다 (종점에 다녀올 시간; 짧으면 GPS 튐·우회).
    /// ③ 한 바퀴 시간보다 오래 안 보였다: 다음 바퀴로 순번이 큰 정류소에 나타나려면 종점을 거쳐 한 바퀴 이상 걸린다.
    /// 우회로 정류소를 건너뛰고 늦게 나타나도 이보다 짧다. 한 바퀴 시간을 모르면 남은 예상 시간+`LATE`.
    /// API가 터무니없이 짧은 값을 주면 갱신마다 모든 버스가 새 바퀴가 되므로 `LATE`보다 짧게 보지 않는다 (DBR D134).
    fn is_new_trip(&self, at: usize, now: NaiveDateTime, full: Option<i64>) -> bool {
        let gone = now - self.seen;
        let back = at + BACK <= self.at && gone >= TimeDelta::seconds(self.eta / 2);
        let long = full.map_or(TimeDelta::seconds(self.eta) + LATE, TimeDelta::seconds);
        back || gone > long.max(LATE)
    }

    /// 1번째 정류소에 있던 버스를 `at`(2번째 이후)에서 `seen`으로 보았을 때, 적은 출발이 일렀으면 (적은 것, 고칠 것).
    /// 앞차와의 간격이 배차간격의 절반보다 짧거나, 떠나기 전에 다른 버스가 먼저 떠났을 때만 고친다.
    /// 간격이 정상이면 떠난 뒤 길이 막힌 것일 수 있어 그대로 둔다 (DBR D160).
    /// 떠난 때는 1번째에서 움직이기 전 마지막으로 잡힌 때 (DBR D145, DBR D158).
    /// 움직이는 것을 못 봤고 그 뒤 2번째까지, 또는 3·4번째까지 가는 데 걸릴 시간보다
    /// 오래 안 보였으면 그사이 차고지에 있던 것이므로 지금 잡힌 정류소와 시각 (DBR D148).
    /// `eta`: 지금 남은 예상 초. 1번째에서보다 늘었으면 믿을 수 없는 값이라 비교하지 않는다.
    /// `starts`: 이 노선의 최근 (출발 시각, 차량번호).
    fn early(
        &self,
        at: usize,
        eta: i64,
        seen: &Record,
        starts: &[(NaiveDateTime, String)],
    ) -> Option<(Record, Record)> {
        let start = self.start.as_ref()?;
        let (first, last) = (parse_time(&start.time)?, parse_time(&self.last.time)?);
        let away = parse_time(&seen.time)? - last;
        let still = start.waiting == self.last;
        let hidden = still
            && match at {
                1 => away > EARLY,
                2 | 3 => eta <= self.eta && away - TimeDelta::seconds(self.eta - eta) > EARLY,
                _ => false,
            };
        let departure = |r: &Record| Record {
            kind: "운행시작".to_owned(),
            ..r.clone()
        };
        let new = departure(if hidden { seen } else { &start.waiting });
        let left = parse_time(&new.time)?;
        let passed = starts
            .iter()
            .any(|(t, car)| *car != self.last.car && first < *t && *t < left);
        let old = Record {
            time: start.time.clone(),
            ..departure(&self.last)
        };
        (left > first && (start.short || passed)).then_some((old, new))
    }
}

/// 1번째 정류소에 잡힌 버스의 출발: 새 바퀴(`prev` 없음)면 새로 적고, 아니면 움직이기 전 마지막 위치를 이어 간다.
/// 앞차와의 간격이 짧거나 오래 머물면 `watch`에 넣는다 (DBR D160).
fn at_first_stop(
    route: &Route,
    prev: Option<&Trip>,
    last: &Record,
    dist: f64,
    starts: &[(NaiveDateTime, String)],
    watch: &mut Option<Watch>,
) -> Option<Start> {
    let mut start = if let Some(trip) = prev {
        trip.start.clone()?
    } else {
        let gap = gap(starts, last);
        let short = gap.is_some_and(|g| route.is_short(g));
        if short {
            *watch = Some(Watch::new(&last.time, gap));
        }
        Start {
            time: last.time.clone(),
            dist,
            waiting: last.clone(),
            gap,
            short,
        }
    };
    if dist <= start.dist + MOVED {
        start.waiting = last.clone();
        if watch.is_none() && start.waited().is_some_and(|w| w > STILL) {
            *watch = Some(Watch::new(&start.time, start.gap));
        }
    }
    Some(start)
}

/// `last`에 출발한 버스와 바로 앞에 출발한 다른 버스의 간격 (DBR D160).
fn gap(starts: &[(NaiveDateTime, String)], last: &Record) -> Option<TimeDelta> {
    let time = parse_time(&last.time)?;
    let before = starts.iter().filter(|s| s.1 != last.car && s.0 <= time);
    before.map(|s| time - s.0).min()
}

fn parse_time(s: &str) -> Option<NaiveDateTime> {
    NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S").ok()
}

fn text<'a>(item: &'a Item, tag: &str) -> &'a str {
    item.get(tag).map_or("", String::as_str)
}

/// 원본 `findtext(".//tag")`: 그 요소가 처음 나오는 항목의 글자.
fn first_text(items: &[Item], tag: &str) -> Option<String> {
    items.iter().find_map(|it| it.get(tag)).cloned()
}

/// 정류소 순번 → 구간 속도 (원본 【6-38】): 순번이 정수가 아니거나 속도가 실수가 아니면 뺀다, 속도가 비면 -1.
/// 원본 `int`·`float`와 달리 `1_0` 같은 밑줄 숫자는 뺀다(API가 쓰지 않음).
fn sect_speeds(items: &[Item]) -> HashMap<i64, f64> {
    let mut speeds = HashMap::new();
    for it in items {
        // 원본 `(findtext("seq") or "0").strip()`: 공백뿐이면 빈 글자가 되어 뺀다
        let seq = Some(text(it, "seq"))
            .filter(|s| !s.is_empty())
            .unwrap_or("0")
            .trim();
        let spd = text(it, "sectSpd").trim();
        let spd = if spd.is_empty() {
            Ok(-1.0)
        } else {
            spd.parse()
        };
        if let (Ok(seq), Ok(spd)) = (seq.parse(), spd) {
            speeds.insert(seq, spd);
        }
    }
    speeds
}

/// 운행 시간 안인지 (원본: 첫·막차를 못 읽으면 밖으로 본다).
fn in_service(route: &Route, now: NaiveDateTime) -> bool {
    let (Some(first), Some(last)) = (&route.first_bus, &route.last_bus) else {
        return false;
    };
    let (Some(f), Some(l)) = (parse_hm(first), parse_hm(last)) else {
        return false;
    };
    let start = now.date().and_time(f) - TimeDelta::minutes(5);
    let mut end = now.date().and_time(l) + TimeDelta::minutes(30);
    if end < start {
        end += TimeDelta::days(1);
    }
    start <= now && now <= end
}

/// "H:MM"·"HH:MM" (원본 `strptime("%H:%M")`).
fn parse_hm(s: &str) -> Option<NaiveTime> {
    let (h, m) = s.split_once(':')?;
    let digits = |p: &str| (1..=2).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_digit());
    if !digits(h) || !digits(m) {
        return None;
    }
    NaiveTime::from_hms_opt(h.parse().ok()?, m.parse().ok()?, 0)
}

/// 원본 【3-6】 `format_hhmm`: "20240101042500" → "04:25", "0425" → "04:25", 4자 미만은 그대로.
fn format_hhmm(raw: String) -> String {
    let c: Vec<char> = raw.chars().collect();
    let part = |a: usize, b: usize| {
        c.get(a..b.min(c.len()))
            .map_or(String::new(), |s| s.iter().collect())
    };
    match c.len() {
        0..4 => raw,
        14.. => format!("{}:{}", part(8, 10), part(10, 12)),
        _ => format!("{}:{}", part(0, 2), part(2, 4)),
    }
}

/// 원본 【3-7】 `format_datetm`: 14·12자리 → "YYYY-MM-DD HH:MM:SS", 그 밖에는 지금 시각.
fn format_datetm(raw: Option<&str>, now: NaiveDateTime) -> String {
    let raw = raw.unwrap_or("").trim();
    let c: Vec<char> = raw.chars().collect();
    let s = |a: usize, b: usize| c[a..b].iter().collect::<String>();
    match c.len() {
        14 => format!(
            "{}-{}-{} {}:{}:{}",
            s(0, 4),
            s(4, 6),
            s(6, 8),
            s(8, 10),
            s(10, 12),
            s(12, 14)
        ),
        12 => format!(
            "{}-{}-{} {}:{}:00",
            s(0, 4),
            s(4, 6),
            s(6, 8),
            s(8, 10),
            s(10, 12)
        ),
        _ => now.format("%Y-%m-%d %H:%M:%S").to_string(),
    }
}

/// 원본 `int(text or "0")`, 실패하면 0: 앞뒤 공백·부호 허용.
fn py_int(s: &str) -> i64 {
    let s = s.trim();
    if s.is_empty() {
        return 0;
    }
    s.parse().unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_entries_are_dropped() {
        let at = |m| {
            NaiveDate::from_ymd_opt(2026, 12, 9)
                .unwrap()
                .and_hms_opt(14, m, 0)
                .unwrap()
        };
        let mut judge = Judge::new(at(0));
        let key = |car: &str| ("R1".to_owned(), car.to_owned());
        judge.last_logs.insert(key("old"), at(0));
        judge.last_logs.insert(key("new"), at(1));
        let mut api = Client::new("http://127.0.0.1:9", "", "", crate::api::TIMEOUT);
        assert_eq!(judge.step(&mut api, at(30)), []);
        assert_eq!(judge.last_logs.keys().collect::<Vec<_>>(), [&key("new")]);
    }

    #[test]
    fn helpers_match_original() {
        assert_eq!(format_hhmm("20240101042500".into()), "04:25");
        assert_eq!(format_hhmm("0425".into()), "04:25");
        assert_eq!(format_hhmm("425".into()), "425");
        let now = NaiveDate::from_ymd_opt(2026, 12, 9)
            .unwrap()
            .and_hms_opt(14, 3, 7)
            .unwrap();
        assert_eq!(
            format_datetm(Some("20261209140102"), now),
            "2026-12-09 14:01:02"
        );
        assert_eq!(
            format_datetm(Some("202612091401"), now),
            "2026-12-09 14:01:00"
        );
        assert_eq!(format_datetm(Some(""), now), "2026-12-09 14:03:07");
        assert_eq!(format_datetm(None, now), "2026-12-09 14:03:07");
        assert_eq!(format_datetm(Some("2026"), now), "2026-12-09 14:03:07");
        assert_eq!(py_int(" 12 "), 12);
        assert_eq!(py_int("-3"), -3);
        assert_eq!(py_int("x"), 0);
        assert_eq!(parse_hm("4:25"), NaiveTime::from_hms_opt(4, 25, 0));
        assert_eq!(parse_hm("24:00"), None);
        assert_eq!(parse_hm("0425"), None);
    }

    #[test]
    fn resumes_only_when_every_route_rests() {
        let at = |h, m| {
            let day = NaiveDate::from_ymd_opt(2026, 12, 24).unwrap();
            day.and_hms_opt(h, m, 0).unwrap()
        };
        let mut judge = Judge::new(at(2, 0));
        assert_eq!(judge.resume_at(), None, "노선 없음");
        for id in ["A", "B"] {
            judge.routes.push(Route {
                id: id.into(),
                ..Route::default()
            });
        }
        judge.suspend_until.insert("A".into(), at(4, 25));
        assert_eq!(judge.resume_at(), None, "B는 조회 중");
        judge.suspend_until.insert("B".into(), at(3, 55));
        assert_eq!(judge.resume_at(), Some(at(3, 55)));
    }
}
