//! 하루 기록 분석: 차량 분류·정렬·불법 횟수와 노선별 시트의 셀 값·수식
//! (대진여객운행분석기 v2.4 `process_excel`, `format_route_sheet`, `classify_car`. 바퀴별 운행·휴식은 서울버스운행분석기 v1.0과 같다, D020).

use std::collections::{HashMap, HashSet};
use std::fmt;

use chrono::{NaiveDate, NaiveDateTime};

use crate::day::business_day_of;
use crate::xlsx::{DATA_COLS, Record, RouteInfo};

/// 노선 → (하루 운행 횟수, 교대 회차), 0은 없음. ini `[route_rules]`와 같은 값.
/// 둘 다 있고 교대가 횟수보다 앞인 노선만 불법 판정을 한다 (D021).
pub type RouteRules = HashMap<String, (usize, usize)>;

/// 출발 기록이 없는 바퀴의 운행시작 행 A열 (DBR D093)
pub const NO_START: &str = "출발 API 누락";
/// 도착 기록·관찰이 없는 바퀴의 운행종료 행 A열 (DBR D093)
pub const NO_END: &str = "도착 API 누락";

/// 시각이 없는 누락 행인가
#[must_use]
pub fn is_missing(r: &Record) -> bool {
    r.time == NO_START || r.time == NO_END
}

/// 시트 한 칸. 수식은 앞의 `=` 없이.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cell {
    Empty,
    Text(String),
    Formula(String),
}

/// 노선 탭 하나.
#[derive(Debug)]
pub struct RouteSheet {
    /// 시트 이름 (노선 이름 앞 31자)
    pub name: String,
    /// 정렬된 기록 (2행부터)
    pub rows: Vec<Record>,
    /// 교대가 되는 차량 내 행 번호 (교대 회차×2+1)
    pub limit: Option<usize>,
    /// 불법 판정(H열)을 하는가 — 운행 횟수와 교대가 모두 있는 노선 (D021)
    pub judge: bool,
    /// 바퀴 수 미달 차량번호
    pub short_cars: HashSet<String>,
    /// 바퀴 탭 노선 정보 줄 값 ([`Form::Trips`], DBR D103)
    pub info: Option<RouteInfo>,
}

#[derive(Debug)]
pub struct Analysis {
    /// 노선 탭 순서대로
    pub sheets: Vec<RouteSheet>,
    pub illegal: usize,
    /// 노선 탭 모양. [`analyze`]는 v2.4 그대로를 돌려준다
    pub form: Form,
    /// 기록의 첫·끝 영업일 (바퀴 탭 1행·시각 기준, DBR D103·DBR D104)
    pub days: (NaiveDate, NaiveDate),
}

/// 노선 탭 모양
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Form {
    /// 대진여객운행분석기 v2.4 두 행 그대로 (시험 기준)
    V24,
    /// `_완료`: 바퀴당 한 행 (DBR D103)
    Trips,
}

/// 바퀴 하나의 운행·휴식 값 (DBR D103)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Span {
    Minutes(i64),
    /// 시각 없는 누락 행이 끼어 셀 수 없음
    Unknown,
    /// 교대 회차 뒤 휴식
    Shift,
    /// 차의 마지막 바퀴 뒤
    End,
    /// 바퀴 수 미달 차의 마지막 바퀴 뒤
    Short,
}

/// 바퀴 하나의 판정 (v2.4 기준, DBR D093③)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Illegal,
    Legal,
    Unknown,
}

/// 바퀴 하나: 출발·도착 기록과 운행·휴식·판정 (판정 없는 노선·바퀴 수 미달·교대·운행 끝은 `None`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trip<'a> {
    pub start: &'a Record,
    pub end: &'a Record,
    pub run: Span,
    pub rest: Span,
    pub verdict: Option<Verdict>,
}

/// 오전(교대 앞)·오후(교대 뒤)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Am,
    Pm,
}

