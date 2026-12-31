//! 작업 스레드 (원본 【6-25】~【6-47】, 【6-49】). `Client`·`Judge`·`Recorder`를 갖고 화면의 명령을 받아 알림을 보낸다.
//!
//! 화면은 확인 창(이전 기록 지우기, 예약 취소 확인 등)과 로그 문구를 맡고, 여기서는 정해진 일만 한다.
//! 시계는 주입한다: 시험은 가짜 시계로 [`Session::command`]·[`Session::poll`]을 직접 부른다.

use std::collections::HashMap;
use std::io;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use chrono::{NaiveDateTime, TimeDelta};

use crate::analyze::{AnalyzeError, RouteRules};
use crate::api::{Client, KeyCheck};
use crate::config::{Config, ConfigError};
use crate::corp::{self, CorpError, Corps};
use crate::day::{file_tag, record_files};
use crate::judge::{Event, Judge, Stop, type_label};
use crate::record::{Done, ReanalyzeError, Recorder, SaveError, reanalyze};
use crate::search::{self, AllRoutes, RouteRow, SearchError};
use crate::xlsx::RouteInfo;

/// 화면 → 작업 스레드. 인증키를 실을 수 있어 `Debug`를 두지 않는다.
pub enum Command {
    /// 노선 준비 (시작 때, 인증키를 바꾼 뒤). 기록할 노선 (ID, 이름)
    LoadRoutes(Vec<(String, String)>),
    /// API 호출 현황 (원본 【6-47】): [`Update::ApiStats`]로 답한다
    ApiStats,
    /// 인증키 확인 (원본 【6-19】 `_test_key`, 메인→보조). 빈 보조 키는 부르지 않는다
    CheckKeys {
        main: String,
        back: String,
    },
    SetKeys {
        main: String,
        back: String,
    },
    /// 노선 목록에서 체크 (DBR 원본 【6-20-3】)
    AddRoute {
        id: String,
        name: String,
    },
    /// 노선 목록 전체 (ID, 이름): 더하거나 지울 때마다, `AddRoute`보다 먼저 (D023)
    SetRouteList(Vec<(String, String)>),
    /// 노선 목록에서 체크 해제
    RemoveRoute(String),
    /// 노선 검색 (원본 【6-20】, D024). 앞뒤 빈칸을 뗀 검색어: [`Update::SearchDone`]으로 답한다
    Search(String),
    /// 기록 시작. 시작 예약은 취소된다 (확인은 화면이 먼저 받는다)
    Start,
    /// 기록 중지. 중지 예약은 취소되고 저장하지 않은 기록을 저장한다
    Stop,
    /// 갱신 주기(초). 다음 갱신 뒤부터 (원본 【6-36】【6-46】)
    SetInterval(u64),
    /// 엑셀 출처 표시 시트. 다음 저장부터 (DBR 원본 【6-25】, busr 원본은 옵션 없이 늘 씀)
    SetSourceSheet(bool),
    /// 노선별 운행 횟수·교대 회차. 다음 분석부터
    SetRules(RouteRules),
    /// 시작 예약 시각, `None`이면 취소 (원본 【6-26】【6-27】)
    ScheduleStart(Option<NaiveDateTime>),
    /// 중지 예약 시각, `None`이면 취소 (원본 【6-28】【6-29】)
    ScheduleStop(Option<NaiveDateTime>),
    /// ini 저장 (화면 스레드에서 파일을 쓰지 않으려고, DBR D025). 경로, 설정
    SaveConfig(PathBuf, Box<Config>),
    /// 기록 폴더의 기록 파일 목록: [`Update::RecordFiles`]로 답한다 (DBR D105)
    RecordFiles,
    /// 기록 파일을 지금 모양으로 다시 분석해 새 `_완료_v2`를 쓴다 (DBR D105)
    Reanalyze(PathBuf),
    /// 마지막 저장, 분석이 끝나기를 기다린 뒤 끝낸다 (원본 【6-49】)
    Quit,
}

