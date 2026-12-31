//! 작업 스레드 알림 → 원본 로그 문구 (원본 【6-12】, REFERENCE R§6).
//!
//! 컬러 이모지는 단색 글자로 바꾼다 (DBR F11, DBR D060): 💤→`[정지]`, ⚠→`[경고]`, ❌→`[오류]`, 📅→`[날짜]`, 📁→`[파일]`,
//! 📊→`[분석]`, ⏰→`[예약]`(DBR D063). ★·▶·■·⚙은 단색이라 그대로.
//! 화면이 직접 하는 일(기록 중지, 예약 등록·취소, 설정 바꾸기)의 줄은 그 화면 코드가 [`Log::push`]로 쓴다.

use std::collections::{HashSet, VecDeque};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};

use busr_core::corp::CorpError;
use busr_core::day::log_name;
use busr_core::judge::{Event, Watched};
use busr_core::record::SaveError;
use busr_core::session::Update;
use chrono::{Local, NaiveDateTime, NaiveTime};

/// 원본 `setMaximumBlockCount(3000)`
pub const MAX_LINES: usize = 3000;

/// 불법 횟수 (여객자동차법 바퀴, 근로기준법 근무)를 괄호로 (DBR D124). 판정한 노선이 없으면 빈 글자 (D021)
pub fn illegal_text(count: Option<(usize, usize)>) -> String {
    count.map_or_else(String::new, |(trips, shifts)| {
        format!(" (불법: 여객자동차법 {trips}회 · 근로기준법 {shifts}건)")
    })
}

/// 알림 하나의 로그 줄들 (시각 없이). 확인 창으로 알리는 알림(`NotReady` 등)과 로그가 없는 알림은 빈 목록.
/// `Skipped`의 반복 줄이기는 [`Log::update`]가 한다.
#[must_use]
pub fn lines(update: &Update) -> Vec<String> {
    match update {
        Update::Judge(e) => event_line(e).into_iter().collect(),
        Update::RoutesReady { selected, .. } => {
            let none = if selected.is_empty() {
                " — [노선 검색]에서 노선을 고르거나 왼쪽 노선 목록에서 체크하세요."
            } else {
                ""
            };
            vec![format!(
                "노선 초기화 완료: {}개 노선 선택됨{none}",
                selected.len()
            )]
        }
        Update::Started { path, interval } => vec![
            format!("자동 저장 파일: {}", path.display()),
            format!("▶ 자동 기록을 시작합니다. (주기: {interval}초)"),
        ],
        Update::SaveFailed(e) => vec![save_error(e)],
        Update::Completed {
            done,
            live,
            analysis,
        } => vec![
            format!("[파일] 완료 전환: {}", file_name(done)),
            match analysis {
                Ok(count) => format!("[분석] 노선 분석 탭 추가{}", illegal_text(*count)),
                Err(e) => format!("[경고] 분석 실패: {e} → 완료 파일에는 원자료만 남습니다."),
            },
            format!("[파일] 실시간 기록파일 변경: {}", file_name(live)),
        ],
        // 원본은 다음 파일로 넘어가지만 Rust판은 다음 저장 때 다시 시도한다 (DBR D047)
        Update::CompleteFailed(e) => vec![format!(
            "[경고] 완료 전환 실패(파일 사용 중) → 다음 저장 때 다시 시도: {e}"
        )],
        Update::ConfigFailed(e) => vec![format!("[경고] {e}")],
        Update::Woke { minutes } => vec![format!("PC 절전으로 {minutes}분 기록 공백")],
        Update::ScheduleReached { start, applied } => vec![
            match (start, applied) {
                (true, true) => "[예약] 예약 시각이 되었습니다. 기록을 시작합니다.",
                (true, false) => {
                    "[예약] 예약 시각이 되었으나 이미 기록 중이므로 시작 예약을 해제합니다."
                }
                (false, true) => "[예약] 예약 시각이 되었습니다. 기록을 중지합니다.",
                (false, false) => {
                    "[예약] 예약 시각이 되었으나 이미 기록이 중지되어 중지 예약을 해제합니다."
                }
            }
            .into(),
        ],
        Update::CorpTableFailed(e) => vec![format!(
            "[경고] 새 버스회사 표를 받지 못해 있던 표를 씁니다 ({}). 검색과 기록에는 문제없고 다음에 켤 때 다시 받습니다. 계속되면 알려 주세요: https://github.com/metapbl/BusR/issues",
            match e {
                CorpError::Network => "서울 열린데이터광장 접속 실패",
                CorpError::Format => "받은 표를 읽지 못함",
                CorpError::Write => "폴더에 쓰지 못함",
            }
        )],
        Update::Reanalyzed { src, result } => vec![match result {
            Ok(done) => format!(
                "[분석] 다시 분석: {} → {}{}",
                file_name(src),
                file_name(&done.path),
                illegal_text(done.analysis.as_ref().ok().copied().flatten())
            ),
            Err(e) => format!("[경고] 다시 분석 실패: {}: {e}", file_name(src)),
        }],
        // 원본은 확인 창 (화면이 띄운다), 중지 줄은 중지를 누른 화면이 쓴다
        // 인증키 확인 결과·API 현황은 창이, 갱신 시각은 상태 줄이 보인다
        Update::NotReady
        | Update::NoRoutes
        | Update::StartFailed(_)
        | Update::Stopped
        | Update::KeysChecked { .. }
        | Update::ApiStats { .. }
        | Update::RecordFiles(_)
        | Update::SearchDone { .. }
        | Update::Refreshed { .. } => Vec::new(),
    }
}