/// 한 사람의 근무: 교대 앞 또는 뒤 바퀴들. 근로기준법 제54조 판정 단위 (DBR D124)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shift {
    /// 바퀴 수
    pub trips: usize,
    /// 온전한 한 근무인지 가릴 수 없으면 `None` (DBR D125)
    pub part: Option<Part>,
    /// 가릴 수 없거나 시각 없는 누락 행이 끼면 `None`
    pub work: Option<Work>,
}

/// 근무 하나의 총 운행·총 휴식(분)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Work {
    pub run: i64,
    pub rest: i64,
}

impl Work {
    /// 근로시간은 운행시간만으로 센다: 8시간 이상 1시간, 4시간 이상 30분보다 덜 쉬었으면 불법 (DBR D124)
    #[must_use]
    pub fn illegal(self) -> bool {
        (self.run >= 480 && self.rest < 60) || (self.run >= 240 && self.rest < 30)
    }

    /// 바퀴마다 분으로 내리면 휴식이 실제보다 짧게 모이므로 초로 더한 뒤 내린다
    fn of(trips: &[Trip<'_>]) -> Option<Self> {
        let laps = laps(trips)?;
        let run: i64 = laps.iter().map(|(a, b)| (*b - *a).num_seconds()).sum();
        let rest: i64 = laps
            .windows(2)
            .map(|w| (w[1].0 - w[0].1).num_seconds())
            .sum();
        Some(Self {
            run: run / 60,
            rest: rest / 60,
        })
    }
}

/// 바퀴마다 출발·도착 시각. 하나라도 없으면 `None`
fn laps(trips: &[Trip<'_>]) -> Option<Vec<(NaiveDateTime, NaiveDateTime)>> {
    let laps = trips.iter().map(|t| Some((time(t.start)?, time(t.end)?)));
    laps.collect()
}

fn time(r: &Record) -> Option<NaiveDateTime> {
    NaiveDateTime::parse_from_str(&r.time, "%Y-%m-%d %H:%M:%S").ok()
}

#[derive(Debug)]
pub enum AnalyzeError {
    BadTime(String),
    Empty,
}

impl fmt::Display for AnalyzeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BadTime(t) => write!(f, "데이터시각을 읽지 못했습니다: {t}"),
            Self::Empty => write!(
                f,
                "원본 엑셀에 정해진 조건에 맞는 데이터가 한 건도 없습니다."
            ),
        }
    }
}

impl std::error::Error for AnalyzeError {}

struct Car {
    count: usize,
    starts: usize,
    first: NaiveDateTime,
}

/// 차량 하나의 시각순 기록에 빠진 출발·도착 행을 넣는다 (DBR D093).
/// 출발→출발 사이(마지막 출발 뒤 포함)에는 그 사이 도착 누락 관찰 중 마지막 것으로 도착 행(없으면 [`NO_END`]),
/// 도착 앞에 출발이 없으면 [`NO_START`] 출발 행. `observed`: 이 차량의 관찰 (시각, 기록).
fn fill_missing(
    rows: Vec<(NaiveDateTime, Record)>,
    observed: &[(NaiveDateTime, &Record)],
) -> Vec<(Option<NaiveDateTime>, Record)> {
    let blank = |r: &Record, time: &str, kind: &str| Record {
        time: time.to_owned(),
        kind: kind.to_owned(),
        stop: String::new(),
        route: r.route.clone(),
        car: r.car.clone(),
    };
    let arrival = |r: &Record, from: NaiveDateTime, until: Option<NaiveDateTime>| {
        let seen = observed
            .iter()
            .filter(|(t, _)| *t >= from && until.is_none_or(|u| *t <= u))
            .max_by_key(|(t, _)| *t);
        match seen {
            Some((t, o)) => (
                Some(*t),
                Record {
                    kind: "운행종료".to_owned(),
                    ..(*o).clone()
                },
            ),
            None => (None, blank(r, NO_END, "운행종료")),
        }
    };
    let mut out = Vec::with_capacity(rows.len());
    // 도착이 아직 없는 출발 (시각, 기록)
    let mut open: Option<(NaiveDateTime, Record)> = None;
    for (t, r) in rows {
        if r.kind == "운행시작" {
            if let Some((from, s)) = open.take() {
                out.push(arrival(&s, from, Some(t)));
            }
            open = Some((t, r.clone()));
        } else if r.kind == "운행종료" && open.take().is_none() {
            out.push((None, blank(&r, NO_START, "운행시작")));
        }
        out.push((Some(t), r));
    }
    if let Some((from, s)) = open {
        out.push(arrival(&s, from, None));
    }
    out
}

