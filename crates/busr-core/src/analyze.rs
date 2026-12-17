//! 하루 기록 분석: 차량 분류·정렬·불법 횟수와 노선별 시트의 셀 값·수식
//! (원본 【5-A】 = 대진여객운행분석기 v2.4 `process_excel`, `format_route_sheet`, `classify_car`).

use std::collections::{HashMap, HashSet};
use std::fmt;

use chrono::NaiveDateTime;

use crate::xlsx::{DATA_COLS, Record};

/// 노선 → (하루 운행 횟수, 교대 회차 0=없음). ini `[route_rules]`와 같은 값. 없는 노선은 불법 판정을 하지 않는다.
pub type RouteRules = HashMap<String, (usize, usize)>;

/// 출발 기록이 없는 바퀴의 운행시작 행 A열 (D093)
pub const NO_START: &str = "출발 API 누락";
/// 도착 기록·관찰이 없는 바퀴의 운행종료 행 A열 (D093)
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
    /// 불법 판정(H열)을 하는가 — 운행 횟수 기준이 있는 노선
    pub judge: bool,
    /// 바퀴 수 미달 차량번호
    pub short_cars: HashSet<String>,
}

#[derive(Debug)]
pub struct Analysis {
    /// 노선 탭 순서대로
    pub sheets: Vec<RouteSheet>,
    pub illegal: usize,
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

/// 차량 하나의 시각순 기록에 빠진 출발·도착 행을 넣는다 (D093).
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

/// 기록을 분석한다. 차량마다 빠진 출발·도착 행을 넣고(D093), 기준을 넘거나 시작/종료 짝이 안 맞는 차량은 빼고,
/// 기준에 못 미친 차량은 "바퀴 수 미달"로 남긴다. `observed`: 도착 누락 관찰.
///
/// # Errors
/// 데이터시각 형식이 틀리면 `BadTime`, 남는 기록이 없으면 `Empty`.
pub fn analyze(
    records: Vec<Record>,
    observed: &[Record],
    rules: &RouteRules,
) -> Result<Analysis, AnalyzeError> {
    let trip = |route: &str| rules.get(route).map(|&(t, _)| (t * 2, t));
    let limit = |route: &str| {
        rules
            .get(route)
            .and_then(|&(_, s)| (s != 0).then_some(s * 2 + 1))
    };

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
                // 앞 운행시간을 모르면 가장 낮은 기준(10분)으로만: 그보다 덜 쉬었으면 불법은 확정 (D093③)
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
                rows: g.iter().map(|(_, r)| r.clone()).collect(),
                name,
            }
        })
        .collect();
    sheets.sort_by_cached_key(|s| route_sort_key(&s.name));
    Ok(Analysis { sheets, illegal })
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
    /// 1행(머리글)부터 모든 행의 A~H(판정 없으면 A~G) 칸.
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
        let mut header: Vec<Cell> = DATA_COLS
            .iter()
            .chain(&["운행/휴식", "시간(분)"])
            .map(|h| text(h))
            .collect();
        if self.judge {
            header.push(Cell::Formula(format!(
                r#""불법 : " & COUNTIF(H2:H{max_r}, "불법")"#
            )));
        }
        let mut out = vec![header];
        // 이 행에서 다음 행까지 시간을 셀 수 없다: 둘 중 하나가 시각 없는 누락 행 (D093)
        let unknown = |idx: usize| {
            is_missing(&self.rows[idx]) || self.rows.get(idx + 1).is_some_and(is_missing)
        };
        for (idx, r) in self.rows.iter().enumerate() {
            let (i, next, prev) = (idx + 2, idx + 3, idx + 1);
            let last_of_car = self.rows.get(idx + 1).is_none_or(|x| x.car != r.car);
            let minutes = if unknown(idx) {
                r#""확인 불가""#.to_owned()
            } else {
                format!("INT((A{next}-A{i})*1440)")
            };
            let mut row: Vec<Cell> = [&r.time, &r.kind, &r.stop, &r.route, &r.car]
                .map(|v| text(v))
                .into();
            if self.short_cars.contains(&r.car) {
                row.push(Cell::Formula(format!(
                    r#"IF(G{i}="바퀴 수 미달", "", IF(B{i}="운행시작", "운행시간", IF(B{i}="운행종료", "휴식시간", "")))"#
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
                    r#"IF(OR(G{i}="교대", G{i}="운행 끝"), "", IF(B{i}="운행시작", "운행시간", IF(B{i}="운행종료", "휴식시간", "")))"#
                )));
                row.push(if i < max_r {
                    let gap = format!(r#"IF(E{next}<>E{i}, "운행 끝", {minutes})"#);
                    Cell::Formula(match self.limit {
                        Some(l) => {
                            format!(r#"IF(COUNTIF($E$2:E{next}, E{next})={l}, "교대", {gap})"#)
                        }
                        None => gap,
                    })
                } else {
                    text("운행 끝")
                });
                if self.judge {
                    let judged = format!(
                        r#"IF(OR(AND(N(G{prev}) < 120, G{i} < 10), AND(N(G{prev}) >= 120, N(G{prev}) < 240, G{i} < 15), AND(N(G{prev}) >= 240, G{i} < 30)), "불법", "정상")"#
                    );
                    // 쉰 시간을 모르면 판정 불가, 앞 운행시간만 모르면 10분 미만일 때만 불법 확정 (D093③)
                    let judged = if unknown(idx) || (idx > 0 && unknown(idx - 1)) {
                        format!(
                            r#"IF(G{i}="확인 불가", "판정 불가", IF(G{prev}="확인 불가", IF(G{i} < 10, "불법", "판정 불가"), {judged}))"#
                        )
                    } else {
                        judged
                    };
                    row.push(Cell::Formula(format!(
                        r#"IF(B{i}<>"운행종료", "", IF(OR(G{i}="", G{i}="교대", G{i}="운행 끝"), "", {judged}))"#
                    )));
                }
            }
            out.push(row);
        }
        out
    }
}