/// 출발이 이상한 버스의 이동 (로그 파일에만, DBR D160)
fn watched_line(w: &Watched) -> String {
    let gap = w.gap.map_or("없음".into(), |g| {
        format!("{}분 {}초 전", g.num_minutes(), g.num_seconds() % 60)
    });
    let look = w.look.as_ref().map_or("안 보임".into(), |l| {
        format!(
            "{} {}번째 정류소에서 {}km, 남은 시간 {}초",
            l.time, l.nth, l.dist, l.eta
        )
    });
    format!(
        "[관찰] {} {} 출발 {} (앞차 {gap}) → {look}",
        w.route, w.car, w.start
    )
}

fn event_line(e: &Event) -> Option<String> {
    Some(match e {
        Event::Record { record, status } => format!("★ {} {} → {status}", record.route, record.car),
        Event::Observed(r) => format!(
            "☆ {} {} → [종점도착 누락] 마지막 확인 {} {}",
            r.route, r.car, r.stop, r.time
        ),
        Event::DepartureFixed { old, new } => format!(
            "[고침] {} {} → 출발 {} → {} {} (차고지에서 일찍 잡힘)",
            old.route, old.car, old.time, new.stop, new.time
        ),
        Event::DepartureCancelled(r) => format!(
            "[지움] {} {} → 출발 {} (첫 정류소를 떠나지 않음)",
            r.route, r.car, r.time
        ),
        Event::Suspended { route, first } => {
            format!("[정지] {route} 운행 종료 → 첫차 {first} 5분 전까지 POS 정지")
        }
        Event::LimitWarning => "[경고] 모든 인증키의 호출 한도가 초과되었습니다.".into(),
        Event::NewDay => "[날짜] 날짜가 바뀌었습니다. 통계를 초기화합니다.".into(),
        Event::RouteLoaded(r) => {
            let (first, last) = (r.first_stop(), r.last_stop());
            // 원본은 첫차·막차가 없으면 파이썬 `None`을 찍는다
            let time = |t: &Option<String>| t.clone().unwrap_or_else(|| "None".into());
            format!(
                "  [{}] 첫: {}({}) / 종점: {}({}) / 운수사: {} / 첫차: {} / 막차: {}",
                r.name,
                first.name,
                first.ars,
                last.name,
                last.ars,
                r.corp,
                time(&r.first_bus),
                time(&r.last_bus)
            )
        }
        Event::NoStations { route } => {
            format!("[경고] [{route}] 정류소 목록 API 실패 → 출발·도착 판정 비활성")
        }
        Event::Skipped { route } => format!("[경고] {route} 응답 오류 → 이번 갱신 건너뜀"),
        Event::Map { .. } | Event::MapCleared { .. } | Event::Watched(_) => return None,
    })
}