/// 예전 파일이 기록 중지 때 운행 중이던 버스의 정류소 칸 끝에 붙인 표시. 지금은 붙이지 않는다 (DBR D119)
const STOPPED_MARK: &str = " · 기록 중지";

/// 차량별 시각순 기록에 빠진 행을 넣어 (시각, 기록)으로 (차량 순서는 정하지 않음).
fn car_rows(
    records: Vec<Record>,
    observed: &[Record],
) -> Result<Vec<(Option<NaiveDateTime>, Record)>, AnalyzeError> {
    // shortcut: "YYYY-MM-DD HH:MM:SS"만 읽는다(pandas to_datetime은 더 너그럽다). 기록 프로그램이 이 형식으로 쓴다.
    let parse = |s: &str| NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S");
    let mut by_car: HashMap<(String, String), Vec<(NaiveDateTime, Record)>> = HashMap::new();
    for r in records {
        if r.time.is_empty() || r.route.is_empty() || r.car.is_empty() {
            continue;
        }
        let Ok(t) = parse(&r.time) else {
            return Err(AnalyzeError::BadTime(r.time));
        };
        by_car
            .entry((r.route.clone(), r.car.clone()))
            .or_default()
            .push((t, r));
    }
    let mut seen: HashMap<(&str, &str), Vec<(NaiveDateTime, &Record)>> = HashMap::new();
    // 예전 파일에서 기록 중지 때 위치는 도착이 아니라 채우지 않는다 (DBR D102, DBR D119)
    for o in observed.iter().filter(|o| !o.stop.ends_with(STOPPED_MARK)) {
        if let Ok(t) = parse(&o.time) {
            seen.entry((&o.route, &o.car)).or_default().push((t, o));
        }
    }
    let mut rows: Vec<(Option<NaiveDateTime>, Record)> = Vec::new();
    for ((route, car), mut list) in by_car {
        // 차량 안에서는 시각순 (안정 정렬: 같은 시각은 원래 순서)
        list.sort_by_key(|(t, _)| *t);
        let obs = seen.get(&(route.as_str(), car.as_str()));
        rows.extend(fill_missing(list, obs.map_or(&[], Vec::as_slice)));
    }

    Ok(rows)
}