/// 작업 스레드 → 화면.
#[derive(Debug)]
pub enum Update {
    /// 판정이 알린 일
    Judge(Event),
    /// 노선 준비 끝 (DBR 원본 【6-20】 "노선 초기화 완료"): 기록할 노선 (ID, 이름) 목록 순서대로. `types`: 노선 ID → 종류 코드 (DBR D085)
    RoutesReady {
        selected: Vec<(String, String)>,
        types: HashMap<String, String>,
    },
    /// 기록을 시작했다: 실시간 파일, 갱신 주기(초). 화면은 절전 안내도 함께 찍는다 (DBR D044)
    Started {
        path: PathBuf,
        interval: u64,
    },
    /// 노선 준비가 끝나지 않아 시작하지 않았다 (원본 "노선 정보 초기화가 완료되지 않았습니다.")
    NotReady,
    /// 선택된 노선이 없어 시작하지 않았다
    NoRoutes,
    /// 실시간 파일을 만들지 못해 시작하지 않았다 (원본 "엑셀 파일 생성 실패")
    StartFailed(SaveError),
    Stopped,
    SaveFailed(SaveError),
    /// 완료 전환 (원본 "완료 전환: {파일}") 뒤 새 실시간 파일 ("실시간 기록파일 변경").
    /// `analysis`: `_완료`에 넣은 노선 분석 탭의 불법 횟수(여객자동차법, 근로기준법), 판정한 노선이 없으면 `None`,
    /// 실패면 원자료 탭만 (DBR D092, D021)
    Completed {
        done: PathBuf,
        live: PathBuf,
        analysis: Result<Option<(usize, usize)>, AnalyzeError>,
    },
    /// 완료 전환 실패. 다음 저장 때 다시 시도한다 (DBR D047)
    CompleteFailed(io::Error),
    /// 갱신 간격이 주기+60초를 넘었다: PC 절전으로 `minutes`분 기록 공백 (DBR D044)
    Woke {
        minutes: i64,
    },
    /// ini를 저장하지 못했다 (원본은 조용히 넘어감, DBR D047 경고)
    ConfigFailed(ConfigError),
    /// [`Command::ApiStats`] 답: `Endpoint::ALL` 순 오늘·어제 호출 수
    ApiStats {
        today: [u32; 5],
        yesterday: [u32; 5],
    },
    /// [`Command::CheckKeys`] 결과. 보조 키가 비었으면 `back`은 `None`
    KeysChecked {
        main: KeyCheck,
        back: Option<KeyCheck>,
    },
    /// [`Command::Search`] 결과
    SearchDone {
        query: String,
        result: Result<Vec<RouteRow>, SearchError>,
    },
    /// 회사 표의 새 판을 받지 못했다. 있던 표로 계속한다 (D024)
    CorpTableFailed(CorpError),
    /// 예약 시각이 되었다. `applied`: 시작(중지)했으면 true, 이미 기록 중(중지됨)이라 예약만 풀었으면 false
    ScheduleReached {
        start: bool,
        applied: bool,
    },
    /// [`Command::RecordFiles`] 답: 기록 파일, 새 것부터
    RecordFiles(Vec<PathBuf>),
    /// [`Command::Reanalyze`] 결과: 읽은 파일, 새 `_완료_v2`와 불법 횟수
    Reanalyzed {
        src: PathBuf,
        result: Result<Done, ReanalyzeError>,
    },
    /// 기록 중 갱신 한 번을 마쳤다: 마친 시각, 다음 갱신 예정 (화면 상태 줄, DBR D083).
    /// `resume`: 모든 노선의 조회가 멈췄으면 다시 조회할 시각 (DBR D129)
    Refreshed {
        at: NaiveDateTime,
        next: NaiveDateTime,
        resume: Option<NaiveDateTime>,
    },
}

