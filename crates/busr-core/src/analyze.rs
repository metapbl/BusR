//! 하루 기록 분석: 차량 정렬과 노선별 시트의 셀 값·수식
//! (서울버스운행분석기 v1.0 `process_excel`, `format_route_sheet`. 운행 횟수·교대·불법 판정 없음, D004).

use std::collections::HashMap;
use std::fmt;

use chrono::NaiveDateTime;

use crate::xlsx::{DATA_COLS, Record};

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
}

#[derive(Debug)]
pub struct Analysis {
    /// 노선 탭 순서대로
    pub sheets: Vec<RouteSheet>,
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
            Self::Empty => write!(f, "원본 엑셀에 데이터가 한 건도 없습니다."),
        }
    }
}

impl std::error::Error for AnalyzeError {}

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
    for o in observed {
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

/// 기록을 분석한다. 차량마다 빠진 출발·도착 행을 넣고(DBR D093), 노선 안에서 첫 운행이 빠른 차량부터 늘어놓는다.
/// `observed`: 도착 누락 관찰.
///
/// # Errors
/// 데이터시각 형식이 틀리면 `BadTime`, 기록이 없으면 `Empty`.
pub fn analyze(records: Vec<Record>, observed: &[Record]) -> Result<Analysis, AnalyzeError> {
    let mut rows = car_rows(records, observed)?;
    if rows.is_empty() {
        return Err(AnalyzeError::Empty);
    }
    let mut first: HashMap<(String, String), NaiveDateTime> = HashMap::new();
    for (t, r) in &rows {
        let f = first
            .entry((r.route.clone(), r.car.clone()))
            .or_insert(NaiveDateTime::MAX);
        if let Some(t) = t {
            *f = (*f).min(*t);
        }
    }
    let first_of = |r: &Record| first[&(r.route.clone(), r.car.clone())];
    // 노선 안에서 첫 운행이 빠른 차량부터 (안정 정렬: 차량 안 순서는 위에서 정한 그대로)
    rows.sort_by_cached_key(|(_, r)| (r.route.clone(), first_of(r), r.car.clone()));

    let mut sheets: Vec<RouteSheet> = rows
        .chunk_by(|(_, a), (_, b)| a.route == b.route)
        .map(|g| RouteSheet {
            name: g[0].1.route.chars().take(31).collect(),
            rows: g.iter().map(|(_, r)| r.clone()).collect(),
        })
        .collect();
    sheets.sort_by_cached_key(|s| route_sort_key(&s.name));
    Ok(Analysis { sheets })
}

/// 노선 탭 순서: 앞자리 숫자 크기순(110A → 143 → 1020 …), 숫자가 없으면 뒤로.
fn route_sort_key(route: &str) -> (bool, u64, String) {
    let digits = route.len() - route.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    let num = route[..digits].parse().unwrap_or(u64::MAX);
    (
        digits == 0,
        if digits == 0 { 0 } else { num },
        route.to_owned(),
    )
}

impl RouteSheet {
    /// 1행(머리글)부터 모든 행의 A~G 칸.
    #[must_use]
    pub fn cells(&self) -> Vec<Vec<Cell>> {
        let text = |s: &str| {
            if s.is_empty() {
                Cell::Empty
            } else {
                Cell::Text(s.to_owned())
            }
        };
        let max_r = self.rows.len() + 1;
        let header: Vec<Cell> = DATA_COLS
            .iter()
            .chain(&["운행/휴식", "시간(분)"])
            .map(|h| text(h))
            .collect();
        let mut out = vec![header];
        // 이 행에서 다음 행까지 시간을 셀 수 없다: 둘 중 하나가 시각 없는 누락 행 (DBR D093)
        let unknown = |idx: usize| {
            is_missing(&self.rows[idx]) || self.rows.get(idx + 1).is_some_and(is_missing)
        };
        for (idx, r) in self.rows.iter().enumerate() {
            let (i, next) = (idx + 2, idx + 3);
            let mut row: Vec<Cell> = [&r.time, &r.kind, &r.stop, &r.route, &r.car]
                .map(|v| text(v))
                .into();
            row.push(Cell::Formula(format!(
                r#"IF(G{i}="운행 끝", "", IF(B{i}="운행시작", "운행시간", IF(B{i}="운행종료", "휴식시간", "")))"#
            )));
            row.push(if i < max_r {
                let minutes = if unknown(idx) {
                    r#""확인 불가""#.to_owned()
                } else {
                    format!("INT((A{next}-A{i})*1440)")
                };
                Cell::Formula(format!(r#"IF(E{next}<>E{i}, "운행 끝", {minutes})"#))
            } else {
                text("운행 끝")
            });
            out.push(row);
        }
        out
    }
}