/// 기록을 분석한다. 차량마다 빠진 출발·도착 행을 넣고(DBR D093), 기준을 넘거나 시작/종료 짝이 안 맞는 차량은 빼고,
/// 기준에 못 미친 차량은 "바퀴 수 미달"로 남긴다. `observed`: 도착 누락 관찰.
///
/// # Errors
/// 데이터시각 형식이 틀리면 `BadTime`, 남는 기록이 없으면 `Empty`.
pub fn analyze(
    records: Vec<Record>,
    observed: &[Record],
    rules: &RouteRules,
) -> Result<Analysis, AnalyzeError> {
    // 운행 횟수와 교대가 모두 있는 노선만 (D021)
    let rule = |route: &str| rules.get(route).filter(|&&(t, s)| 0 < s && s < t);
    let trip = |route: &str| rule(route).map(|&(t, _)| (t * 2, t));
    let limit = |route: &str| rule(route).map(|&(_, s)| s * 2 + 1);

    let mut rows = car_rows(records, observed)?;

    let mut cars: HashMap<String, HashMap<String, Car>> = HashMap::new();
    for (t, r) in &rows {
        let c = cars
            .entry(r.route.clone())
            .or_default()
            .entry(r.car.clone())
            .or_insert(Car {
                count: 0,
                starts: 0,
                first: NaiveDateTime::MAX,
            });
        c.count += 1;
        c.starts += usize::from(r.kind == "운행시작");
        if let Some(t) = t {
            c.first = c.first.min(*t);
        }
    }
    let car = |r: &Record| &cars[&r.route][&r.car];
    let is_short = |r: &Record| trip(&r.route).is_some_and(|(n, _)| car(r).count < n);

    rows.retain(|(_, r)| {
        let c = car(r);
        trip(&r.route).is_none_or(|(n, s)| c.count < n || (c.count == n && c.starts == s))
    });
    if rows.is_empty() {
        return Err(AnalyzeError::Empty);
    }
    // 노선 안에서 첫 운행이 빠른 차량부터 (안정 정렬: 차량 안 순서는 위에서 정한 그대로)
    rows.sort_by(|(_, a), (_, b)| {
        (&a.route, car(a).first, &a.car).cmp(&(&b.route, car(b).first, &b.car))
    });

    let mut illegal = 0;
    for g in rows.chunk_by(|(_, a), (_, b)| a.route == b.route && a.car == b.car) {
        let r = &g[0].1;
        if trip(&r.route).is_none() || is_short(r) {
            continue;
        }
        let n = g.len();
        let lim = limit(&r.route);
        // 다음 행까지 시간(분): 교대·운행 끝이면 없음, 시각이 없는 누락 행이 끼면 Err(확인 불가)
        let gaps: Vec<Option<Result<i64, ()>>> = (0..n)
            .map(|k| {
                (k + 1 < n && lim != Some(k + 2)).then(|| match (g[k].0, g[k + 1].0) {
                    (Some(a), Some(b)) => Ok((b - a).num_seconds() / 60),
                    _ => Err(()),
                })
            })
            .collect();
        for k in 0..n {
            if let (true, Some(Ok(gap))) = (g[k].1.kind == "운행종료", gaps[k]) {
                let prev = if k > 0 {
                    gaps[k - 1].unwrap_or(Ok(0))
                } else {
                    Ok(0)
                };
                // 앞 운행시간을 모르면 가장 낮은 기준(10분)으로만: 그보다 덜 쉬었으면 불법은 확정 (DBR D093③)
                let Ok(prev) = prev else {
                    illegal += usize::from(gap < 10);
                    continue;
                };
                if (prev < 120 && gap < 10)
                    || ((120..240).contains(&prev) && gap < 15)
                    || (prev >= 240 && gap < 30)
                {
                    illegal += 1;
                }
            }
        }
    }

    let mut sheets: Vec<RouteSheet> = rows
        .chunk_by(|(_, a), (_, b)| a.route == b.route)
        .map(|g| {
            let name: String = g[0].1.route.chars().take(31).collect();
            // 원본은 시트 이름으로 기준·미달 차량을 찾는다
            let short_cars = cars.get(&name).map_or_else(HashSet::new, |cs| {
                cs.iter()
                    .filter(|(_, c)| trip(&name).is_some_and(|(n, _)| c.count < n))
                    .map(|(k, _)| k.clone())
                    .collect()
            });
            RouteSheet {
                limit: limit(&name),
                judge: trip(&name).is_some(),
                short_cars,
                info: None,
                rows: g.iter().map(|(_, r)| r.clone()).collect(),
                name,
            }
        })
        .collect();
    sheets.sort_by_cached_key(|s| route_sort_key(&s.name));
    Ok(Analysis {
        sheets,
        illegal,
        form: Form::V24,
        days: days(&rows).ok_or(AnalyzeError::Empty)?,
    })
}