/// 판정이 알린 기록·도착 누락을 기록에 넣고, 일찍 잡힌 출발은 고치고, 떠나지 않은 출발은 지운다.
fn keep_records(recorder: &mut Recorder, events: &[Event]) {
    for e in events {
        if let Event::Record { record, .. } = e {
            recorder.push(record.clone());
        } else if let Event::Observed(record) = e {
            recorder.push_observed(record.clone());
        } else if let Event::DepartureFixed { old, new } = e {
            recorder.replace(old, new.clone());
        } else if let Event::DepartureCancelled(record) = e {
            recorder.remove(record);
        }
    }
}

/// 처음 값 (ini).
pub struct Settings {
    /// 실시간·완료 파일을 두는 폴더
    pub dir: PathBuf,
    pub interval: u64,
    pub source_sheet: bool,
    pub rules: RouteRules,
}

pub type Clock = Box<dyn Fn() -> NaiveDateTime + Send>;
pub type Sink = Box<dyn FnMut(Update) + Send>;
/// 회사 표 엑셀을 받는 함수 ([`corp::download`], 시험 때는 가짜)
pub type Download = fn() -> Result<Vec<u8>, CorpError>;

/// 깨어남으로 보는 여유 (DBR D044)
const WAKE_SLACK: TimeDelta = TimeDelta::seconds(60);
/// 명령이 없어도 예약·깨어남을 보는 간격 (원본 예약 타이머 1초)
const POLL: Duration = Duration::from_secs(1);
/// 새 기록이 없을 때 실패한 완료 전환을 다시 해 보는 간격 (DBR D109)
const COMPLETE_RETRY: TimeDelta = TimeDelta::minutes(10);

pub struct Session {
    client: Client,
    judge: Judge,
    settings: Settings,
    clock: Clock,
    sink: Sink,
    ready: bool,
    /// 기록 중이면 `Some`
    recorder: Option<Recorder>,
    /// 다음 갱신 예정 시각
    due: NaiveDateTime,
    /// 마지막 갱신이 끝난 시각
    refreshed: NaiveDateTime,
    /// 완료 전환이 실패하면 새 기록이 없는 동안 이때까지 다시 하지 않는다
    complete_after: NaiveDateTime,
    start_at: Option<NaiveDateTime>,
    stop_at: Option<NaiveDateTime>,
    /// 회사 검색용 전체 노선. 처음 찾을 때 받아 켠 동안 다시 쓴다 (D024)
    all_routes: Option<AllRoutes>,
    /// 회사 표. 노선을 처음 불러오거나 찾을 때 읽는다
    corps: Option<Corps>,
    download: Download,
    corp_job: Option<JoinHandle<Result<Corps, CorpError>>>,
}

impl Session {
    #[must_use]
    pub fn new(client: Client, settings: Settings, clock: Clock, sink: Sink) -> Self {
        let now = clock();
        Self {
            client,
            judge: Judge::new(now),
            settings,
            clock,
            sink,
            ready: false,
            recorder: None,
            due: now,
            refreshed: now,
            complete_after: now,
            start_at: None,
            stop_at: None,
            all_routes: None,
            corps: None,
            download: corp::download,
            corp_job: None,
        }
    }

    /// 회사 표를 받는 함수를 바꾼다 (시험용).
    #[must_use]
    pub fn with_download(mut self, download: Download) -> Self {
        self.download = download;
        self
    }

    /// 오늘 받은 회사 표가 없으면 새로 받기 시작한다. 프로그램을 켤 때 한 번 부른다 (D031).
    /// 받는 동안 검색도 기록도 기다리지 않게 따로 돈다. 새 표는 그다음 검색과 노선 불러오기부터 쓴다.
    pub fn update_corps(&mut self) {
        if !corp::due(&self.settings.dir, (self.clock)()) {
            return;
        }
        let (dir, download) = (self.settings.dir.clone(), self.download);
        self.corp_job = Some(thread::spawn(move || {
            let bytes = download()?;
            let corps = corp::read(&bytes).ok_or(CorpError::Format)?;
            corp::store(&dir, &bytes).or(Err(CorpError::Write))?;
            Ok(corps)
        }));
    }