fn save_error(e: &SaveError) -> String {
    match e {
        SaveError::Locked(_) => format!("[경고] {e}"),
        SaveError::Write(_) => format!("[오류] {e}"),
    }
}

fn file_name(path: &std::path::Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

/// 로그 파일에 이어 쓰는 스레드 (DBR D114). 화면 스레드는 줄만 보낸다. 줄마다 열고 닫아 갑자기 꺼져도 그때까지 남는다.
#[derive(Debug)]
struct LogFile {
    lines: Sender<(NaiveDateTime, String)>,
    failed: Receiver<String>,
    writer: JoinHandle<()>,
}

impl LogFile {
    fn new(dir: PathBuf) -> Self {
        let (lines, rx) = mpsc::channel::<(NaiveDateTime, String)>();
        let (tx, failed) = mpsc::channel();
        let writer = thread::spawn(move || {
            let mut ok = true;
            for (time, text) in rx {
                let result = OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(dir.join(log_name(time)))
                    .and_then(|mut f| {
                        f.write_all(
                            format!("[{}] {text}\n", time.format("%Y-%m-%d %H:%M:%S")).as_bytes(),
                        )
                    });
                // 실패가 이어지면 처음 한 번만 알린다
                if let Err(e) = &result
                    && ok
                {
                    let _ = tx.send(e.to_string());
                }
                ok = result.is_ok();
            }
        });
        Self {
            lines,
            failed,
            writer,
        }
    }
}

/// 로그 창의 줄들: `[시:분:초] 문구`, 오래된 줄부터 지워 [`MAX_LINES`]줄까지.
#[derive(Debug, Default)]
pub struct Log {
    lines: VecDeque<String>,
    /// 응답 오류로 건너뛰는 중인 노선 (DBR D059)
    skipping: HashSet<String>,
    file: Option<LogFile>,
}

impl Log {
    /// `dir`: 로그 파일도 쓸 폴더 (DBR D114)
    #[must_use]
    pub fn new(dir: Option<PathBuf>) -> Self {
        Self {
            file: dir.map(LogFile::new),
            ..Self::default()
        }
    }

    pub fn push(&mut self, time: NaiveTime, text: &str) {
        self.show(format!("[{}] {text}", time.format("%H:%M:%S")));
        self.write(Local::now().date_naive().and_time(time), text);
    }

    /// 시각 없는 줄 (늘 해당하는 안내)
    pub fn push_plain(&mut self, text: &str) {
        self.show(text.to_owned());
        self.write(Local::now().naive_local(), text);
    }

    fn show(&mut self, line: String) {
        if self.lines.len() == MAX_LINES {
            self.lines.pop_front();
        }
        self.lines.push_back(line);
    }

    fn write(&self, time: NaiveDateTime, text: &str) {
        if let Some(f) = &self.file {
            let _ = f.lines.send((time, text.to_owned()));
        }
    }

    /// 이 폴더의 로그 파일에도 쓰기 시작한다 (DBR D114)
    pub fn save_to(&mut self, dir: PathBuf) {
        self.file = Some(LogFile::new(dir));
    }

    /// 남은 줄을 다 쓰고 파일 쓰기를 끝낸다
    pub fn stop_saving(&mut self) {
        if let Some(LogFile { lines, writer, .. }) = self.file.take() {
            drop(lines);
            let _ = writer.join();
        }
    }

    /// 파일에 쓰지 못했으면 화면에 알린다
    pub fn check_file(&mut self, time: NaiveTime) {
        if let Some(e) = self.file.as_ref().and_then(|f| f.failed.try_recv().ok()) {
            self.push(
                time,
                &format!("[경고] 로그 파일을 저장하지 못했습니다: {e}"),
            );
        }
    }

    /// 알림을 로그에 쓴다. 같은 노선의 `Skipped`가 이어지면 처음 한 번만, 그 노선 응답이 다시 오면
    /// `{노선} 응답 정상` 한 줄 (DBR D059).
    pub fn update(&mut self, time: NaiveTime, update: &Update) {
        if let Update::Judge(Event::Watched(w)) = update {
            self.write(Local::now().date_naive().and_time(time), &watched_line(w));
            return;
        }
        if let Update::Judge(e) = update {
            if let Event::Skipped { route } = e
                && !self.skipping.insert(route.clone())
            {
                return;
            }
            if let Event::Map { route, .. } | Event::MapCleared { route } = e
                && self.skipping.remove(route)
            {
                self.push(time, &format!("{route} 응답 정상"));
            }
        }
        for line in lines(update) {
            self.push(time, &line);
        }
    }

    pub fn lines(&self) -> impl Iterator<Item = &str> {
        self.lines.iter().map(String::as_str)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::path::PathBuf;

    use busr_core::analyze::{RouteRules, analyze};
    use busr_core::judge::{Look, Route};
    use busr_core::record::{Done, ReanalyzeError, Recorder};
    use busr_core::xlsx::{ReadError, Record};
    use chrono::NaiveDate;

    use super::*;

    fn t(s: u32) -> NaiveTime {
        NaiveTime::from_num_seconds_from_midnight_opt(s, 0).expect("시각")
    }

    fn judge(e: Event) -> Update {
        Update::Judge(e)
    }

    /// 모든 알림 종류 (판정 이벤트 포함). 새 종류가 생기면 `lines`의 match가 먼저 알린다.
    #[expect(clippy::too_many_lines, reason = "알림 종류마다 하나")]
    fn all_updates() -> Vec<Update> {
        let missing = std::env::temp_dir().join("busr_log_test_없는_폴더");
        let now = NaiveDate::from_ymd_opt(2026, 12, 9)
            .and_then(|d| d.and_hms_opt(10, 0, 0))
            .expect("시각");
        let write_error = Recorder::new(&missing, "간선_650", now, false)
            .save(now)
            .expect_err("없는 폴더");
        let analyze_error = analyze(Vec::new(), &[], &RouteRules::new()).expect_err("빈 기록");
        let mut route = Route::default();
        route.name = "110A고려대".into();
        route.corp = "영인운수".into();
        route.first_bus = Some("04:30".into());
        let record = Record {
            time: "2026-12-09 10:00:00".into(),
            kind: "운행시작".into(),
            stop: "A (01001)".into(),
            route: "143".into(),
            car: "서울74사1234".into(),
        };
        let mut all = vec![
            judge(Event::Record {
                record,
                status: "[A(01001) 출발]".into(),
            }),
            judge(Event::Suspended {
                route: "143".into(),
                first: "04:30".into(),
            }),
            judge(Event::LimitWarning),
            judge(Event::NewDay),
            judge(Event::RouteLoaded(Box::new(route))),
            judge(Event::Map {
                route: "143".into(),
                speeds: HashMap::new(),
                buses: Vec::new(),
            }),
            judge(Event::MapCleared {
                route: "143".into(),
            }),
            judge(Event::NoStations {
                route: "143".into(),
            }),
            judge(Event::Skipped {
                route: "143".into(),
            }),
            Update::RoutesReady {
                selected: Vec::new(),
                types: HashMap::new(),
            },
            Update::Started {
                path: PathBuf::from("운행기록_간선_650_20261209_100000.xlsx"),
                interval: 25,
            },
            Update::NotReady,
            Update::NoRoutes,
            Update::StartFailed(SaveError::Locked(std::io::Error::other("사용 중"))),
            Update::Stopped,
            Update::SaveFailed(SaveError::Locked(std::io::Error::other("사용 중"))),
            Update::SaveFailed(write_error),
            Update::Completed {
                done: PathBuf::from("운행기록_간선_650_20261208_완료.xlsx"),
                live: PathBuf::from("운행기록_간선_650_20261209_030000.xlsx"),
                analysis: Ok(Some((3, 2))),
            },
            Update::CompleteFailed(std::io::Error::other("사용 중")),
            Update::Completed {
                done: PathBuf::from("x_완료.xlsx"),
                live: PathBuf::from("y.xlsx"),
                analysis: Err(analyze_error),
            },
            Update::ConfigFailed(busr_core::config::ConfigError::Syntax),
            Update::Reanalyzed {
                src: PathBuf::from("a_완료.xlsx"),
                result: Ok(Done {
                    path: PathBuf::from("a_완료_v2.xlsx"),
                    analysis: Ok(None),
                }),
            },
            Update::Reanalyzed {
                src: PathBuf::from("b.xlsx"),
                result: Err(ReanalyzeError::Read(ReadError::NoDataSheet)),
            },
            Update::Woke { minutes: 40 },
            Update::SearchDone {
                query: "650".into(),
                result: Ok(Vec::new()),
            },
            Update::ApiStats {
                today: [1, 2, 3, 4, 5],
                yesterday: [0; 5],
            },
            Update::KeysChecked {
                main: busr_core::api::KeyCheck::Rejected,
                back: Some(busr_core::api::KeyCheck::Code("8".into())),
            },
        ];
        // 원본 순서대로 뒤에 둔다 (시험은 끝에서부터 센다)
        let reached = [(true, true), (true, false), (false, true), (false, false)]
            .map(|(start, applied)| Update::ScheduleReached { start, applied });
        let tail = all.split_off(all.len() - 2);
        all.extend(reached);
        all.extend(tail);
        all
    }

    #[test]
    fn log_corp_table_failure_is_one_line_with_address() {
        let got = lines(&Update::CorpTableFailed(CorpError::Format));
        assert_eq!(got.len(), 1);
        assert!(got[0].contains("받은 표를 읽지 못함"), "{got:?}");
        assert!(
            got[0].ends_with("https://github.com/metapbl/BusR/issues"),
            "{got:?}"
        );
    }

    #[test]
    fn observed_log_line() {
        let record = Record {
            time: "2026-12-09 14:00:00".into(),
            kind: "종점도착 누락".into(),
            stop: "C (01003) · 3번째 정류소".into(),
            route: "143".into(),
            car: "서울74사1234".into(),
        };
        assert_eq!(
            lines(&Update::Judge(Event::Observed(record))),
            [
                "☆ 143 서울74사1234 → [종점도착 누락] 마지막 확인 C (01003) · 3번째 정류소 2026-12-09 14:00:00"
            ]
        );
    }

    #[test]
    fn fixed_departure_log_line() {
        let record = Record {
            time: "2026-12-09 14:00:00".into(),
            kind: "운행시작".into(),
            stop: "A (01001)".into(),
            route: "143".into(),
            car: "서울74사1234".into(),
        };
        assert_eq!(
            lines(&Update::Judge(Event::DepartureCancelled(record.clone()))),
            ["[지움] 143 서울74사1234 → 출발 2026-12-09 14:00:00 (첫 정류소를 떠나지 않음)"]
        );
        let new = Record {
            time: "2026-12-09 14:24:00".into(),
            ..record.clone()
        };
        assert_eq!(
            lines(&Update::Judge(Event::DepartureFixed { old: record, new })),
            [
                "[고침] 143 서울74사1234 → 출발 2026-12-09 14:00:00 → A (01001) 2026-12-09 14:24:00 (차고지에서 일찍 잡힘)"
            ]
        );
    }

    #[test]
    fn log_lines_match_original_wording() {
        let all: Vec<Vec<String>> = all_updates().iter().map(lines).collect();
        let want: [&[&str]; 10] = [
            &["★ 143 서울74사1234 → [A(01001) 출발]"],
            &["[정지] 143 운행 종료 → 첫차 04:30 5분 전까지 POS 정지"],
            &["[경고] 모든 인증키의 호출 한도가 초과되었습니다."],
            &["[날짜] 날짜가 바뀌었습니다. 통계를 초기화합니다."],
            &["  [110A고려대] 첫: () / 종점: () / 운수사: 영인운수 / 첫차: 04:30 / 막차: None"],
            &[],
            &[],
            &["[경고] [143] 정류소 목록 API 실패 → 출발·도착 판정 비활성"],
            &["[경고] 143 응답 오류 → 이번 갱신 건너뜀"],
            &[
                "노선 초기화 완료: 0개 노선 선택됨 — [노선 검색]에서 노선을 고르거나 왼쪽 노선 목록에서 체크하세요.",
            ],
        ];
        for (i, w) in want.iter().enumerate() {
            assert_eq!(all[i], *w, "{i}번째");
        }
        assert_eq!(
            all[10],
            [
                "자동 저장 파일: 운행기록_간선_650_20261209_100000.xlsx",
                "▶ 자동 기록을 시작합니다. (주기: 25초)",
            ]
        );
        assert!(all[11..15].iter().all(Vec::is_empty));
        assert_eq!(all[15], ["[경고] 엑셀 파일이 열려 있어 저장을 건너뜁니다."]);
        assert!(
            all[16][0].starts_with("[오류] 저장 오류: "),
            "{:?}",
            all[16]
        );
        assert_eq!(
            all[17],
            [
                "[파일] 완료 전환: 운행기록_간선_650_20261208_완료.xlsx",
                "[분석] 노선 분석 탭 추가 (불법: 여객자동차법 3회 · 근로기준법 2건)",
                "[파일] 실시간 기록파일 변경: 운행기록_간선_650_20261209_030000.xlsx",
            ]
        );
        assert_eq!(
            all[18],
            ["[경고] 완료 전환 실패(파일 사용 중) → 다음 저장 때 다시 시도: 사용 중"]
        );
        assert_eq!(
            all[19],
            [
                "[파일] 완료 전환: x_완료.xlsx",
                "[경고] 분석 실패: 원본 엑셀에 정해진 조건에 맞는 데이터가 한 건도 없습니다. → 완료 파일에는 원자료만 남습니다.",
                "[파일] 실시간 기록파일 변경: y.xlsx",
            ]
        );
        assert_eq!(
            all[20],
            ["[경고] 설정 파일 형식이 잘못되어 저장하지 않았습니다"]
        );
        assert_eq!(all[21], ["[분석] 다시 분석: a_완료.xlsx → a_완료_v2.xlsx"]);
        assert!(
            all[22][0].starts_with("[경고] 다시 분석 실패: b.xlsx: 기록 파일을 읽지 못했습니다: "),
            "{:?}",
            all[22]
        );
        assert_eq!(all[23], ["PC 절전으로 40분 기록 공백"]);
        assert_eq!(
            all[24..].concat(),
            [
                "[예약] 예약 시각이 되었습니다. 기록을 시작합니다.",
                "[예약] 예약 시각이 되었으나 이미 기록 중이므로 시작 예약을 해제합니다.",
                "[예약] 예약 시각이 되었습니다. 기록을 중지합니다.",
                "[예약] 예약 시각이 되었으나 이미 기록이 중지되어 중지 예약을 해제합니다.",
            ]
        );
    }

    #[test]
    fn log_has_no_color_emoji_or_key() {
        // 한글·ASCII 밖의 글자는 단색 기호만 (컬러 이모지는 DBR D060·D063 대체표로)
        let allowed = "★▶■⚙→—·";
        for update in all_updates() {
            for line in lines(&update) {
                let bad: Vec<char> = line
                    .chars()
                    .filter(|c| {
                        !c.is_ascii() && !('가'..='힣').contains(c) && !allowed.contains(*c)
                    })
                    .collect();
                assert!(bad.is_empty(), "{line}: {bad:?}");
                assert!(
                    !line.contains("KEY") && !line.contains("ServiceKey"),
                    "{line}"
                );
            }
        }
    }

    #[test]
    fn log_file_appends_same_lines_as_screen() {
        let dir = std::env::temp_dir().join(format!("busr-log-file-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("임시 폴더");
        let mut log = Log::default();
        log.push(t(43200), "켜기 전");
        for text in ["첫 줄", "다시 켠 뒤"] {
            log.save_to(dir.clone());
            log.push(t(43200), text);
            log.stop_saving();
        }
        log.push(t(43200), "끈 뒤");
        let noon = Local::now().date_naive().and_time(t(43200));
        let text = std::fs::read_to_string(dir.join(log_name(noon))).expect("로그 파일");
        let date = noon.format("%Y-%m-%d");
        assert_eq!(
            text,
            format!("[{date} 12:00:00] 첫 줄\n[{date} 12:00:00] 다시 켠 뒤\n")
        );
        std::fs::remove_dir_all(&dir).expect("지우기");
    }

    #[test]
    fn watched_bus_goes_only_to_log_file() {
        let dir = std::env::temp_dir().join(format!("busr-log-watch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("임시 폴더");
        let mut log = Log::new(Some(dir.clone()));
        let seen = Watched {
            route: "1020".into(),
            car: "서울74사4236".into(),
            start: "2026-12-31 08:18:24".into(),
            gap: Some(chrono::TimeDelta::seconds(121)),
            look: Some(Look {
                time: "2026-12-31 08:19:24".into(),
                nth: 1,
                dist: "0.012".into(),
                eta: "4800".into(),
            }),
        };
        let lost = Watched {
            gap: None,
            look: None,
            ..seen.clone()
        };
        log.update(t(43200), &judge(Event::Watched(seen)));
        log.update(t(43200), &judge(Event::Watched(lost)));
        log.stop_saving();
        assert_eq!(log.lines().count(), 0);
        let noon = Local::now().date_naive().and_time(t(43200));
        let text = std::fs::read_to_string(dir.join(log_name(noon))).expect("로그 파일");
        let date = noon.format("%Y-%m-%d");
        assert_eq!(
            text,
            format!(
                "[{date} 12:00:00] [관찰] 1020 서울74사4236 출발 2026-12-31 08:18:24 (앞차 2분 1초 전) → 2026-12-31 08:19:24 1번째 정류소에서 0.012km, 남은 시간 4800초\n\
                 [{date} 12:00:00] [관찰] 1020 서울74사4236 출발 2026-12-31 08:18:24 (앞차 없음) → 안 보임\n"
            )
        );
        std::fs::remove_dir_all(&dir).expect("지우기");
    }

    #[test]
    fn log_file_failure_is_shown_once() {
        let mut log = Log::default();
        log.save_to(std::env::temp_dir().join("busr_log_test_없는_폴더"));
        let wait = |log: &mut Log| {
            log.push(t(0), "줄");
            thread::sleep(std::time::Duration::from_millis(200));
            log.check_file(t(0));
        };
        wait(&mut log);
        wait(&mut log);
        let warnings = log.lines().filter(|l| l.contains("[경고] 로그 파일"));
        assert_eq!(warnings.count(), 1);
    }

    #[test]
    fn log_keeps_last_3000_lines() {
        let mut log = Log::default();
        for i in 0..=MAX_LINES {
            log.push(t(0), &i.to_string());
        }
        assert_eq!(log.lines().count(), MAX_LINES);
        assert_eq!(log.lines().next(), Some("[00:00:00] 1"), "첫 줄이 지워짐");
        assert_eq!(log.lines().last(), Some("[00:00:00] 3000"));
    }

    #[test]
    fn log_skipped_once_until_recovered() {
        let skipped = |r: &str| judge(Event::Skipped { route: r.into() });
        let mut log = Log::default();
        log.update(t(3600), &skipped("143"));
        log.update(t(3625), &skipped("143"));
        log.update(t(3625), &skipped("162"));
        log.update(t(3650), &skipped("143"));
        log.update(
            t(3675),
            &judge(Event::MapCleared {
                route: "143".into(),
            }),
        );
        log.update(t(3700), &skipped("143"));
        // 정상인 노선의 지도 알림은 줄이 없다
        log.update(
            t(3700),
            &judge(Event::Map {
                route: "1020".into(),
                speeds: HashMap::new(),
                buses: Vec::new(),
            }),
        );
        let lines: Vec<&str> = log.lines().collect();
        assert_eq!(
            lines,
            [
                "[01:00:00] [경고] 143 응답 오류 → 이번 갱신 건너뜀",
                "[01:00:25] [경고] 162 응답 오류 → 이번 갱신 건너뜀",
                "[01:01:15] 143 응답 정상",
                "[01:01:40] [경고] 143 응답 오류 → 이번 갱신 건너뜀",
            ]
        );
    }
}
