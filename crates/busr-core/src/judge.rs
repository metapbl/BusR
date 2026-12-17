//! 운행 판정 (원본 【6-19】 노선 준비, 【6-34】 `_process_routes`, 【6-35】 `_record`).
//!
//! 갱신마다 [`Judge::step`]을 부른다. 출발: 새 바퀴의 버스를 처음 본 정류소에서 운행시작 (한 바퀴에 한 번, D094).
//! 도착: 운행 중인 바퀴의 버스가 종점에 있으면 운행종료 (30분 안 중복 없음). 운행 시간이 끝난 노선은 첫차 5분 전까지
//! 위치를 묻지 않는다.

use std::collections::{HashMap, HashSet};

use chrono::{NaiveDate, NaiveDateTime, NaiveTime, TimeDelta};

use crate::api::{Client, Endpoint, Item, Reply};
use crate::day::business_day_of;
use crate::xlsx::Record;

/// 노선 검색에서 고르는 운수사 (원본 `CORP_NAME`).
pub const CORP_NAME: &str = "대진여객";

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
    /// 도착을 놓친 바퀴 (D093): 마지막으로 본 시각·정류소(순번). `kind`는 "도착 누락"
    Observed(Record),
    /// 운행이 끝나 첫차 `first` 5분 전까지 위치 조회를 멈춘다
    Suspended { route: String, first: String },
    /// 모든 인증키가 호출 한도를 넘었다 (하루 1회)
    LimitWarning,
    /// 날짜가 바뀌어 호출 현황을 넘기고 조회 정지를 풀었다
    NewDay,
    /// 노선 검색으로 찾은 노선 이름들, 노선 번호 순 (원본 "노선 N개 확인")
    RoutesFound(Vec<String>),
    /// 노선 검색 실패: 저장된 선택 노선으로 대신한다
    RouteListFailed,
    /// 판정할 노선 하나를 준비했다 (원본 【6-19-1】 노선 정보 로그, 지도 정류소)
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
    /// 선택했지만 검색에 없는 노선 이름들
    RoutesGone(Vec<String>),
    /// 정류소 목록을 못 받아 이 노선은 출발·도착을 판정하지 못한다
    NoStations { route: String },
    /// 위치 조회가 실패해(깨진 응답·타임아웃 등) 이번 갱신에서 이 노선을 건너뛴다 (PRD F2, 원본은 로그 없이 건너뜀)
    Skipped { route: String },
}

/// 정류소 하나 (원본 【6-19-1】 `stations` 항목).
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

/// 노선 정보 (원본 `_load_route_detail`의 반환).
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
    /// 운수사 (`corpNm`, 없으면 대진여객)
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
}