    /// 스레드에서 명령을 받으며 돈다. 명령 채널이 닫혀도 `Quit`처럼 끝낸다.
    #[must_use]
    pub fn spawn(mut self, commands: Receiver<Command>) -> JoinHandle<()> {
        thread::spawn(move || {
            'run: loop {
                let mut next = commands.recv_timeout(self.poll());
                // 온 명령을 다 한 뒤에 예약을 본다: 한꺼번에 더한 노선 중 일부만으로 기록을 시작하지 않게 (busr만, D005)
                loop {
                    match next {
                        Ok(Command::Quit) | Err(RecvTimeoutError::Disconnected) => break 'run,
                        Ok(cmd) => self.command(cmd),
                        Err(RecvTimeoutError::Timeout) => break,
                    }
                    next = commands.recv_timeout(Duration::ZERO);
                }
            }
            self.quit();
        })
    }

    #[must_use]
    pub fn client(&self) -> &Client {
        &self.client
    }

    /// 명령 하나를 처리한다. `Quit`은 [`quit`](Self::quit).
    pub fn command(&mut self, cmd: Command) {
        match cmd {
            Command::LoadRoutes(selected) => {
                self.ready = false;
                let events = self.judge.init_routes(&mut self.client, &selected);
                self.send_events(events);
                self.ready = true;
                let selected = self.judge.routes().iter();
                let selected = selected.map(|r| (r.id.clone(), r.name.clone())).collect();
                self.send(Update::RoutesReady {
                    selected,
                    types: self.judge.route_types().clone(),
                });
            }
            Command::ApiStats => self.send(Update::ApiStats {
                today: self.client.stats_today,
                yesterday: self.client.stats_yesterday,
            }),
            Command::CheckKeys { main, back } => {
                let main = self.client.check_key(&main);
                let back = (!back.is_empty()).then(|| self.client.check_key(&back));
                self.send(Update::KeysChecked { main, back });
            }
            Command::SetKeys { main, back } => self.client.set_keys(&main, &back),
            Command::AddRoute { id, name } => {
                let events = self.judge.add_route(&mut self.client, &id, &name);
                self.send_events(events);
            }
            Command::SetRouteList(list) => self.judge.set_route_list(list),
            Command::RemoveRoute(id) => self.judge.remove_route(&id),
            Command::Search(query) => self.search(query),
            Command::Start => {
                self.start_at = None;
                self.start();
            }
            Command::Stop => {
                self.stop_at = None;
                self.stop();
            }
            Command::SetInterval(v) => self.settings.interval = v,
            Command::SetSourceSheet(on) => self.settings.source_sheet = on,
            Command::SetRules(rules) => self.settings.rules = rules,
            Command::ScheduleStart(at) => self.start_at = at,
            Command::ScheduleStop(at) => self.stop_at = at,
            Command::SaveConfig(path, config) => {
                if let Err(e) = config.save(&path) {
                    self.send(Update::ConfigFailed(e));
                }
            }
            Command::RecordFiles => {
                self.send(Update::RecordFiles(record_files(&self.settings.dir)));
            }
            Command::Reanalyze(src) => {
                let result = reanalyze(
                    &src,
                    &self.settings.rules,
                    &self.route_info(),
                    self.settings.source_sheet,
                );
                self.send(Update::Reanalyzed { src, result });
            }
            Command::Quit => self.quit(),
        }
    }

    /// 할 일(분석 끝, 깨어남, 예약, 갱신)을 하고 다음에 볼 때까지 기다릴 시간을 돌려준다.
    pub fn poll(&mut self) -> Duration {
        let now = (self.clock)();
        self.take_corps();
        if self.recorder.is_some() {
            let gap = now - self.refreshed;
            if gap > self.interval() + WAKE_SLACK {
                self.send(Update::Woke {
                    minutes: gap.num_minutes(),
                });
            }
        }
        if self.start_at.is_some_and(|t| now >= t) {
            self.start_at = None;
            let applied = self.recorder.is_none();
            self.send(Update::ScheduleReached {
                start: true,
                applied,
            });
            if applied {
                self.start();
            }
        }
        if self.stop_at.is_some_and(|t| now >= t) {
            self.stop_at = None;
            let applied = self.recorder.is_some();
            self.send(Update::ScheduleReached {
                start: false,
                applied,
            });
            if applied {
                self.stop();
            }
        }
        if self.recorder.is_some() && now >= self.due {
            self.refresh(now);
        }
        let until_due = (self.due - (self.clock)()).to_std().unwrap_or_default();
        if self.recorder.is_some() {
            until_due.min(POLL)
        } else {
            POLL
        }
    }

    fn search(&mut self, query: String) {
        let result = if search::is_number(&query) {
            search::by_number(&mut self.client, &query)
        } else {
            self.search_name(&query)
        };
        if let Err(SearchError::Failed { warn_limit: true }) = result {
            self.send(Update::Judge(Event::LimitWarning));
        }
        self.send(Update::SearchDone { query, result });
    }

    fn search_name(&mut self, query: &str) -> Result<Vec<RouteRow>, SearchError> {
        let all = match self.all_routes.take() {
            Some(all) => all,
            None => search::all_routes(&mut self.client)?,
        };
        let dir = &self.settings.dir;
        let corps = self.corps.get_or_insert_with(|| corp::load(dir));
        let rows = search::by_name(&all, corps, query);
        self.all_routes = Some(all);
        Ok(rows)
    }

    /// 회사 표 받기가 끝났으면 바꾼다.
    fn take_corps(&mut self) {
        let Some(job) = self.corp_job.take_if(|j| j.is_finished()) else {
            return;
        };
        // 읽다가 패닉해도(믿지 않는 파일) 기록은 계속한다
        match job.join().unwrap_or(Err(CorpError::Format)) {
            Ok(corps) => self.corps = Some(corps),
            Err(e) => self.send(Update::CorpTableFailed(e)),
        }
    }

    /// 기록 중이면 마지막 저장 (원본 【6-49】).
    pub fn quit(&mut self) {
        if let Some(mut recorder) = self.recorder.take() {
            self.finish_trips(&mut recorder);
            self.final_save(&mut recorder);
        }
    }

    /// 원본 【6-33】
    fn start(&mut self) {
        if self.recorder.is_some() {
            return;
        }
        if !self.ready {
            self.send(Update::NotReady);
            return;
        }
        if self.judge.routes().is_empty() {
            self.send(Update::NoRoutes);
            return;
        }
        let now = (self.clock)();
        let routes: Vec<(&str, &str)> = self
            .judge
            .routes()
            .iter()
            .map(|r| (r.rtype.as_str(), r.name.as_str()))
            .collect();
        let tag = file_tag(&routes);
        let mut recorder = Recorder::new(&self.settings.dir, &tag, now, self.settings.source_sheet);
        if let Err(e) = recorder.save(now) {
            self.send(Update::StartFailed(e));
            return;
        }
        self.send(Update::Started {
            path: recorder.live_path().to_owned(),
            interval: self.settings.interval,
        });
        self.recorder = Some(recorder);
        self.due = now;
        self.refreshed = now;
    }

    /// 원본 【6-35】·【6-30】: 확인 창은 화면이 띄운다.
    fn stop(&mut self) {
        let Some(mut recorder) = self.recorder.take() else {
            return;
        };
        self.send(Update::Stopped);
        self.finish_trips(&mut recorder);
        self.final_save(&mut recorder);
    }

    /// 도착할 시간이 지난 바퀴를 도착 누락으로 남긴다 (DBR D119).
    fn finish_trips(&mut self, recorder: &mut Recorder) {
        let events = self.judge.finish((self.clock)());
        keep_records(recorder, &events);
        self.send_events(events);
    }

    /// 원본 【6-41】: 완료 전환 없이 실시간 파일만.
    fn final_save(&mut self, recorder: &mut Recorder) {
        if recorder.unsaved() {
            recorder.source = self.settings.source_sheet;
            if let Err(e) = recorder.save((self.clock)()) {
                self.send(Update::SaveFailed(e));
            }
        }
    }

    /// 갱신 한 번 (원본 【6-36】【6-37】).
    fn refresh(&mut self, now: NaiveDateTime) {
        let events = self.judge.step(&mut self.client, now);
        let Some(mut recorder) = self.recorder.take() else {
            return;
        };
        keep_records(&mut recorder, &events);
        self.send_events(events);
        // 새 기록이 없어도 하루가 끝났으면 완료 전환 (DBR D109)
        recorder.day_over = self.judge.day_over(now);
        if recorder.unsaved() || (now >= self.complete_after && recorder.completable(now)) {
            self.auto_save(&mut recorder, now);
        }
        self.recorder = Some(recorder);
        // 원본: 다음 = 이번 예정 + 주기, 주기를 통째로 넘겼으면 지금부터
        let interval = self.interval();
        let base = if now >= self.due + interval {
            now
        } else {
            self.due
        };
        self.due = base + interval;
        self.refreshed = (self.clock)();
        self.send(Update::Refreshed {
            at: self.refreshed,
            next: self.due,
            resume: self.judge.resume_at(),
        });
    }

    /// 원본 【6-40】【6-42】: 완료 전환 뒤 저장.
    fn auto_save(&mut self, recorder: &mut Recorder, now: NaiveDateTime) {
        recorder.source = self.settings.source_sheet;
        recorder.info = self.route_info();
        match recorder.rollover(now, &self.settings.rules) {
            Ok(Some(done)) => self.send(Update::Completed {
                done: done.path,
                live: recorder.live_path().to_owned(),
                analysis: done.analysis,
            }),
            Ok(None) => {}
            Err(e) => {
                self.complete_after = now + COMPLETE_RETRY;
                self.send(Update::CompleteFailed(e));
            }
        }
        if let Err(e) = recorder.save(now) {
            self.send(Update::SaveFailed(e));
        }
    }

    /// 노선 분석 탭 노선 정보: 탭 이름(노선 이름 앞 31자) → 지금 판정이 가진 노선 값 (DBR D103)
    fn route_info(&self) -> HashMap<String, RouteInfo> {
        let stop = |s: &Stop| format!("{} ({})", s.name, s.ars);
        self.judge
            .routes()
            .iter()
            .map(|r| {
                let part = |name: &str, v: &str, unit: &str| {
                    (!v.trim().is_empty()).then(|| format!("{name} {}{unit}", v.trim()))
                };
                let hours: Vec<String> = [
                    part("첫차", r.first_bus.as_deref().unwrap_or(""), ""),
                    part("막차", r.last_bus.as_deref().unwrap_or(""), ""),
                    part("배차간격", &r.term, "분"),
                ]
                .into_iter()
                .flatten()
                .collect();
                let info = RouteInfo {
                    kind: type_label(&r.rtype).to_owned(),
                    length: r.length.clone(),
                    stops: r.stations.len(),
                    first: stop(r.first_stop()),
                    last: stop(r.last_stop()),
                    hours: hours.join("  ·  "),
                };
                (r.name.chars().take(31).collect(), info)
            })
            .collect()
    }

    /// 갱신 주기. 시각 계산이 넘치지 않게 하루로 자른다 (원본은 주기에 상한이 없지만 하루 넘는 주기는 쓰지 않는다).
    fn interval(&self) -> TimeDelta {
        TimeDelta::seconds(i64::try_from(self.settings.interval.min(86_400)).unwrap_or(86_400))
    }

    fn send(&mut self, update: Update) {
        (self.sink)(update);
    }

    fn send_events(&mut self, events: Vec<Event>) {
        for mut e in events {
            // API는 공동배차 노선도 회사를 하나만 준다. 전화번호는 회사마다 여럿이라 적지 않는다 (D027)
            if let Event::RouteLoaded(r) = &mut e {
                let corps = self
                    .corps
                    .get_or_insert_with(|| corp::load(&self.settings.dir));
                if let Some(c) = corps.get(&r.name).filter(|c| c.len() > 1) {
                    r.corp = format!("{} 공동배차", c.join(", "));
                }
            }
            self.send(Update::Judge(e));
        }
    }
}