/// 바퀴 수 미달 차에서 온전한 근무만 가려낸다 (DBR D125). 애매하면 `part`를 비운다.
/// `am`: 오전 바퀴 수, `border`: (오전 마지막 출발의 끝, 오후 첫 출발의 처음)과 오후 바퀴 수.
fn short_shifts(
    car: &[Trip<'_>],
    am: usize,
    border: Option<((NaiveDateTime, NaiveDateTime), usize)>,
) -> Vec<Shift> {
    let blank = |trips| Shift {
        trips,
        part: None,
        work: None,
    };
    let (Some(laps), Some(((am_last, pm_first), pm))) = (laps(car), border) else {
        return vec![blank(car.len())];
    };
    let n = laps.iter().take_while(|l| l.0 <= am_last).count();
    // 한 바퀴를 돌 만큼 비었는지: 그 사이에 다른 차로 옮겼을 수 있다
    let lap = laps.iter().map(|(a, b)| *b - *a).min().unwrap_or_default();
    let hole = |i: usize| laps[i + 1].0 - laps[i].1 >= lap;
    let between = laps.get(n).is_some_and(|l| l.0 < pm_first);
    // 오전·오후가 쉼 없이 이어지면 몇 번째 바퀴에서 교대했는지 알 수 없다
    if between || (0 < n && n < car.len() && !hole(n - 1)) {
        return vec![blank(car.len())];
    }
    [(0..n, am, Part::Am), (n..car.len(), pm, Part::Pm)]
        .into_iter()
        .filter(|(r, ..)| !r.is_empty())
        .map(|(r, need, part)| {
            if r.len() != need || (r.start..r.end - 1).any(hole) {
                return blank(r.len());
            }
            Shift {
                trips: need,
                part: Some(part),
                work: Work::of(&car[r]),
            }
        })
        .collect()
}

/// 기록의 첫·끝 영업일 (시각 있는 행 기준)
fn days(rows: &[(Option<NaiveDateTime>, Record)]) -> Option<(NaiveDate, NaiveDate)> {
    let days = rows.iter().filter_map(|(t, _)| t.map(business_day_of));
    Some((days.clone().min()?, days.max()?))
}

/// 노선 탭 순서: 앞자리 숫자 크기순(110A → 143 → 1020 …), 숫자가 없으면 뒤로.
pub(crate) fn route_sort_key(route: &str) -> (bool, u64, String) {
    let digits = route.len() - route.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    let num = route[..digits].parse().unwrap_or(u64::MAX);
    (
        digits == 0,
        if digits == 0 { 0 } else { num },
        route.to_owned(),
    )
}

impl Analysis {
    /// 불법 횟수: (여객자동차법 바퀴, 근로기준법 근무). 판정한 노선이 없으면 `None` (D021)
    #[must_use]
    pub fn counts(&self) -> Option<(usize, usize)> {
        let shifts = self.sheets.iter().flat_map(RouteSheet::shifts);
        self.sheets.iter().any(|s| s.judge).then(|| {
            (
                self.illegal,
                shifts.filter(|s| s.work.is_some_and(Work::illegal)).count(),
            )
        })
    }
}

impl RouteSheet {
    /// 근무별 총 운행·총 휴식 (DBR D124), [`Self::trips`]와 같은 순서.
    /// 판정하지 않는 노선은 빈 목록.
    #[must_use]
    pub fn shifts(&self) -> Vec<Shift> {
        let Some(limit) = self.limit.filter(|_| self.judge) else {
            return Vec::new();
        };
        let am = (limit - 1) / 2;
        let trips = self.trips();
        let cars: Vec<&[Trip<'_>]> = trips.chunk_by(|a, b| a.start.car == b.start.car).collect();
        let is_short = |car: &[Trip<'_>]| self.short_cars.contains(&car[0].start.car);
        // 바퀴 수가 다 찬 차의 오전 마지막 출발 중 가장 늦은 것, 오후 첫 출발 중 가장 이른 것
        let start = |i: usize| {
            let full = cars.iter().filter(|c| !is_short(c));
            full.filter_map(move |c| time(c.get(i)?.start))
        };
        let pm = cars.iter().find(|c| !is_short(c)).map(|c| c.len() - am);
        let border = start(am - 1).max().zip(start(am).min());
        let border = border.filter(|(a, b)| a < b).zip(pm);
        let mut out = Vec::new();
        for car in cars {
            if is_short(car) {
                out.extend(short_shifts(car, am, border));
                continue;
            }
            let parts = car.split_inclusive(|t| t.rest == Span::Shift);
            out.extend(parts.zip([Part::Am, Part::Pm]).map(|(p, part)| Shift {
                trips: p.len(),
                part: Some(part),
                work: Work::of(p),
            }));
        }
        out
    }

    /// v2.4 두 행 모양으로 1행(머리글)부터 모든 행의 A~H(판정 없으면 A~G) 칸 (시험 기준).
    #[must_use]
    pub fn cells(&self) -> Vec<Vec<Cell>> {
        let text = |s: &str| {
            if s.is_empty() {
                Cell::Empty
            } else {
                Cell::Text(s.to_owned())
            }
        };
        // 수식이 가리키는 열: 데이터시각·운행시작/종료·차량번호·시간·불법
        let [at, kind, car, mins, ill] = ['A', 'B', 'E', 'G', 'H'];
        // 첫 데이터 행 번호 (1부터)
        let first = 2;
        let max_r = self.rows.len() + first - 1;
        let mut header: Vec<Cell> = DATA_COLS
            .iter()
            .chain(&["운행/휴식", "시간(분)"])
            .map(|x| text(x))
            .collect();
        if self.judge {
            header.push(Cell::Formula(format!(
                r#""불법 : " & COUNTIF({ill}{first}:{ill}{max_r}, "불법")"#
            )));
        }
        let mut out = vec![header];
        // 이 행에서 다음 행까지 시간을 셀 수 없다: 둘 중 하나가 시각 없는 누락 행 (DBR D093)
        let unknown = |idx: usize| {
            is_missing(&self.rows[idx]) || self.rows.get(idx + 1).is_some_and(is_missing)
        };
        for (idx, r) in self.rows.iter().enumerate() {
            let (i, next, prev) = (idx + first, idx + first + 1, idx + first - 1);
            let last_of_car = self.rows.get(idx + 1).is_none_or(|x| x.car != r.car);
            let minutes = if unknown(idx) {
                r#""확인 불가""#.to_owned()
            } else {
                format!("INT(({at}{next}-{at}{i})*1440)")
            };
            let mut row: Vec<Cell> = [&r.time, &r.kind, &r.stop, &r.route, &r.car]
                .map(|v| text(v))
                .into();
            if self.short_cars.contains(&r.car) {
                row.push(Cell::Formula(format!(
                    r#"IF({mins}{i}="바퀴 수 미달", "", IF({kind}{i}="운행시작", "운행시간", IF({kind}{i}="운행종료", "휴식시간", "")))"#
                )));
                row.push(if last_of_car {
                    text("바퀴 수 미달")
                } else if unknown(idx) {
                    text("확인 불가")
                } else {
                    Cell::Formula(minutes)
                });
                if self.judge {
                    row.push(Cell::Empty);
                }
            } else {
                row.push(Cell::Formula(format!(
                    r#"IF(OR({mins}{i}="교대", {mins}{i}="운행 끝"), "", IF({kind}{i}="운행시작", "운행시간", IF({kind}{i}="운행종료", "휴식시간", "")))"#
                )));
                row.push(if i < max_r {
                    let gap = format!(r#"IF({car}{next}<>{car}{i}, "운행 끝", {minutes})"#);
                    Cell::Formula(match self.limit {
                        Some(l) => {
                            format!(
                                r#"IF(COUNTIF(${car}${first}:{car}{next}, {car}{next})={l}, "교대", {gap})"#
                            )
                        }
                        None => gap,
                    })
                } else {
                    text("운행 끝")
                });
                if self.judge {
                    let judged = format!(
                        r#"IF(OR(AND(N({mins}{prev}) < 120, {mins}{i} < 10), AND(N({mins}{prev}) >= 120, N({mins}{prev}) < 240, {mins}{i} < 15), AND(N({mins}{prev}) >= 240, {mins}{i} < 30)), "불법", "정상")"#
                    );
                    // 쉰 시간을 모르면 판정 불가, 앞 운행시간만 모르면 10분 미만일 때만 불법 확정 (DBR D093③)
                    let judged = if unknown(idx) || (idx > 0 && unknown(idx - 1)) {
                        format!(
                            r#"IF({mins}{i}="확인 불가", "판정 불가", IF({mins}{prev}="확인 불가", IF({mins}{i} < 10, "불법", "판정 불가"), {judged}))"#
                        )
                    } else {
                        judged
                    };
                    row.push(Cell::Formula(format!(
                        r#"IF({kind}{i}<>"운행종료", "", IF(OR({mins}{i}="", {mins}{i}="교대", {mins}{i}="운행 끝"), "", {judged}))"#
                    )));
                }
            }
            out.push(row);
        }
        out
    }

    /// 바퀴당 한 행 (DBR D103): 차량 행을 출발·도착 쌍으로 묶어 운행·휴식·판정을 v2.4 규칙대로 센다.
    /// 교대 회차 뒤는 [`Span::Shift`], 차의 마지막 바퀴 뒤는 [`Span::End`](바퀴 수 미달 차는 [`Span::Short`]).
    #[must_use]
    pub fn trips(&self) -> Vec<Trip<'_>> {
        let gap = |a: &Record, b: &Record| match (time(a), time(b)) {
            (Some(a), Some(b)) => Span::Minutes((b - a).num_seconds() / 60),
            _ => Span::Unknown,
        };
        let mut out = Vec::new();
        for car in self.rows.chunk_by(|a, b| a.car == b.car) {
            let short = self.short_cars.contains(&car[0].car);
            // 빠진 행을 넣었으므로 차량 행은 출발·도착이 번갈아 온다 (DBR D093)
            let pairs = car.as_chunks::<2>().0;
            for (j, [start, end]) in pairs.iter().enumerate() {
                let run = gap(start, end);
                let rest = match pairs.get(j + 1) {
                    None if short => Span::Short,
                    None => Span::End,
                    // 교대 회차 s: v2.4의 차량 내 행 번호 2s+1 앞
                    Some(_) if !short && self.limit == Some(2 * j + 3) => Span::Shift,
                    Some(next) => gap(end, &next[0]),
                };
                let verdict = match (self.judge && !short, run, rest) {
                    (false, ..) | (_, _, Span::Shift | Span::End | Span::Short) => None,
                    (_, _, Span::Unknown) => Some(Verdict::Unknown),
                    // 앞 운행시간을 모르면 가장 낮은 기준(10분)으로만 불법 확정 (DBR D093③)
                    (_, Span::Minutes(m), Span::Minutes(r)) => Some(
                        if (m < 120 && r < 10)
                            || ((120..240).contains(&m) && r < 15)
                            || (m >= 240 && r < 30)
                        {
                            Verdict::Illegal
                        } else {
                            Verdict::Legal
                        },
                    ),
                    (_, _, Span::Minutes(r)) => Some(if r < 10 {
                        Verdict::Illegal
                    } else {
                        Verdict::Unknown
                    }),
                };
                out.push(Trip {
                    start,
                    end,
                    run,
                    rest,
                    verdict,
                });
            }
        }
        out
    }
}