/// 하루 종일 도는 판정 상태.
#[derive(Debug)]
pub struct Judge {
    route_list: Vec<(String, String)>,
    /// 노선 ID → 검색 응답의 노선 종류 코드 (`routeType`, 노선 목록 묶음 D085)
    route_types: HashMap<String, String>,
    routes: Vec<Route>,
    /// (노선 ID, 차량번호) → 마지막 도착 기록 시각 (30분 중복 방지)
    last_logs: HashMap<(String, String), NaiveDateTime>,
    /// (노선 ID, 차량번호) → 바퀴 상태 (D094)
    trips: HashMap<(String, String), Trip>,
    /// 위치를 한 번이라도 받은 노선 ID (그때 본 버스는 1번째만 출발, D094)
    watched: HashSet<String>,
    /// 노선 ID → 한 바퀴 예상 초: 가장 최근 1번째 정류소 버스의 `lastStTm` (D094 ③)
    full: HashMap<String, i64>,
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
            watched: HashSet::new(),
            full: HashMap::new(),
            suspend_until: HashMap::new(),
            last_date: now.date(),
            events: Vec::new(),
        }
    }

    /// 노선 검색으로 찾은 대진여객 노선 (ID, 이름), 노선 번호 순 (화면 노선 목록).
    #[must_use]
    pub fn route_list(&self) -> &[(String, String)] {
        &self.route_list
    }

    /// 노선 ID → 검색 응답의 노선 종류 코드. 응답에 없던 노선은 빠져 있다.
    #[must_use]
    pub fn route_types(&self) -> &HashMap<String, String> {
        &self.route_types
    }

    /// 판정하는 노선들.
    #[must_use]
    pub fn routes(&self) -> &[Route] {
        &self.routes
    }

    /// 노선 준비 (원본 【6-19】). `selected`: 기록할 노선 (ID, 이름).
    pub fn init_routes(&mut self, api: &mut Client, selected: &[(String, String)]) -> Vec<Event> {
        let mut found: Vec<(String, String)> = Vec::new();
        let digits: Vec<String> = ('0'..='9').map(String::from).collect();
        let queries: Vec<Vec<(&str, &str)>> = digits
            .iter()
            .map(|q| vec![("strSrch", q.as_str())])
            .collect();
        let replies = api.fetch_all(Endpoint::Srch, &queries);
        for reply in replies {
            if matches!(reply, Reply::Failed { warn_limit: true }) {
                self.events.push(Event::LimitWarning);
            }
            let Reply::Items(items) = reply else {
                continue;
            };
            for it in &items {
                if !text(it, "corpNm").contains(CORP_NAME) {
                    continue;
                }
                let id = text(it, "busRouteId").trim();
                if id.is_empty() {
                    continue;
                }
                let name = Some(text(it, "busRouteNm"))
                    .filter(|n| !n.is_empty())
                    .unwrap_or(id)
                    .trim()
                    .to_owned();
                let rtype = text(it, "routeType").trim();
                if !rtype.is_empty() {
                    self.route_types.insert(id.to_owned(), rtype.to_owned());
                }
                // 같은 ID가 다시 나오면 이름만 바꾸고 자리는 처음 것 (원본 dict)
                match found.iter_mut().find(|(r, _)| r == id) {
                    Some(entry) => entry.1 = name,
                    None => found.push((id.to_owned(), name)),
                }
            }
        }
        if found.is_empty() {
            self.events.push(Event::RouteListFailed);
            found = selected.to_vec();
        } else {
            found.sort_by_key(|(_, name)| route_sort_key(name));
            self.events.push(Event::RoutesFound(
                found.iter().map(|(_, name)| name.clone()).collect(),
            ));
        }
        let gone: Vec<String> = selected
            .iter()
            .filter(|(id, _)| !found.iter().any(|(r, _)| r == id))
            .map(|(_, name)| name.clone())
            .collect();
        if !gone.is_empty() {
            self.events.push(Event::RoutesGone(gone));
        }
        self.routes = found
            .iter()
            .filter(|(id, _)| selected.iter().any(|(s, _)| s == id))
            .map(|(id, name)| self.load_route(api, name, id))
            .collect();
        self.route_list = found;
        std::mem::take(&mut self.events)
    }

    /// 노선 목록에서 체크한 노선 하나를 준비해 노선 목록 순서 자리에 넣는다 (원본 【6-20-3】, 【6-20-1】).
    pub fn add_route(&mut self, api: &mut Client, id: &str, name: &str) -> Vec<Event> {
        let route = self.load_route(api, name, id);
        // 목록에 없는 노선은 맨 뒤 (원본 `len(order)`)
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

    /// 체크를 푼 노선을 뺀다 (원본 【6-20-3】).
    pub fn remove_route(&mut self, id: &str) {
        self.routes.retain(|r| r.id != id);
    }

    /// 노선 하나의 정류소·첫차·막차 (원본 【6-19-1】). 호출이 실패해도 기본값으로 계속한다.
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
        let (mut corp, mut rtype, mut length) =
            (CORP_NAME.to_owned(), "3".to_owned(), String::new());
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

    /// 기록 중지·프로그램 종료: 열린 바퀴는 도착 누락으로 남기고 바퀴 상태를 비운다.
    /// 그 위치는 도착이 아니라 끈 때의 위치이므로 정류소 칸에 [`STOPPED_MARK`]를 붙인다 (D095).
    /// 다시 시작하면 노선 위치를 처음 받는 것과 같다 (D093, D094).
    pub fn finish(&mut self) -> Vec<Event> {
        let mut closed = Vec::new();
        close_trips(&mut self.trips, &mut closed, |_, _| true);
        self.trips.clear();
        self.watched.clear();
        for e in &mut closed {
            if let Event::Observed(r) = e {
                r.stop.push_str(STOPPED_MARK);
            }
        }
        let mut events = std::mem::take(&mut self.events);
        events.append(&mut closed);
        events
    }

    /// 갱신 한 번 (원본 【6-34】). `now`: 이 갱신의 시각.
    pub fn step(&mut self, api: &mut Client, now: NaiveDateTime) -> Vec<Event> {
        if now.date() != self.last_date {
            self.last_date = now.date();
            self.suspend_until.clear();
            api.new_day();
            self.events.push(Event::NewDay);
        }
        // 영업일이 바뀌었거나 6시간 못 본 열린 바퀴는 도착 누락으로 닫고, 6시간 못 본 버스는 잊는다
        // (D093, D030: 원본 운행 중 목록과 같은 시간)
        let day_start = business_day_of(now).and_time(DAY_START);
        let stale = |t: &Trip| now - t.seen >= TimeDelta::hours(6);
        close_trips(&mut self.trips, &mut self.events, |_, t| {
            t.seen < day_start || stale(t)
        });
        self.trips.retain(|_, t| !stale(t));
        // D030: 30분 지난 중복 방지 기록은 원본에서도 없는 것과 같다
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
        let first_look = self.watched.insert(rid.to_owned());
        if buses.is_empty() {
            self.events.push(Event::MapCleared {
                route: route.name.clone(),
            });
            self.suspend_if_closed(api, route, now);
        } else {
            self.departures(route, &buses, now, first_look);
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
                return;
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
            // 열린 바퀴만 도착. 도착하면 바퀴를 닫고 종점에 둔다 (다음 바퀴는 순번이 뒤로 가면, D094)
            let Some(trip) = self.trips.get_mut(&key).filter(|t| !t.arrived) else {
                continue;
            };
            trip.at = route.stations.len().saturating_sub(1);
            trip.seen = now;
            trip.eta = 0;
            trip.arrived = true;
            let status = format!("[{}({}) 도착]", route.last.name, route.last.ars);
            let place = format!("{} ({})", route.last.name, route.last.ars);
            self.record(true, bus, route, place, status, now);
            self.last_logs.insert(key, now);
        }
    }

    /// 출발 판정 (원본 【6-34】 POS1 버스 있음, D094): 새 바퀴의 버스를 처음 본 정류소에서 운행시작.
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
            // 1번째가 아니면 순번을 붙인다 (D093④·D094)
            let place = if at == 0 {
                format!("{} ({ars})", stop.name)
            } else {
                format!("{} ({ars}) · {}번째", stop.name, at + 1)
            };
            let last = Record {
                time: format_datetm(bus.get("dataTm").map(String::as_str), now),
                kind: "도착 누락".to_owned(),
                stop: place.clone(),
                route: route.name.clone(),
                car: car.to_owned(),
            };
            let trip = Trip {
                at,
                seen: now,
                eta,
                arrived,
                last,
            };
            // 도착 없이 새 바퀴가 되면 지난 바퀴는 도착 누락 (D093, D094 ②·③)
            if let Some(old) = self.trips.insert(key, trip)
                && new_trip
                && !old.arrived
            {
                self.events.push(Event::Observed(old.last));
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

    /// 버스가 없을 때: 운행 시간(첫차 5분 전 ~ 막차 30분 뒤) 밖이면 첫차 5분 전까지 위치 조회를 멈춘다.
    fn suspend_if_closed(&mut self, api: &mut Client, route: &Route, now: NaiveDateTime) {
        if in_service(route, now) {
            return;
        }
        // 노선 운행이 끝났다: 열린 바퀴는 도착 누락 (D093)
        close_trips(&mut self.trips, &mut self.events, |k, _| k.0 == route.id);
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

    /// 첫차 시각 조회 (원본 【6-23】).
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

    /// 운행 기록 (원본 【6-35】).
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
/// 버스 한 대의 바퀴 상태 (D094).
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
    /// 마지막으로 본 곳. 도착을 놓치면 이것을 도착 누락으로 남긴다 (D093)
    last: Record,
}

/// 영업일이 바뀌는 시각 (`day::business_day_of`)
const DAY_START: NaiveTime = NaiveTime::from_hms_opt(3, 0, 0).expect("03:00");

/// `pick`이 고른 열린 바퀴를 도착 누락으로 닫는다 (D093). 시각·차량 순으로 알린다.
fn close_trips(
    trips: &mut HashMap<(String, String), Trip>,
    events: &mut Vec<Event>,
    pick: impl Fn(&(String, String), &Trip) -> bool,
) {
    let mut closed: Vec<Record> = trips
        .iter_mut()
        .filter(|(k, t)| !t.arrived && pick(k, t))
        .map(|(_, t)| {
            t.arrived = true;
            t.last.clone()
        })
        .collect();
    closed.sort_by(|a, b| (&a.time, &a.car).cmp(&(&b.time, &b.car)));
    events.extend(closed.into_iter().map(Event::Observed));
}

/// 기록 중지·종료로 남긴 도착 누락의 정류소 칸 끝 표시 (D095)
pub const STOPPED_MARK: &str = " · 기록 중지";
/// 노선 위치를 처음 받을 때 출발로 남기는 정류소 수 (1번째만)
const FIRST_LOOK_STOPS: usize = 1;
/// 정류소가 이만큼 뒤로 가면 종점을 지난 새 바퀴 (1~2개는 GPS 튐)
const BACK: usize = 3;
/// 한 바퀴 시간을 아직 모를 때(켠 직후): 남은 예상 시간보다 이만큼 더 안 보였다가 나타나면 새 바퀴
const LATE: TimeDelta = TimeDelta::minutes(30);

impl Trip {
    /// `at`에서 다시 본 버스가 새 바퀴인가 (D094). `full`: 노선 한 바퀴 예상 초.
    /// ② 순번이 `BACK`개 이상 뒤로 갔고 남은 예상 시간의 절반 이상 안 보였다 (종점에 다녀올 시간; 짧으면 GPS 튐·우회).
    /// ③ 한 바퀴 시간보다 오래 안 보였다: 다음 바퀴로 순번이 큰 정류소에 나타나려면 종점을 거쳐 한 바퀴 이상 걸린다.
    /// 우회로 정류소를 건너뛰고 늦게 나타나도 이보다 짧다. 한 바퀴 시간을 모르면 남은 예상 시간+`LATE`.
    fn is_new_trip(&self, at: usize, now: NaiveDateTime, full: Option<i64>) -> bool {
        let gone = now - self.seen;
        let back = at + BACK <= self.at && gone >= TimeDelta::seconds(self.eta / 2);
        let long = full.map_or(TimeDelta::seconds(self.eta) + LATE, TimeDelta::seconds);
        back || gone > long
    }
}

fn text<'a>(item: &'a Item, tag: &str) -> &'a str {
    item.get(tag).map_or("", String::as_str)
}

/// 원본 `findtext(".//tag")`: 그 요소가 처음 나오는 항목의 글자.
fn first_text(items: &[Item], tag: &str) -> Option<String> {
    items.iter().find_map(|it| it.get(tag)).cloned()
}

/// 정류소 순번 → 구간 속도 (원본 【6-34】): 순번이 정수가 아니거나 속도가 실수가 아니면 뺀다, 속도가 비면 -1.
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

/// 원본 `_route_sort_key`: 앞자리 숫자 크기순, 숫자로 시작하지 않으면 뒤로.
fn route_sort_key(name: &str) -> (bool, u64, String) {
    let digits: String = name.chars().take_while(char::is_ascii_digit).collect();
    match digits.parse() {
        Ok(n) => (false, n, name.to_owned()),
        Err(_) => (true, 0, name.to_owned()),
    }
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
        let mut names = vec!["성북05", "1113", "110A고려대", "143", "110B국민대"];
        names.sort_by_key(|n| route_sort_key(n));
        assert_eq!(names, ["110A고려대", "110B국민대", "143", "1113", "성북05"]);
        assert_eq!(parse_hm("4:25"), NaiveTime::from_hms_opt(4, 25, 0));
        assert_eq!(parse_hm("24:00"), None);
        assert_eq!(parse_hm("0425"), None);
    }
}
