//! 메인 창: 메뉴, 기록 표, 로그, 작업 스레드와 주고받기 (원본 【6-1】【6-3】~【6-6】, DBR F11).
//!
//! 화면 스레드는 네트워크·파일 작업을 하지 않는다: 노선 조회·저장·ini 쓰기는 작업 스레드 명령으로,
//! OS 보관소 쓰기·지우기는 짧은 스레드로 (DBR D025).

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::process::Command as Process;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use busr_core::api::{BASE_URL, Client, KeyCheck, TIMEOUT};
use busr_core::config::{Config, Theme};
use busr_core::judge::Event;
use busr_core::record::{Done, ReanalyzeError};
use busr_core::session::{Command, Session, Settings, Update};
use busr_core::xlsx::Record;
use chrono::{Local, NaiveDateTime, TimeDelta};
use eframe::egui::{
    self, Align, CentralPanel, Color32, CornerRadius, FontData, FontDefinitions, FontFamily,
    FontId, Key, KeyboardShortcut, Layout, MenuBar, Modifiers, Panel, RichText, ScrollArea, Stroke,
    TextStyle, ThemePreference, Ui,
};

use eframe::egui::emath::GuiRounding as _;

use crate::dialogs::{
    self, IntervalDialog, KeyAction, KeyDialog, Outcome, ReanalyzeDialog, RulesDialog,
    ScheduleDialog,
};
use crate::images;
use crate::keys::{self, Keys, Verdict};
use crate::log::Log;
use crate::map::{self, Icons, RouteMap};
use crate::search::{ADD_KEY, SearchAction, SearchDialog};
use crate::theme::{self, System};

/// 굵은 글자. egui의 `strong()`은 색만 바꾼다 (DBR D132)
pub fn bold(text: impl Into<String>) -> RichText {
    RichText::new(text).family(FontFamily::Name("bold".into()))
}

/// 가장 작은 글자 크기: 9pt (96dpi에서 12px, DBR F11)
pub const MIN_TEXT: f32 = 12.0;
/// 본문·단추 글자 크기 (OS 텍스트 크기 100%일 때)
const BODY: f32 = 13.5;

/// 메뉴 항목 (DBR F11 메뉴 재편, DBR D049). 기록 중이면 [기록]의 앞 두 항목은 "기록 중지"·"예약 기록 중지".
/// 노선 고르기는 메뉴가 아니라 지도 왼쪽 노선 목록이다 (DBR D085).
pub const MENU_RECORD: [&str; 4] = [
    "기록 시작",
    "예약 기록 시작",
    "기록 파일 다시 분석…",
    "프로그램 종료",
];
pub const MENU_SETTINGS: [&str; 7] = [
    "인증키 입력",
    "갱신주기 입력",
    "운행 횟수 · 교대 설정 (휴식시간 부족 여부 판정용)",
    "엑셀 출처 표시 시트 추가",
    "실행 시 자동 기록 시작",
    "테마",
    "로그 파일 저장",
];
pub const MENU_THEME: [(&str, Theme); 3] = [
    ("시스템 기본", Theme::System),
    ("라이트모드", Theme::Light),
    ("다크모드", Theme::Dark),
];
pub const MENU_HELP: [&str; 4] = ["단축키", "API 현황 보기", "프로그램 정보 보기", "사용 설명"];
/// [노선 검색]은 펼치지 않고 바로 창을 연다
pub const MENUS: [&str; 4] = ["기록", "노선 검색", "설정", "도움말"];
/// 노선 목록의 종류 색 점 지름 (점)
const DOT: f32 = 10.0;
/// 노선 목록 패널 폭 (DBR D085)
const ROUTES_W: f32 = 140.0;
/// 노선 목록이 비었을 때 (D013)
const NO_ROUTES: &str = "[노선 검색]에서 노선을 고르세요";
/// 접은 노선 목록: 펼치기 단추만
const FOLDED_W: f32 = 36.0;

/// 창 최소 크기 (DBR D088): 노선 목록·지도 몫·기록 표 최소 폭이 들어가고, 1366×768 화면에 들어간다
pub const MIN_WINDOW: [f32; 2] = [1100.0, 680.0];
/// 로그 칸 아래 여백 (DBR D091)
const LOG_BOTTOM: f32 = 8.0;
/// 펼친 로그 패널을 끌어 줄여도 보이는 로그 줄 수 (DBR D097)
const LOG_MIN_LINES: usize = 3;
/// 기록 표가 비켜 줘야 하는 지도 몫 (DBR D088)
const CENTER_MIN: f32 = 600.0;
const RECORDS_MIN: f32 = 360.0;
/// 기록 표 처음 폭
const RECORDS_W: f32 = 500.0;

/// 기록 시작 때 안내 (DBR D044·D088·D090): 막는 것과 못 막는 것, 그래서 하지 말 것
const SLEEP_NOTE: &str = "(주의) 기록 중이거나 예약을 기다리는 동안 자동 절전은 프로그램이 차단하지만, 노트북 덮개를 닫거나 직접 절전모드를 실행하면 그동안 기록되지 않습니다.";

const RECORD_KEY: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::R);
const FOLDER_KEY: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::O);
const HELP_KEY: KeyboardShortcut = KeyboardShortcut::new(Modifiers::NONE, Key::F1);

/// 기록 표 한 행 (원본 【5】: 시각·노선·차량번호·상태)
struct Row {
    time: String,
    route: String,
    car: String,
    status: String,
}

/// 메뉴바 상태 줄 (DBR D083): 기록 중인지, 마지막·다음 갱신, 예약
#[derive(Clone, Copy)]
struct Status {
    recording: bool,
    /// 마지막 갱신, 다음 갱신 예정
    refreshed: Option<(NaiveDateTime, NaiveDateTime)>,
    /// 모든 노선의 조회가 멈췄으면 다시 조회할 시각 (상태 줄, DBR D129)
    resume: Option<NaiveDateTime>,
    start_at: Option<NaiveDateTime>,
    stop_at: Option<NaiveDateTime>,
}

impl Status {
    /// 보일 글과 경고 여부: 다음 갱신 예정에서 60초를 넘기면 경고 (깨어남 판정과 같은 여유, DBR D044)
    fn line(&self, now: NaiveDateTime) -> (String, bool) {
        let day = |t: NaiveDateTime| t.format("%Y-%m-%d %H:%M").to_string();
        let (mut text, warn) = match self.refreshed {
            _ if !self.recording => (
                self.start_at.map_or_else(
                    || "○ 기록 대기".to_owned(),
                    |t| format!("○ 시작 예약 {}", day(t)),
                ),
                false,
            ),
            None => ("● 기록 중 · 첫 갱신 기다리는 중".to_owned(), false),
            Some((at, next)) => {
                let clock = at.format("%H:%M:%S");
                let late = now - next;
                if late > chrono::TimeDelta::seconds(60) {
                    let minutes = (now - at).num_minutes();
                    (
                        format!("● 기록 중 · {minutes}분째 갱신 없음 (마지막 {clock})"),
                        true,
                    )
                } else if let Some(t) = self.resume {
                    (
                        format!(
                            "● 기록 중 · 모든 노선 POS 정지 · {}에 다시 조회",
                            t.format("%H:%M")
                        ),
                        false,
                    )
                } else {
                    let left = (next - now).num_seconds().max(0);
                    (
                        format!("● 기록 중 · 마지막 갱신 {clock} · 다음 {left}초"),
                        false,
                    )
                }
            }
        };
        if let Some(t) = self.stop_at {
            text = format!("{text} · 중지 예약 {}", day(t));
        }
        (text, warn)
    }
}

#[expect(
    clippy::struct_excessive_bools,
    reason = "서로 무관한 화면 상태(노선 준비·로그 접힘·보관소·자동 시작·종료 확인)"
)]
pub struct App {
    ctx: egui::Context,
    config_path: PathBuf,
    config: Config,
    commands: Sender<Command>,
    updates: Receiver<Update>,
    worker: Option<JoinHandle<()>>,
    log: Log,
    log_open: bool,
    /// 노선 ID → 노선 종류 코드 (노선 목록 묶음·색 점, DBR D085)
    route_types: HashMap<String, String>,
    /// 노선 목록 패널이 펼쳐져 있다
    routes_open: bool,
    /// 이름과 운행 대수가 다 들어가는 노선 목록 폭. 그릴 때마다 다시 재어 다음 그림에 쓴다 (DBR D100)
    routes_need: f32,
    /// 노선 준비가 끝났다 (원본 `routes_ready`)
    ready: bool,
    /// 기록 시작을 보내고(또는 예약이 되어) 시작됐다는 답을 기다린다
    starting: bool,
    /// 기록 중인 실시간 파일 (기록 중이 아니면 `None`)
    live: Option<PathBuf>,
    /// 노선 목록에서 고른, 지도에 보이는 노선 이름
    map_route: Option<String>,
    /// 노선 이름 → 지도 자료 (원본 `route_map_panels`)
    maps: HashMap<String, RouteMap>,
    /// 클릭해 고정한 말풍선의 차량 ID
    pinned: Option<String>,
    /// 버스 아이콘 (지도를 처음 그릴 때 만든다)
    icons: Option<Icons>,
    /// 도착 예정 카운트다운의 지난 1초 (원본 1초 타이머, 기록 중에만)
    tick: Instant,
    departs: Vec<Row>,
    arrives: Vec<Row>,
    /// 지금 쓰는 인증키 (OS 보관소에 못 넣었으면 메모리에만, DBR D046)
    keys: Keys,
    /// OS 보관소에 키가 있다 ([삭제]를 보인다)
    stored: bool,
    key_dialog: Option<KeyDialog>,
    /// 시작 때 인증키를 읽는 중 (DBR D120)
    loading_keys: bool,
    /// 보관소 조작 스레드의 결과
    vault: (Sender<Vault>, Receiver<Vault>),
    /// 확인만 있는 안내창 (DBR D046, 원본 경고 팝업)
    notice: Option<String>,
    interval_dialog: Option<IntervalDialog>,
    schedule_dialog: Option<ScheduleDialog>,
    rules_dialog: Option<RulesDialog>,
    reanalyze_dialog: Option<ReanalyzeDialog>,
    search_dialog: Option<SearchDialog>,
    /// 예·아니오 확인 창
    confirm: Option<Confirm>,
    /// 시작·중지 예약 시각 (작업 스레드도 같은 값을 들고 시각이 되면 알린다)
    start_at: Option<NaiveDateTime>,
    stop_at: Option<NaiveDateTime>,
    /// 사용자가 고른 기록 표 폭: 창을 줄였다 키워도 이 폭으로 돌아온다 (DBR D088)
    records_w: f32,
    /// 기록 중 마지막 갱신과 다음 갱신 예정 (상태 줄, DBR D083)
    refreshed: Option<(NaiveDateTime, NaiveDateTime)>,
    /// 모든 노선의 조회가 멈췄으면 다시 조회할 시각 (상태 줄, DBR D129)
    resume: Option<NaiveDateTime>,
    /// 실행 시 자동 기록 시작이 아직 남았다 (첫 노선 준비 때 한 번, DBR 원본 【6-28】)
    autostart: bool,
    /// 기록 중(DBR D044)과 시작 예약 대기 중(D032) OS 절전 방지. 놓으면 풀린다
    awake: Option<keepawake::KeepAwake>,
    /// 종료를 확인했다 (다음 닫기 요청은 그대로 닫는다)
    quitting: bool,
    /// 열린 [도움말] 창
    help: Option<Help>,
    /// 열린 사용 설명 창에서 고른 항목 (DBR D116). 다른 창과 함께 떠 있을 수 있다 (DBR D131)
    manual: Option<usize>,
    /// 공공누리 마크 (프로그램 정보를 처음 열 때 만든다)
    kogl: Option<egui::TextureHandle>,
    /// 라이선스 전문 폴더 (실행 파일 폴더의 licenses)
    licenses: PathBuf,
    /// 노선 목록 체크나 노선 검색으로 더해 정보를 받는 중인 노선 ID
    adding: Vec<String>,
    /// 진단 측정 (`BUSR_DIAG`)
    diag: Option<Diag>,
}

/// 속도 진단 (PRD §5 멈춤 측정, DBR D054): 실행부터 첫 화면·노선목록 준비까지, 한 장 그리는 데 100ms를 넘긴 횟수
pub struct Diag {
    started: Instant,
    shown: bool,
    routes: bool,
    slow: u32,
}

impl Diag {
    pub fn new(started: Instant) -> Self {
        Self {
            started,
            shown: false,
            routes: false,
            slow: 0,
        }
    }

    fn since(&self) -> u128 {
        self.started.elapsed().as_millis()
    }

    /// 매 화면: `cpu`는 직전 화면을 그린 시간(초, eframe `cpu_usage`)
    fn frame(&mut self, cpu: Option<f32>) -> Option<String> {
        if !self.shown {
            self.shown = true;
            return Some(format!("[진단] 첫 화면: 실행부터 {}ms", self.since()));
        }
        let ms = cpu? * 1000.0;
        (ms > 100.0).then(|| {
            self.slow += 1;
            format!("[진단] 화면 한 장 {ms:.0}ms — 100ms 초과 {}회", self.slow)
        })
    }

    /// 첫 노선목록 준비 (DBR 원본 "노선 초기화 완료")
    fn routes_ready(&mut self) -> Option<String> {
        (!self.routes).then(|| {
            self.routes = true;
            format!("[진단] 노선목록 준비: 실행부터 {}ms", self.since())
        })
    }
}

/// [도움말] 창 (원본 【6-47】【6-48】, 단축키는 DBR F11)
enum Help {
    Shortcuts,
    /// 작업 스레드 답을 기다리면 `None`
    Api(Option<([u32; 5], [u32; 5])>),
    Info,
}

/// 예·아니오 확인 창이 묻는 것 (원본 【6-26】【6-31】【6-35】【6-49】)
#[derive(Clone, Copy)]
enum Confirm {
    /// 시작 예약이 있는데 [기록 시작]
    CancelSchedule,
    /// 화면에 이전 기록이 있는데 [기록 시작]
    PreviousRecords,
    /// 중지 예약이 있는데 [기록 중지]
    StopScheduled,
    Stop,
    /// 화면에 이전 기록이 있는데 시작 예약
    ScheduleOver(dialogs::Booking),
    Quit,
}

/// 노선을 바꿀 수 없는 때 (D005): 기록 중, 시작을 보내고 답을 기다리는 중, 예약 시각 2초 전부터
fn routes_locked(
    recording: bool,
    starting: bool,
    start_at: Option<NaiveDateTime>,
    now: NaiveDateTime,
) -> bool {
    recording || starting || start_at.is_some_and(|t| now + TimeDelta::seconds(2) >= t)
}

impl Confirm {
    fn text(&self) -> (&'static str, &'static str) {
        const PREVIOUS: &str = "이전 기록이 있습니다.\n기록을 새로 시작하면 화면의 이전 기록이 지워지고,\n새로운 파일에 기록됩니다.\n(저장된 엑셀 파일은 유지됩니다)";
        match self {
            Self::CancelSchedule => (
                "예약 확인",
                "예약이 설정되어 있습니다.\n지금 바로 기록을 시작하면 예약이 취소됩니다.\n바로 시작하시겠습니까?",
            ),
            Self::PreviousRecords | Self::ScheduleOver(_) => ("이전 기록 있음", PREVIOUS),
            Self::StopScheduled => (
                "중지 확인",
                "중지 예약이 설정되어 있습니다.\n지금 바로 중지하면 예약이 취소됩니다.\n도중에 중지하면 _완료 파일이 바로 생기지 않습니다.\n바로 중지하시겠습니까?",
            ),
            Self::Stop => (
                "중지 확인",
                "정말 기록을 중지하시겠습니까?\n도중에 중지하면 _완료 파일이 바로 생기지 않습니다.\n분석이 필요하면 [기록] → [기록 파일 다시 분석…]을 쓰세요.",
            ),
            Self::Quit => ("종료 확인", "프로그램을 종료하시겠습니까?"),
        }
    }
}

/// 시작 전에만 뜻이 있는 창을 닫는다. 띄워 둔 사이 예약 시각에 기록이 시작된 뒤 답하면
/// 중지 예약을 풀거나 기록 중인 표를 지운다 (DBR D127).
fn close_start_dialogs(confirm: &mut Option<Confirm>, schedule: &mut Option<ScheduleDialog>) {
    confirm.take_if(|c| {
        matches!(
            c,
            Confirm::CancelSchedule | Confirm::PreviousRecords | Confirm::ScheduleOver(_)
        )
    });
    schedule.take_if(|d| d.start());
}

/// OS 보관소 조작 결과
enum Vault {
    /// 시작 때 읽기. 실패하면 키 없이 시작하고 안내한다 (DBR D046)
    Loaded {
        keys: Keys,
        notice: Option<&'static str>,
    },
    Saved {
        keys: Keys,
        limited: bool,
        result: Result<(), &'static str>,
    },
    Deleted(Result<(), &'static str>),
}

impl App {
    fn locked(&self) -> bool {
        let now = Local::now().naive_local();
        routes_locked(self.recording(), self.starting, self.start_at, now)
    }

    fn start(&mut self) {
        self.starting = true;
        self.send(Command::Start);
    }

    fn recording(&self) -> bool {
        self.live.is_some()
    }

    fn has_key(&self) -> bool {
        !self.keys.main.is_empty()
    }

    pub fn new(
        cc: &eframe::CreationContext<'_>,
        dir: PathBuf,
        config_path: PathBuf,
        config: Config,
        fonts: Option<FontDefinitions>,
        diag: Option<Diag>,
    ) -> Self {
        let ctx = cc.egui_ctx.clone();
        let mut log = Log::new(config.log_file.then(|| dir.clone()));
        let autostart = config.autostart;
        let licenses = dir.join("licenses");
        let fonts = fonts.unwrap_or_else(|| {
            log.push(
                Local::now().time(),
                "[경고] 시스템 글꼴을 찾지 못해 기본 글꼴로 표시합니다.",
            );
            // 지도가 쓰는 굵은 글꼴 이름은 기본 글꼴로 둔다
            let mut f = FontDefinitions::default();
            let regular = f.families[&FontFamily::Proportional].clone();
            f.families.insert(FontFamily::Name("bold".into()), regular);
            f
        });
        ctx.set_fonts(fonts);
        let scale = os_text_scale();
        for theme in [egui::Theme::Light, egui::Theme::Dark] {
            ctx.set_visuals_of(theme, arche_visuals(theme));
        }
        ctx.all_styles_mut(arche_sizes);
        ctx.all_styles_mut(|s| text_scale(s, scale));
        ctx.set_theme(theme_preference(config.theme));

        let (tx, updates) = mpsc::channel();
        let repaint = ctx.clone();
        let mut session = Session::new(
            Client::new(BASE_URL, "", "", TIMEOUT),
            Settings {
                dir,
                interval: config.refresh_interval,
                source_sheet: config.source_sheet,
                rules: config.rules.iter().cloned().collect(),
            },
            Box::new(|| Local::now().naive_local()),
            Box::new(move |u| {
                // 창이 닫힌 뒤의 알림은 버린다
                let _ = tx.send(u);
                repaint.request_repaint();
            }),
        );
        let (commands, rx) = mpsc::channel();
        session.update_corps();
        let worker = Some(session.spawn(rx));
        Self {
            ctx,
            config_path,
            config,
            commands,
            updates,
            worker,
            log,
            log_open: true,
            route_types: HashMap::new(),
            routes_open: true,
            routes_need: 0.0,
            ready: false,
            starting: false,
            live: None,
            map_route: None,
            maps: HashMap::new(),
            pinned: None,
            icons: None,
            tick: Instant::now(),
            departs: Vec::new(),
            arrives: Vec::new(),
            stored: false,
            keys: Keys::default(),
            loading_keys: true,
            key_dialog: None,
            vault: mpsc::channel(),
            notice: None,
            interval_dialog: None,
            schedule_dialog: None,
            rules_dialog: None,
            reanalyze_dialog: None,
            search_dialog: None,
            confirm: None,
            start_at: None,
            stop_at: None,
            refreshed: None,
            resume: None,
            records_w: RECORDS_W,
            autostart,
            awake: None,
            quitting: false,
            help: None,
            manual: None,
            kogl: None,
            licenses,
            adding: Vec::new(),
            diag,
        }
    }

    /// 인증키를 창을 띄운 뒤에 읽는다: macOS는 새 판에 키체인 암호를 묻고 답할 때까지 멈춘다 (DBR D120)
    pub fn load_keys(&self) {
        self.in_background(|| {
            let (keys, notice) = keys::load(&keys::Os);
            Vault::Loaded { keys, notice }
        });
    }

    fn load_routes(&mut self) {
        self.ready = false;
        self.note("노선 불러오는 중...");
        self.send(Command::LoadRoutes(self.config.selected.clone()));
        self.send(Command::SetRouteList(self.config.list.clone()));
    }

    fn send(&self, cmd: Command) {
        // 작업 스레드가 끝났으면(창 닫는 중) 보낼 곳이 없다
        let _ = self.commands.send(cmd);
    }

    fn save_config(&self) {
        self.send(Command::SaveConfig(
            self.config_path.clone(),
            Box::new(self.config.clone()),
        ));
    }

    fn note(&mut self, text: &str) {
        self.log.push(Local::now().time(), text);
    }

    /// 노선 준비 끝 (DBR 원본 【6-20】 `_init_route_map_panels`)
    fn routes_ready(&mut self, types: HashMap<String, String>) {
        self.route_types.extend(types);
        let selected = &self.config.selected;
        self.maps
            .retain(|name, _| selected.iter().any(|(_, n)| n == name));
        // 불러오는 동안 검색 창에서 더한 노선은 아직 받는 중이다
        self.ready = self.adding.is_empty();
        if self
            .map_route
            .as_ref()
            .is_none_or(|m| !self.config.selected.iter().any(|(_, n)| n == m))
        {
            self.map_route = self.config.selected.first().map(|(_, n)| n.clone());
        }
        self.auto_start();
        if let Some(line) = self.diag.as_mut().and_then(Diag::routes_ready) {
            self.note(&line);
        }
    }

    /// 출발 표에서 일찍 잡힌 출발 `old`를 `new`로 고치거나(DBR D145), 없으면 그 줄을 지운다(DBR D147).
    fn fix_departure(&mut self, old: &Record, new: Option<Record>) {
        let same = |r: &Row| r.time == old.time && r.route == old.route && r.car == old.car;
        let Some(i) = self.departs.iter().rposition(same) else {
            return;
        };
        let Some(new) = new else {
            self.departs.remove(i);
            return;
        };
        if new.stop != old.stop {
            self.departs[i].status = format!("[{} 출발]", new.stop);
        }
        self.departs[i].time = new.time;
    }

    #[expect(clippy::too_many_lines, reason = "알림 종류마다 한 갈래")]
    fn handle_updates(&mut self) {
        while let Ok(update) = self.updates.try_recv() {
            self.log.update(Local::now().time(), &update);
            if let Update::KeysChecked { main, back } = &update {
                self.keys_checked(main, back.as_ref());
            }
            match update {
                Update::RoutesReady { types, .. } => self.routes_ready(types),
                Update::Judge(Event::RouteLoaded(r)) => {
                    // 더한 노선 (노선 준비 중의 노선 정보는 RoutesReady가 끝을 알린다)
                    if let Some(at) = self.adding.iter().position(|id| *id == r.id) {
                        self.adding.remove(at);
                        self.ready = self.adding.is_empty();
                        self.route_types.insert(r.id.clone(), r.rtype.clone());
                    }
                    self.maps.insert(r.name.clone(), RouteMap::new(*r));
                }
                Update::Judge(Event::Map {
                    route,
                    speeds,
                    buses,
                }) => {
                    if let Some(map) = self.maps.get_mut(&route) {
                        map.update(speeds, buses);
                    }
                }
                Update::Judge(Event::MapCleared { route }) => {
                    if let Some(map) = self.maps.get_mut(&route) {
                        map.clear();
                    }
                }
                Update::Judge(Event::Record { record, status }) => {
                    let row = Row {
                        time: record.time,
                        route: record.route,
                        car: record.car,
                        status,
                    };
                    if record.kind == "운행시작" {
                        self.departs.push(row);
                    } else {
                        self.arrives.push(row);
                    }
                }
                Update::Judge(Event::DepartureFixed { old, new }) => {
                    self.fix_departure(&old, Some(new));
                }
                Update::Judge(Event::DepartureCancelled(record)) => {
                    self.fix_departure(&record, None);
                }
                Update::Started { path, .. } => {
                    self.starting = false;
                    self.live = Some(path);
                    self.refreshed = None;
                    self.tick = Instant::now();
                    self.keep_awake();
                }
                Update::Stopped => {
                    self.live = None;
                    self.stop_at = None;
                    self.refreshed = None;
                    self.awake = None;
                }
                Update::Refreshed { at, next, resume } => {
                    self.refreshed = Some((at, next));
                    self.resume = resume;
                }
                Update::NotReady => {
                    self.starting = false;
                    self.awake = None;
                    self.notice = Some("노선 정보 초기화가 완료되지 않았습니다.".into());
                }
                Update::NoRoutes => {
                    self.starting = false;
                    self.awake = None;
                    self.notice = Some(
                        "선택된 노선이 없습니다. [노선 검색]에서 노선을 고르거나 왼쪽 노선 목록에서 체크하세요.".into(),
                    );
                }
                Update::StartFailed(e) => {
                    self.starting = false;
                    self.awake = None;
                    self.notice = Some(format!("엑셀 파일 생성 실패: {e}"));
                }
                Update::ScheduleReached { start, applied } => {
                    if start {
                        self.start_at = None;
                        // 원본: 예약 시각에 이전 기록을 지우고 시작
                        if applied {
                            self.starting = true;
                            self.clear_records();
                        }
                    } else {
                        self.stop_at = None;
                    }
                }
                Update::ApiStats { today, yesterday } => {
                    if let Some(Help::Api(stats)) = &mut self.help {
                        *stats = Some((today, yesterday));
                    }
                }
                // 영업일이 바뀌면 경로 표시·[파일열기]·[폴더열기]도 새 실시간 파일로 (원본 【6-8】)
                Update::Completed { live, .. } => self.live = Some(live),
                Update::Reanalyzed { src, result } => {
                    self.notice = Some(reanalyzed_text(&src, &result));
                }
                Update::SearchDone { query, result } => {
                    if let Some(dialog) = &mut self.search_dialog {
                        dialog.done(&query, result);
                    }
                }
                Update::RecordFiles(files) => {
                    if let Some(dialog) = &mut self.reanalyze_dialog {
                        dialog.files = Some(files);
                    }
                }
                Update::Judge(_)
                | Update::SaveFailed(_)
                | Update::CompleteFailed(_)
                | Update::Woke { .. }
                | Update::ConfigFailed(_)
                | Update::CorpTableFailed(_)
                | Update::KeysChecked { .. } => {}
            }
        }
    }

    /// 인증키 확인 결과 (원본 `_on_verified`). 통과하면 보관소에 쓰는 스레드를 띄운다.
    fn keys_checked(&mut self, main: &KeyCheck, back: Option<&KeyCheck>) {
        // 창을 닫았으면 버린다 (원본 `if not dlg.isVisible()`)
        let Some(dialog) = self.key_dialog.as_mut().filter(|d| d.checking()) else {
            return;
        };
        match keys::verdict(main, back) {
            Verdict::Refuse(message) => dialog.refuse(message),
            Verdict::Accept { limited } => {
                dialog.saving();
                let keys = dialog.keys();
                self.in_background(move || {
                    let result = keys::save(&keys::Os, &keys);
                    Vault::Saved {
                        keys,
                        limited,
                        result,
                    }
                });
            }
        }
    }

    /// OS 보관소 조작을 화면 스레드 밖에서 (macOS 키체인은 허용 창을 띄울 수 있다)
    fn in_background(&self, job: impl FnOnce() -> Vault + Send + 'static) {
        let tx = self.vault.0.clone();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(job());
            ctx.request_repaint();
        });
    }

    fn handle_vault(&mut self) {
        while let Ok(done) = self.vault.1.try_recv() {
            match done {
                Vault::Loaded { keys, notice } => {
                    self.loading_keys = false;
                    self.stored = !keys.main.is_empty();
                    self.notice = notice.map(str::to_owned);
                    self.use_keys(keys);
                    // 키가 없으면 조회하지 않는다: 노선마다 실패 경고만 쌓인다. 키를 넣으면 그때 조회 (DBR D087)
                    if self.has_key() {
                        self.load_routes();
                    } else {
                        self.note("인증키가 없습니다. [설정] → [인증키 입력]에서 등록하세요.");
                    }
                }
                Vault::Saved {
                    keys,
                    limited,
                    result,
                } => {
                    // 보조 키만 실패해도 메인 키는 보관소에 있으니 [삭제]를 보인다
                    self.stored = result != Err(keys::SAVE_FAILED);
                    self.notice = result.err().map(str::to_owned);
                    let back = if keys.back.is_empty() {
                        "없음"
                    } else {
                        "설정됨"
                    };
                    self.use_keys(keys);
                    self.note(&format!("인증키 등록 완료 (메인: 설정됨, 보조: {back})"));
                    // 새 키로 노선을 다시 조회 (기록 중이 아닐 때만, DBR 원본 【6-18】)
                    if !self.recording() {
                        self.load_routes();
                    }
                    if limited {
                        self.note("[경고] 일부 키가 한도초과 상태입니다 (유효)");
                    }
                }
                Vault::Deleted(result) => {
                    self.stored = result.is_err();
                    self.notice = result.err().map(str::to_owned);
                    self.use_keys(Keys::default());
                    self.note("인증키 삭제 완료");
                }
            }
            self.key_dialog = None;
        }
    }

    fn use_keys(&mut self, keys: Keys) {
        self.send(Command::SetKeys {
            main: keys.main.clone(),
            back: keys.back.clone(),
        });
        self.keys = keys;
    }

    #[expect(clippy::too_many_lines, reason = "창마다 한 갈래")]
    fn dialogs(&mut self, ctx: &egui::Context) {
        if let Some(dialog) = &mut self.key_dialog {
            match dialog.show(ctx) {
                KeyAction::None => {}
                KeyAction::Check => {
                    let Keys { main, back } = dialog.keys();
                    self.send(Command::CheckKeys { main, back });
                }
                KeyAction::Delete => self.in_background(|| Vault::Deleted(keys::delete(&keys::Os))),
                KeyAction::Close => self.key_dialog = None,
            }
        }
        if let Some(dialog) = &mut self.interval_dialog {
            match dialog.show(ctx) {
                Outcome::Open => {}
                Outcome::Ok(v) => {
                    self.interval_dialog = None;
                    self.config.refresh_interval = v;
                    self.send(Command::SetInterval(v));
                    self.save_config();
                    self.note(&format!("갱신주기가 {v}초로 변경되었습니다."));
                }
                Outcome::Close => self.interval_dialog = None,
            }
        }
        // 예약 시각이 되어 기록이 시작되면 닫는다: 기록 중에는 노선을 바꾸지 않는다 (D005)
        if self.locked() {
            self.search_dialog = None;
            close_start_dialogs(&mut self.confirm, &mut self.schedule_dialog);
        }
        if let Some(dialog) = &mut self.schedule_dialog {
            let start = dialog.start();
            match dialog.show(ctx) {
                Outcome::Open => {}
                Outcome::Ok(booking) => {
                    self.schedule_dialog = None;
                    if start && self.has_records() {
                        self.confirm = Some(Confirm::ScheduleOver(booking));
                    } else if start {
                        self.schedule_start(booking);
                    } else {
                        self.schedule_stop(booking.0);
                    }
                }
                Outcome::Close => self.schedule_dialog = None,
            }
        }
        if let Some(dialog) = &mut self.reanalyze_dialog {
            match dialog.show(ctx) {
                Outcome::Open => {}
                Outcome::Ok(path) => {
                    self.reanalyze_dialog = None;
                    self.send(Command::Reanalyze(path));
                }
                Outcome::Close => self.reanalyze_dialog = None,
            }
        }
        if let Some(dialog) = &mut self.search_dialog {
            match dialog.show(ctx, &self.config.list, &mut self.config.favorites) {
                SearchAction::None => {}
                SearchAction::Search(query) => self.send(Command::Search(query)),
                SearchAction::Add(routes) => {
                    self.search_dialog = None;
                    self.add_routes(&routes);
                }
                SearchAction::Favorites => {
                    self.config.favorites_changed = true;
                    self.save_config();
                }
                SearchAction::Close => self.search_dialog = None,
            }
        }
        if let Some(dialog) = &mut self.rules_dialog {
            match dialog.show(ctx) {
                Outcome::Open => {}
                Outcome::Ok(rows) => {
                    self.rules_dialog = None;
                    self.save_rules(rows);
                }
                Outcome::Close => self.rules_dialog = None,
            }
        }
        if let Some(asked) = &self.confirm {
            let (title, text) = asked.text();
            if let Some(yes) = dialogs::confirm(ctx, title, text)
                && let Some(asked) = self.confirm.take()
                && yes
            {
                self.confirmed(asked, ctx);
            }
        }
        self.help_dialog(ctx);
        if let Some(text) = &self.notice {
            let response = dialogs::modal(ctx, "notice").show(ctx, |ui| {
                ui.set_max_width(420.0 * text_k(ui));
                let close = dialogs::title_bar(ui, "알림");
                ui.label(text);
                dialogs::button_row(ui, |ui| ui.add(dialogs::keyed("확인", "Enter")).clicked())
                    || dialogs::enter(ui)
                    || close
            });
            if response.inner || dialogs::cancelled(&response) {
                self.notice = None;
            }
        }
    }

    /// 사용 설명 창의 F1과 Esc. 메뉴와 지도 말풍선보다 먼저 본다: Esc 한 번에 하나만 닫는다 (DBR D131)
    fn manual_keys(&mut self, ui: &Ui) {
        if dialogs::modal_open(ui.ctx()) {
            return;
        }
        if ui.input_mut(|i| i.consume_shortcut(&HELP_KEY)) {
            self.manual.get_or_insert(0);
        }
        if self.manual.is_some()
            && !egui::Popup::is_any_open(ui.ctx())
            && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
        {
            self.manual = None;
        }
    }

    fn help_dialog(&mut self, ctx: &egui::Context) {
        if let Some(section) = &mut self.manual
            && !dialogs::manual(ctx, section)
        {
            self.manual = None;
        }
        let open = match &mut self.help {
            None => return,
            Some(Help::Shortcuts) => {
                let keys = [
                    (ctx.format_shortcut(&HELP_KEY), "사용 설명"),
                    (ctx.format_shortcut(&RECORD_KEY), "기록 시작 / 기록 중지"),
                    (
                        ctx.format_shortcut(&FOLDER_KEY),
                        "기록 중인 파일의 폴더 열기",
                    ),
                    (
                        "Enter".to_owned(),
                        "노선 검색 창: 검색, 표에서는 고른 줄 체크",
                    ),
                    ("↑ ↓".to_owned(), "노선 검색 창: 표에서 줄 옮기기"),
                    (
                        ctx.format_shortcut(&ADD_KEY),
                        "노선 검색 창: 체크한 노선 추가",
                    ),
                ];
                dialogs::shortcuts(ctx, &keys)
            }
            Some(Help::Api(stats)) => dialogs::api_status(ctx, stats.as_ref()),
            Some(Help::Info) => {
                if self.kogl.is_none()
                    && let Ok(png) = eframe::icon_data::from_png_bytes(images::KOGL)
                {
                    let size = [png.width as usize, png.height as usize];
                    let image = egui::ColorImage::from_rgba_unmultiplied(size, &png.rgba);
                    self.kogl = Some(ctx.load_texture("kogl", image, egui::TextureOptions::LINEAR));
                }
                let mut open = true;
                if dialogs::program_info(ctx, self.kogl.as_ref(), &mut open) {
                    self.open_dir(&self.licenses.clone());
                }
                open
            }
        };
        if !open {
            self.help = None;
        }
    }

    /// 폴더를 연다 (원본 `_open_licenses_dir`: 없으면 아무것도 안 함, 여기선 로그 한 줄)
    fn open_dir(&mut self, dir: &Path) {
        if !dir.is_dir() {
            self.note(&format!("[경고] 폴더가 없습니다: {}", dir.display()));
            return;
        }
        let opener = if cfg!(windows) {
            "explorer"
        } else if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        };
        if let Err(e) = Process::new(opener).arg(dir).spawn() {
            self.note(&format!("[경고] 폴더 열기 실패: {e}"));
        }
    }

    /// 확인 창에서 [예]
    fn confirmed(&mut self, asked: Confirm, ctx: &egui::Context) {
        match asked {
            Confirm::CancelSchedule => {
                self.cancel_start();
                self.note("[예약] 예약이 취소되고 기록을 시작합니다.");
                self.start_record();
            }
            Confirm::PreviousRecords => {
                self.clear_records();
                self.start();
            }
            Confirm::StopScheduled => {
                self.note("[예약] 중지 예약이 취소되고 기록을 중지합니다.");
                self.send(Command::Stop);
            }
            Confirm::Stop => {
                self.note("■ 기록을 중지합니다.");
                self.send(Command::Stop);
            }
            Confirm::ScheduleOver(booking) => self.schedule_start(booking),
            Confirm::Quit => {
                self.quitting = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }

    fn has_records(&self) -> bool {
        !self.departs.is_empty() || !self.arrives.is_empty()
    }

    /// 원본 【6-34】
    fn clear_records(&mut self) {
        self.departs.clear();
        self.arrives.clear();
    }

    /// 이전 기록이 있으면 묻고 시작 (원본 【6-31】 ②)
    fn start_record(&mut self) {
        if self.has_records() {
            self.confirm = Some(Confirm::PreviousRecords);
        } else {
            self.start();
        }
    }

    /// 시작 예약 등록 (원본 【6-26】 `ok` 뒤). 중지 시각도 정했으면 함께 (DBR D122)
    fn schedule_start(&mut self, (at, until): dialogs::Booking) {
        self.start_at = Some(at);
        self.send(Command::ScheduleStart(Some(at)));
        self.note(&format!(
            "[예약] 기록 예약 완료 — {} 에 자동으로 기록을 시작합니다.",
            at.format("%Y-%m-%d %H:%M")
        ));
        if let Some(until) = until {
            self.schedule_stop(until);
        } else {
            // 시작하지 못한 지난 예약의 중지 시각이 남아 있으면 푼다
            self.stop_at = None;
            self.send(Command::ScheduleStop(None));
        }
        self.keep_awake();
    }

    /// 중지 예약 등록 (원본 【6-28】 `ok` 뒤)
    fn schedule_stop(&mut self, at: NaiveDateTime) {
        self.stop_at = Some(at);
        self.send(Command::ScheduleStop(Some(at)));
        self.note(&format!(
            "[예약] 중지 예약 완료 — {} 에 자동으로 기록을 중지합니다.",
            at.format("%Y-%m-%d %H:%M")
        ));
    }

    /// 시작 예약과 함께 정한 중지 예약을 푼다
    fn cancel_start(&mut self) {
        self.start_at = None;
        self.stop_at = None;
        self.awake = None;
        self.send(Command::ScheduleStart(None));
        self.send(Command::ScheduleStop(None));
    }

    /// [예약 기록 시작] 메뉴 4가지 (원본 【6-25】)
    fn schedule_menu(&mut self) {
        if self.start_at.is_some() {
            self.cancel_start();
            self.note("[예약] 시작 예약이 취소되었습니다.");
        } else if self.recording() && self.stop_at.take().is_some() {
            self.send(Command::ScheduleStop(None));
            self.note("[예약] 중지 예약이 취소되었습니다.");
        } else {
            let start = !self.recording();
            self.schedule_dialog = Some(ScheduleDialog::new(start, Local::now().naive_local()));
        }
    }

    /// [운행 횟수 · 교대 설정] 저장 (DBR 원본 【6-20-4】)
    fn save_rules(&mut self, rows: Vec<(String, usize, usize)>) {
        let old = self.config.rules.clone();
        let names: Vec<String> = rows.iter().map(|(n, ..)| n.clone()).collect();
        put_rules(&mut self.config.rules, rows);
        let changed = |n: &String| {
            let rule = |rules: &[(String, _)]| rules.iter().find(|(r, _)| r == n).cloned();
            rule(&old) != rule(&self.config.rules)
        };
        let changed: Vec<String> = names.into_iter().filter(changed).collect();
        self.config.rules_changed.extend(changed);
        self.send(Command::SetRules(
            self.config.rules.iter().cloned().collect(),
        ));
        self.save_config();
        self.note("운행 횟수 · 교대 설정을 저장했습니다.");
    }

    /// 실행 시 자동 기록 시작 (DBR 원본 【6-28】): 첫 노선 준비 뒤 한 번, 키가 있을 때만
    fn auto_start(&mut self) {
        if !std::mem::take(&mut self.autostart) || !self.has_key() {
            return;
        }
        if self.config.selected.is_empty() {
            self.note("[경고] [옵션] 자동 기록시작 생략 — 선택된 노선이 없습니다.");
            return;
        }
        self.note("▶ [옵션] 실행 시 자동 기록 시작 — 자동으로 기록을 시작합니다.");
        self.start();
    }

    /// 기록 중과 시작 예약 대기 중 절전 방지 (DBR D044, D032): 화면은 꺼져도 되고 유휴 절전만 막는다.
    /// Windows는 부른 스레드에 걸리므로 화면 스레드에서 걸고 푼다.
    fn keep_awake(&mut self) {
        // 예약 때 건 것을 기록까지 이어 쓴다. 겹쳐 걸면 먼저 것을 놓을 때 둘 다 풀린다
        if self.awake.is_some() {
            return;
        }
        match keepawake::Builder::default()
            .idle(true)
            .reason("버스 운행 기록 중")
            .app_name("BusR")
            .app_reverse_domain("io.github.metapbl.busr")
            .create()
        {
            Ok(awake) => {
                self.awake = Some(awake);
                // 그 순간의 일이 아니라 늘 해당하는 안내라 시각 없이 (DBR D090)
                self.log.push_plain(SLEEP_NOTE);
            }
            Err(e) => self.note(&format!(
                "[경고] 절전 방지를 걸지 못했습니다: {e} — 기록이 끝날 때까지 PC 절전 설정을 \"안 함\"으로 두세요."
            )),
        }
    }

    /// [기록 시작]/[기록 중지] (원본 【6-31】【6-35】)
    fn toggle_record(&mut self) {
        self.confirm = Some(if self.recording() {
            if self.stop_at.is_some() {
                Confirm::StopScheduled
            } else {
                Confirm::Stop
            }
        } else if self.start_at.is_some() {
            Confirm::CancelSchedule
        } else {
            self.start_record();
            return;
        });
    }

    /// 노선 목록 체크 (DBR 원본 【6-20-3】)
    fn check_route(&mut self, id: &str, name: &str, checked: bool) {
        self.config.check_route(id, checked);
        self.save_config();
        if checked {
            self.request_route(id, name);
            self.map_route = Some(name.to_owned());
        } else {
            self.send(Command::RemoveRoute(id.to_owned()));
            if self.map_route.as_deref() == Some(name) {
                self.map_route = self.config.selected.first().map(|(_, n)| n.clone());
            }
            self.note(&format!("노선 제외: [{name}]"));
        }
    }

    /// [✕]: 노선 목록에서 지운다. 다시 검색해 넣을 수 있어 묻지 않는다 (D023)
    fn delete_route(&mut self, id: &str, name: &str) {
        if self.config.selected.iter().any(|(i, _)| i == id) {
            self.check_route(id, name, false);
        }
        self.config.remove_route(id);
        self.save_config();
        self.send(Command::SetRouteList(self.config.list.clone()));
        self.note(&format!("노선 목록에서 삭제: [{name}]"));
    }

    /// 노선 정보를 받아 판정 대상에 넣는다. 다 받을 때까지 기록을 시작할 수 없다
    fn request_route(&mut self, id: &str, name: &str) {
        self.ready = false;
        self.adding.push(id.to_owned());
        self.note(&format!("노선 추가: [{name}] 정보 조회 중..."));
        self.send(Command::AddRoute {
            id: id.to_owned(),
            name: name.to_owned(),
        });
    }

    /// 노선 검색 창에서 고른 노선을 차례대로 목록 끝에 체크된 채 더하고, 첫 노선의 지도를 보인다 (D018·D023)
    fn add_routes(&mut self, routes: &[(String, String)]) {
        self.config.list.extend_from_slice(routes);
        self.config.selected.extend_from_slice(routes);
        self.save_config();
        self.send(Command::SetRouteList(self.config.list.clone()));
        for (id, name) in routes {
            self.request_route(id, name);
        }
        self.map_route = routes.first().map(|(_, name)| name.clone());
    }

    fn menus(&mut self, ui: &mut Ui) {
        MenuBar::new().ui(ui, |ui| {
            ui.menu_button(MENUS[0], |ui| self.record_menu(ui));
            let search = ui
                .add_enabled(!self.locked(), egui::Button::new(MENUS[1]))
                .on_disabled_hover_text("기록 중에는 노선을 바꿀 수 없습니다");
            if search.clicked() {
                self.search_dialog = Some(SearchDialog::default());
            }
            ui.menu_button(MENUS[2], |ui| self.settings_menu(ui));
            ui.menu_button(MENUS[3], |ui| {
                let shortcut = ui.ctx().format_shortcut(&HELP_KEY);
                if ui
                    .add(egui::Button::new(MENU_HELP[3]).shortcut_text(shortcut))
                    .clicked()
                {
                    self.manual.get_or_insert(0);
                }
                if ui.button(MENU_HELP[0]).clicked() {
                    self.help = Some(Help::Shortcuts);
                }
                if ui.button(MENU_HELP[1]).clicked() {
                    self.send(Command::ApiStats);
                    self.help = Some(Help::Api(None));
                }
                if ui.button(MENU_HELP[2]).clicked() {
                    self.help = Some(Help::Info);
                }
            });
            // 원본 메뉴바 오른쪽 정보 줄
            ui.with_layout(Layout::right_to_left(Align::Center), dialogs::corner);
        });
    }

    /// 노선 목록 패널 (DBR D085, D013·D023): 고른 노선을 더한 순서대로(DBR은 종류별 묶음), 체크 = 기록 대상, 체크한 노선 줄 누름 = 그 노선 지도, [✕] = 목록에서 삭제
    fn route_panel(&mut self, ui: &mut Ui) {
        if !self.routes_open {
            Panel::left("routes_folded")
                .resizable(false)
                .exact_size(FOLDED_W * text_k(ui))
                .show(ui, |ui| {
                    // 펼칠 방향과 무엇이 접혀 있는지 (DBR D096)
                    if ui
                        .small_button(RichText::new("▶\n노\n선\n목\n록").small())
                        .on_hover_text("노선 목록 펼치기")
                        .clicked()
                    {
                        self.routes_open = true;
                    }
                });
            return;
        }
        // 기본 폭, 이름과 운행 대수가 안 들어가면 그만큼 넓힌다 (DBR D100)
        let w = (ROUTES_W * text_k(ui)).max(self.routes_need);
        self.routes_need = 0.0;
        Panel::left("routes")
            .resizable(false)
            .exact_size(w)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(bold("노선 목록"));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        // 접힐 방향과 글자 (DBR D096)
                        if ui
                            .small_button(RichText::new("◀ 접기").small())
                            .on_hover_text("노선 목록 접기")
                            .clicked()
                        {
                            self.routes_open = false;
                        }
                    });
                });
                ui.separator();
                if self.config.list.is_empty() {
                    ui.weak(NO_ROUTES);
                    return;
                }
                Panel::bottom("rules")
                    .frame(egui::Frame::NONE.inner_margin(egui::Margin::symmetric(0, 6)))
                    .show(ui, |ui| self.rules_button(ui));
                // 체크 상자와 [✕]만 잠근다: 기록 중에도 지도는 바꿔 본다
                let unlocked = self.ready && !self.locked();
                let list = self.config.list.clone();
                ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                    for (id, name) in &list {
                        self.route_row(ui, id, name, unlocked);
                    }
                });
            });
        if self.routes_need > w {
            ui.ctx().request_repaint();
        }
    }

    /// 노선 한 줄 (DBR D085·D089): 체크한 노선은 속찬 점·굵은 이름, 안 한 노선은 빈 점·흐린 이름,
    /// 지금 지도로 보는 노선은 줄 전체 배경. 체크 상자·점·이름은 줄 가운데에 맞춘다
    fn route_row(&mut self, ui: &mut Ui, id: &str, name: &str, unlocked: bool) {
        let checked = self.config.selected.iter().any(|(i, _)| i == id);
        let on = checked && self.map_route.as_deref() == Some(name);
        let h = ui.spacing().interact_size.y;
        let rect = egui::Rect::from_min_size(ui.cursor().min, egui::vec2(ui.available_width(), h));
        // 줄 전체를 먼저 등록해 체크 상자(나중에 등록)가 제 자리의 클릭을 가져간다
        let row = ui.interact(
            rect,
            ui.scope_id().with(("route_row", id)),
            egui::Sense::click(),
        );
        row.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Button, checked, format!("{name} 지도 보기"))
        });
        let fill = if on {
            ui.visuals().selection.bg_fill
        } else if checked && row.hovered() {
            ui.visuals().widgets.hovered.weak_bg_fill
        } else {
            Color32::TRANSPARENT
        };
        ui.painter().rect_filled(rect, 4.0, fill);
        let text = ui.visuals().text_color();
        let weak = ui.visuals().weak_text_color();
        ui.allocate_ui_with_layout(rect.size(), Layout::left_to_right(Align::Center), |ui| {
            let check = ui.add_enabled_ui(unlocked, |ui| tick(ui, checked, "", false));
            // 화면 읽기: 이름은 옆에 따로 그리므로 여기서 알린다 (DBR D108)
            check.inner.widget_info(|| {
                egui::WidgetInfo::selected(egui::Role::CheckBox, unlocked, checked, name)
            });
            if check.inner.clicked() {
                self.check_route(id, name, !checked);
            }
            let d = DOT * text_k(ui);
            let (dot, _) = ui.allocate_exact_size(egui::vec2(d, d), egui::Sense::hover());
            // 다시 켠 뒤 아직 체크하지 않은 노선은 종류를 모른다: 회색
            let rtype = self.route_types.get(id);
            let color = rtype.map_or(weak, |t| map::route_color(t));
            if checked {
                // 테두리: 노선 색의 대비가 3:1에 못 미쳐도 점이 배경과 갈리게 (DBR D050)
                ui.painter()
                    .circle(dot.center(), d / 2.0, color, Stroke::new(1.0, text));
            } else {
                ui.painter()
                    .circle_stroke(dot.center(), d / 2.0 - 0.75, Stroke::new(1.5, color));
            }
            let label = if checked {
                RichText::new(name).strong().color(text)
            } else {
                RichText::new(name).color(weak)
            };
            // 이름·대수는 좁아도 줄을 바꾸지 않는다: 잰 폭이 패널 폭에 따라 달라지면 안 된다
            let name_right = ui
                .add(egui::Label::new(label).selectable(false).extend())
                .rect
                .right();
            // 줄 오른쪽: 기록 중에는 [✕]를 쓸 수 없으니 그 자리에 운행 대수
            let end = ui
                .with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if !self.recording() {
                        let x = ui
                            .add_enabled(unlocked, egui::Button::new("×").small())
                            .on_hover_text("노선 목록에서 삭제");
                        x.widget_info(|| {
                            let label = format!("{name} 목록에서 삭제");
                            egui::WidgetInfo::labeled(egui::Role::Button, unlocked, label)
                        });
                        if x.clicked() {
                            self.delete_route(id, name);
                        }
                    } else if checked && let Some(m) = self.maps.get(name) {
                        // 고른 줄의 파란 바탕에서는 흐린 글자의 대비가 모자란다
                        let color = if on { text } else { weak };
                        let count = RichText::new(format!("{}대", m.running())).color(color);
                        ui.add(egui::Label::new(count).extend());
                    }
                })
                .response
                .rect;
            let end = if end.is_positive() { end.width() } else { 0.0 };
            // 줄 밖 여백은 양식 값으로 더한다. 그려진 패널에서 재면 픽셀에 맞춘 오차가 되먹여 떨린다 (DBR D129)
            let margin = egui::Frame::side_top_panel(ui.style())
                .total_margin()
                .sum()
                .x;
            let bar = ui.spacing().scroll.allocated_width();
            let line = ui.visuals().widgets.noninteractive.bg_stroke.width.round();
            let content = name_right - rect.left() + ui.spacing().item_spacing.x + end;
            let need = (margin + bar + line + content).ceil();
            self.routes_need = self.routes_need.max(need);
        });
        if !checked {
            row.on_hover_text("체크하면 기록하고 지도를 볼 수 있습니다");
        } else if row.clicked() && !on {
            self.map_route = Some(name.to_owned());
            self.pinned = None;
        }
    }

    /// 체크한 노선이 없을 때 지도 자리: 목록의 노선 카드, 누르면 체크 (DBR D085)
    fn route_cards(&mut self, ui: &mut Ui) {
        ui.add_space(ui.available_height() * 0.12);
        let empty = self.config.list.is_empty();
        ui.vertical_centered(|ui| {
            ui.label(bold("기록할 노선을 고르세요").heading());
            ui.add_space(4.0);
            ui.label(if empty {
                NO_ROUTES
            } else {
                "노선을 누르면 체크되어 기록 대상이 되고 지도가 보입니다."
            });
        });
        ui.add_space(16.0);
        let unlocked = self.ready && !self.locked();
        let list = self.config.list.clone();
        ui.horizontal_wrapped(|ui| {
            for (id, name) in &list {
                let weak = ui.visuals().weak_text_color();
                let rtype = self.route_types.get(id);
                let color = rtype.map_or(weak, |t| map::route_color(t));
                let k = text_k(ui);
                let card = egui::Button::new(RichText::new(name).size(18.0 * k).strong())
                    .min_size(egui::vec2(110.0 * k, 48.0 * k))
                    .stroke(Stroke::new(2.0, color));
                if ui.add_enabled(unlocked, card).clicked() {
                    self.check_route(id, name, true);
                }
            }
        });
    }

    fn record_menu(&mut self, ui: &mut Ui) {
        let can_start = self.ready && self.has_key();
        let toggle = if self.recording() {
            "기록 중지"
        } else {
            MENU_RECORD[0]
        };
        let shortcut = ui.ctx().format_shortcut(&RECORD_KEY);
        if ui
            .add_enabled(
                self.recording() || can_start,
                egui::Button::new(toggle).shortcut_text(shortcut),
            )
            .clicked()
        {
            self.toggle_record();
        }
        let ts = |t: NaiveDateTime| t.format("%Y-%m-%d %H:%M").to_string();
        let schedule = match (self.start_at, self.recording(), self.stop_at) {
            (Some(t), _, Some(u)) => format!("예약 취소 ({} ~ {} 예약됨)", ts(t), ts(u)),
            (Some(t), ..) => format!("예약 취소 ({} 예약됨)", ts(t)),
            (None, true, Some(t)) => format!("예약 중지 취소 ({} 예약됨)", ts(t)),
            (None, true, None) => "예약 기록 중지".to_owned(),
            (None, false, _) => MENU_RECORD[1].to_owned(),
        };
        if ui
            .add_enabled(self.recording() || can_start, egui::Button::new(schedule))
            .clicked()
        {
            self.schedule_menu();
        }
        ui.separator();
        if ui.button(MENU_RECORD[2]).clicked() {
            self.reanalyze_dialog = Some(ReanalyzeDialog::default());
            self.send(Command::RecordFiles);
        }
        ui.separator();
        if ui.button(MENU_RECORD[3]).clicked() {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn open_rules(&mut self) {
        let names: Vec<String> = self.config.list.iter().map(|(_, n)| n.clone()).collect();
        self.rules_dialog = Some(RulesDialog::new(&names, &self.config.rules));
    }

    /// 체크한 노선 중 운행 횟수나 교대를 넣지 않은 노선 수
    fn routes_without_rules(&self) -> usize {
        let has = |name: &str| {
            let mut rules = self.config.rules.iter();
            rules.any(|(n, (trips, shift))| n == name && *trips > 0 && *shift > 0)
        };
        let selected = self.config.selected.iter();
        selected.filter(|(_, name)| !has(name)).count()
    }

    /// 노선 목록 맨 아래: 운행 횟수·교대 창을 여는 단추와 넣지 않은 노선 수 (DBR D133)
    fn rules_button(&mut self, ui: &mut Ui) {
        let button = egui::Button::new("운행 횟수 · 교대");
        let button = button.min_size(egui::vec2(ui.available_width(), 0.0));
        if ui
            .add_enabled(!self.config.list.is_empty(), button)
            .on_hover_text("휴식시간이 부족했는지 판정하는 데 쓰는 값입니다")
            .on_disabled_hover_text("노선 목록에 노선이 있어야 합니다")
            .clicked()
        {
            self.open_rules();
        }
        let missing = self.routes_without_rules();
        if missing > 0 {
            ui.label(RichText::new(format!("미입력 {missing}개")).small().weak())
                .on_hover_text("체크한 노선 중 두 횟수를 넣지 않은 노선입니다. 두 횟수를 모두 넣은 노선만 판정합니다");
        }
    }

    fn settings_menu(&mut self, ui: &mut Ui) {
        if ui
            .add_enabled(!self.loading_keys, egui::Button::new(MENU_SETTINGS[0]))
            .clicked()
        {
            // 기록 중에는 [삭제]를 숨긴다 (기록하던 키를 없애지 않으려고)
            let can_delete = self.stored && !self.recording();
            self.key_dialog = Some(KeyDialog::new(&self.keys, can_delete));
        }
        if ui.button(MENU_SETTINGS[1]).clicked() {
            self.interval_dialog = Some(IntervalDialog::new(self.config.refresh_interval));
        }
        // 목록에 노선이 없으면 정할 노선이 없다: 잠근다 (DBR D090). 체크하지 않은 노선도 정한다 (D023)
        let rules = ui
            .add_enabled(
                !self.config.list.is_empty(),
                egui::Button::new(MENU_SETTINGS[2]),
            )
            .on_disabled_hover_text("왼쪽 노선 목록에 노선이 있어야 합니다");
        if rules.clicked() {
            self.open_rules();
        }
        // 테마는 위 설정들과 같은 묶음 (DBR D075)
        ui.menu_button(MENU_SETTINGS[5], |ui| {
            for (label, theme) in MENU_THEME {
                if tick(ui, self.config.theme == theme, label, true).clicked() {
                    self.config.theme = theme;
                    ui.ctx().set_theme(theme_preference(theme));
                    self.save_config();
                }
            }
        });
        ui.separator();
        if tick(ui, self.config.source_sheet, MENU_SETTINGS[3], false).clicked() {
            self.config.source_sheet = !self.config.source_sheet;
            let on = self.config.source_sheet;
            self.send(Command::SetSourceSheet(on));
            self.save_config();
            let state = if on { "켜짐" } else { "꺼짐" };
            self.note(&format!("⚙ 엑셀 출처 표시 시트 추가: {state}"));
        }
        if tick(ui, self.config.log_file, MENU_SETTINGS[6], false).clicked() {
            self.config.log_file = !self.config.log_file;
            self.save_config();
            if self.config.log_file {
                if let Some(dir) = self.config_path.parent() {
                    self.log.save_to(dir.to_path_buf());
                }
                self.note("⚙ 로그 파일 저장: 켜짐");
            } else {
                self.note("⚙ 로그 파일 저장: 꺼짐");
                self.log.stop_saving();
            }
        }
        // DBR 원본: 인증키가 없으면 켤 수 없다
        let autostart = self.config.autostart && self.has_key();
        let has_key = self.has_key();
        let toggled = ui
            .add_enabled_ui(has_key, |ui| tick(ui, autostart, MENU_SETTINGS[4], false))
            .inner
            .clicked();
        if toggled {
            let autostart = !autostart;
            self.config.autostart = autostart;
            self.save_config();
            let state = if autostart { "켜짐" } else { "꺼짐" };
            self.note(&format!("⚙ 실행 시 자동 기록 시작(다음 실행부터): {state}"));
        }
    }

    fn log_panel(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.label(bold("  로그  "));
            // 메뉴를 열지 않고 시작·중지 (DBR D132)
            let recording = self.recording();
            let toggle = if recording {
                "■ 기록 중지"
            } else {
                "▶ 기록 시작"
            };
            let shortcut = ui.ctx().format_shortcut(&RECORD_KEY);
            if ui
                .add_enabled(
                    recording || (self.ready && self.has_key()),
                    egui::Button::new(toggle).small(),
                )
                .on_hover_text(shortcut)
                .on_disabled_hover_text("인증키를 넣고 노선 정보를 다 불러오면 누를 수 있습니다")
                .clicked()
            {
                self.toggle_record();
            }
            // 상태 줄 (DBR D083·D088): 로그 머리 줄, 경고면 경고색
            let status = Status {
                recording: self.recording(),
                refreshed: self.refreshed,
                resume: self.resume,
                start_at: self.start_at,
                stop_at: self.stop_at,
            };
            let (text, warn) = status.line(Local::now().naive_local());
            ui.add_space(8.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                // 접힐·펼칠 방향과 글자 (DBR D096)
                let fold = if self.log_open {
                    "▼ 접기"
                } else {
                    "▲ 펼치기"
                };
                if ui.small_button(RichText::new(fold).small()).clicked() {
                    self.log_open = !self.log_open;
                }
                let live = self.live.clone();
                if let Some(path) = &live {
                    ui.add_space(8.0);
                    if ui.small_button("폴더열기").clicked() {
                        self.open(path, true);
                    }
                    if ui.small_button("파일열기").clicked() {
                        self.open(path, false);
                    }
                }
                // 남은 자리는 상태 글이 먼저 쓰고, 그다음 파일 이름. 좁으면 줄여 서로 겹치지 않는다
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    let color = if warn {
                        ui.visuals().warn_fg_color
                    } else {
                        ui.visuals().text_color()
                    };
                    ui.add(egui::Label::new(RichText::new(text).color(color)).truncate());
                    if let Some(path) = &live {
                        // 이름만 보이고 전체 경로는 마우스를 올리면 (DBR D132)
                        let name = path.file_name().unwrap_or_default().to_string_lossy();
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.add(egui::Label::new(format!("기록 파일: {name}")).truncate())
                                .on_hover_text(path.display().to_string());
                        });
                    }
                });
            });
        });
        if self.log_open {
            log_lines(ui, &self.log.lines().collect::<Vec<_>>());
        }
    }

    /// [파일열기]·[폴더열기] (원본 【6-4】【6-5】). 폴더는 파일이 선택된 채로 연다.
    fn open(&mut self, path: &Path, folder: bool) {
        let result = if cfg!(windows) {
            let mut p = Process::new("explorer");
            if folder {
                p.arg("/select,");
            }
            p.arg(path).spawn()
        } else if cfg!(target_os = "macos") {
            let mut p = Process::new("open");
            if folder {
                p.arg("-R");
            }
            p.arg(path).spawn()
        } else {
            let target = if folder {
                path.parent().unwrap_or(path)
            } else {
                path
            };
            Process::new("xdg-open").arg(target).spawn()
        };
        if let Err(e) = result {
            let what = if folder { "폴더" } else { "파일" };
            self.note(&format!("[경고] {what} 열기 실패: {e}"));
        }
    }
}

/// 표 한 줄 (DBR D073): 머리글은 바탕색·아래 선, 몸통은 `stripe`면 바탕색. 열 사이에 얇은 선.
/// 칸은 `widths` 폭 그대로(넘는 글자는 잘림) 가운데 맞춤, `widths`보다 많은 칸은 남은 폭에 왼쪽 맞춤
pub fn table_row(
    ui: &mut Ui,
    h: f32,
    widths: &[f32],
    texts: Vec<RichText>,
    header: bool,
    stripe: bool,
) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), h), egui::Sense::hover());
    let painter = ui.painter();
    let line = ui.visuals().widgets.noninteractive.bg_stroke;
    if header || stripe {
        painter.rect_filled(rect, 0.0, ui.visuals().faint_bg_color);
    }
    let color = ui.visuals().text_color();
    let last = texts.len().saturating_sub(1);
    let mut x = rect.left();
    for (i, text) in texts.into_iter().enumerate() {
        let fixed = widths.get(i).copied();
        let w = fixed.unwrap_or(rect.right() - x).max(0.0);
        let cell = egui::Rect::from_min_size(egui::pos2(x, rect.top()), egui::vec2(w, h));
        let galley = egui::WidgetText::from(text).into_galley(
            ui,
            Some(egui::TextWrapMode::Truncate),
            (w - 8.0).max(0.0),
            egui::FontSelection::Default,
        );
        let at = if fixed.is_some() {
            cell.center() - galley.size() / 2.0
        } else {
            egui::pos2(cell.left() + 4.0, cell.center().y - galley.size().y / 2.0)
        };
        painter.galley(at, galley, color);
        x += w;
        if i < last {
            painter.vline(x, rect.y_range(), line);
        }
    }
    if header {
        painter.hline(rect.x_range(), rect.bottom(), line);
    }
    response
}

/// [`tick`]의 상자만 그린다 (줄 전체가 체크 상자인 표에서도 쓴다)
#[expect(clippy::fn_params_excessive_bools, reason = "상자의 네 가지 상태")]
pub fn tick_box(ui: &Ui, icon: egui::Rect, on: bool, round: bool, enabled: bool, hovered: bool) {
    let visuals = ui.visuals();
    let c = theme::derive(
        if visuals.dark_mode {
            &System::DARK
        } else {
            &System::LIGHT
        },
        false,
    );
    let rgb = |c: theme::Rgb| Color32::from_rgb(c.r, c.g, c.b);
    // 잠기면 강조색 대신 회색: 흐리게만 하면 체크했는지 안 보인다 (DBR D132)
    let (fill, mark_color) = if enabled {
        (rgb(c.accent), rgb(c.on_accent))
    } else {
        (rgb(c.muted), visuals.panel_fill)
    };
    let dim = |color: Color32| {
        if enabled {
            color
        } else {
            color.gamma_multiply(0.45)
        }
    };
    let icon = icon.round_to_pixels(ui.pixels_per_point());
    let box_w = icon.width();
    // 잠긴 칸은 egui가 통째로 흐리게 한다: 켜졌는지는 알아봐야 하므로 그대로 그린다
    let mut painter = ui.painter().clone();
    if on {
        painter.set_opacity(1.0);
    }
    let border = if hovered {
        visuals.text_color()
    } else {
        rgb(c.muted)
    };
    match (round, on) {
        (false, false) => {
            painter.rect_stroke(
                icon,
                3.0,
                Stroke::new(1.0, dim(border)),
                egui::StrokeKind::Inside,
            );
        }
        (false, true) => {
            painter.rect_filled(icon, 3.0, fill);
            let at = |x: f32, y: f32| icon.min + egui::vec2(x, y) * box_w;
            let mark = [at(0.22, 0.52), at(0.42, 0.71), at(0.78, 0.3)];
            painter.line(mark.to_vec(), Stroke::new(1.8, mark_color));
        }
        (true, false) => {
            painter.circle_stroke(
                icon.center(),
                box_w / 2.0 - 0.5,
                Stroke::new(1.0, dim(border)),
            );
        }
        (true, true) => {
            painter.circle_filled(icon.center(), box_w / 2.0, fill);
            painter.circle_filled(icon.center(), box_w / 5.0, mark_color);
        }
    }
}

/// Windows 11식 체크 상자(`round`면 라디오 단추): 꺼지면 흐린 테두리, 켜지면 강조색 채움에 흰 표시 (DBR D075).
/// egui 메뉴는 상자 테두리를 지워 꺼진 상자가 안 보이므로 직접 그린다. 누르면 `clicked()`
pub fn tick(ui: &mut Ui, on: bool, text: &str, round: bool) -> egui::Response {
    let box_w = ui.spacing().icon_width;
    let gap = ui.spacing().icon_spacing;
    let galley = egui::WidgetText::from(text).into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        TextStyle::Button,
    );
    let h = galley.size().y.max(ui.spacing().interact_size.y);
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(box_w + gap + galley.size().x, h),
        egui::Sense::click(),
    );
    let role = if round {
        egui::Role::RadioButton
    } else {
        egui::Role::CheckBox
    };
    response.widget_info(|| egui::WidgetInfo::selected(role, ui.is_enabled(), on, text));
    let icon = egui::Rect::from_center_size(
        egui::pos2(rect.left() + box_w / 2.0, rect.center().y),
        egui::Vec2::splat(box_w),
    );
    tick_box(ui, icon, on, round, ui.is_enabled(), response.hovered());
    let visuals = ui.visuals();
    let painter = ui.painter();
    let text_color = if ui.is_enabled() {
        visuals.text_color()
    } else {
        visuals.weak_text_color()
    };
    let at = egui::pos2(
        rect.left() + box_w + gap,
        rect.center().y - galley.size().y / 2.0,
    );
    painter.galley(at, galley, text_color);
    response
}

/// 기록 표: 굵은 제목, 머리글 줄, 줄무늬 행. 글자는 가장 작은 크기 (DBR D073)
/// 기록 표 폭: 고른 폭, 단 지도 몫을 남기고 최소 폭은 지킨다 (DBR D088)
fn records_width(wanted: f32, available: f32) -> f32 {
    wanted.min(available - CENTER_MIN).max(RECORDS_MIN)
}

/// 로그 `n`줄의 높이 (줄 사이 간격 포함)
fn log_rows_height(ui: &Ui, n: usize) -> f32 {
    #[expect(clippy::cast_precision_loss, reason = "줄 수는 한 자리")]
    let n = n as f32;
    (ui.text_style_height(&TextStyle::Small) + ui.spacing().item_spacing.y) * n
}

/// 펼친 로그 패널의 최소 높이: 머리 줄 + 로그 [`LOG_MIN_LINES`]줄 + 아래 여백 + 테두리 (DBR D097)
fn log_min_height(ui: &Ui) -> f32 {
    let margin = egui::Frame::side_top_panel(ui.style())
        .total_margin()
        .sum()
        .y;
    ui.spacing().interact_size.y
        + ui.spacing().item_spacing.y
        + log_rows_height(ui, LOG_MIN_LINES)
        + LOG_BOTTOM
        + margin
}

/// 로그 패널의 최대 높이: 남은 높이에서 지도 몫 최소 높이를 뺀 만큼 (DBR D098)
fn log_max_height(ui: &Ui) -> f32 {
    let margin = egui::Frame::central_panel(ui.style())
        .total_margin()
        .sum()
        .y;
    ui.available_height() - margin - map::min_height(ui)
}

/// 경고·오류 줄의 색
fn log_color(line: &str, visuals: &egui::Visuals) -> Option<Color32> {
    if line.contains("[오류]") {
        Some(visuals.error_fg_color)
    } else if line.contains("[경고]") {
        Some(visuals.warn_fg_color)
    } else {
        None
    }
}

/// 로그 줄. 다른 화면과 같은 글꼴, 마지막 줄이 창 아래 가장자리에 붙지 않게 아래 여백 (DBR D091).
fn log_lines(ui: &mut Ui, lines: &[&str]) {
    let row = ui.text_style_height(&TextStyle::Small);
    // 온전한 줄만 들어가는 높이: 맨 아래에 맞추면 남는 높이만큼 첫 줄이 잘려 보인다
    let gap = ui.spacing().item_spacing.y;
    let height = ui.available_height() - LOG_BOTTOM;
    let height = ((height + gap) / (row + gap)).floor() * (row + gap) - gap;
    ScrollArea::vertical()
        .auto_shrink(false)
        .min_scrolled_height(log_rows_height(ui, LOG_MIN_LINES))
        .max_height(height)
        .stick_to_bottom(true)
        .show_rows(ui, row, lines.len(), |ui, range| {
            for line in &lines[range] {
                let text = RichText::new(*line).small();
                ui.label(match log_color(line, ui.visuals()) {
                    Some(color) => text.color(color),
                    None => text,
                });
            }
        });
    // 여백까지 내용으로 잡는다: 내용이 패널보다 작으면 egui가 줄어든 높이를 저장해
    // 끌어 놓은 높이가 스크롤 최소 높이까지 되돌아간다
    ui.expand_to_include_rect(ui.max_rect());
}

/// 기록 표 패널 (DBR D088). egui는 지난 화면의 폭을 기억해 창을 줄였다 키우면 작은 폭에 머문다:
/// 고른 폭(`wanted`)을 따로 두고 매번 그 폭으로 되돌린다. 사용자가 끌어 바꾸면 그 폭이 고른 폭. 보인 폭을 돌려준다
fn records_panel(ui: &mut Ui, wanted: &mut f32, add: impl FnOnce(&mut Ui)) -> f32 {
    let width = records_width(*wanted, ui.available_width());
    // 구분선은 지도 몫과 기록 표의 최소 폭 사이에서만 끌린다
    let max = records_width(f32::INFINITY, ui.available_width());
    // egui `Panel`이 폭을 기억하는 자리 (부모 범위 ID + 패널 이름)
    let id = ui.scope_id().with_salt(egui::IdSalt::new("records"));
    let outer_rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 0.0));
    ui.data_mut(|d| d.insert_persisted(id, egui::PanelState { outer_rect }));
    let shown = Panel::right("records")
        .resizable(true)
        .size_range(RECORDS_MIN..=max)
        .show(ui, add)
        .response
        .rect
        .width();
    if (shown - width).abs() > 0.5 {
        *wanted = shown;
    }
    shown
}

/// 시작 때 인증키를 읽는 동안 지도 자리 (DBR D120)
fn loading_keys_card(ui: &mut Ui) {
    ui.add_space(ui.available_height() * 0.25);
    ui.vertical_centered(|ui| {
        ui.label(bold("인증키를 불러오는 중입니다").heading());
        if cfg!(target_os = "macos") {
            ui.add_space(6.0);
            ui.label("암호를 묻는 창이 뜨면 Mac 로그인 암호를 넣고 [항상 허용]을 누르세요.");
            ui.label("새 판을 설치한 뒤 처음 켤 때 저장해 둔 인증키를 쓰려고 묻습니다.");
        }
    });
}

/// 인증키가 없을 때 지도 자리 (DBR D087). [인증키 입력]을 누르면 true
fn no_key_card(ui: &mut Ui) -> bool {
    ui.add_space(ui.available_height() * 0.25);
    ui.vertical_centered(|ui| {
        ui.label(bold("인증키를 등록하세요").heading());
        ui.add_space(6.0);
        ui.label(
            "서울시 버스 API 인증키(공공데이터포털)가 있어야 노선을 불러오고 기록할 수 있습니다.",
        );
        ui.label("등록하면 고른 노선의 정보를 바로 불러옵니다.");
        ui.add_space(12.0);
        ui.button("인증키 입력").clicked()
    })
    .inner
}

fn record_table(ui: &mut Ui, id: &str, title: &str, rows: &[Row]) {
    ui.label(bold(title));
    ui.scope(|ui| {
        ui.style_mut().override_text_style = Some(TextStyle::Small);
        ui.spacing_mut().item_spacing.y = 0.0;
        let row_h = ui.text_style_height(&TextStyle::Small) + 6.0;
        let k = text_k(ui);
        let widths = [58.0 * k, 68.0 * k, 86.0 * k];
        let head = ["시각", "노선", "차량번호", "상태"].map(bold);
        table_row(ui, row_h, &widths, head.to_vec(), true, false);
        if rows.is_empty() {
            ui.add_space(8.0);
            ui.weak("기록을 시작하면 여기에 쌓입니다.");
            // 차 있을 때처럼 제 몫(위 표는 절반)을 차지한다
            ui.allocate_space(ui.available_size());
            return;
        }
        ScrollArea::vertical()
            .id_salt(id)
            .auto_shrink(false)
            .stick_to_bottom(true)
            .show_rows(ui, row_h, rows.len(), |ui, range| {
                for i in range {
                    let r = &rows[i];
                    // 시각만 보이고 날짜와 잘린 글은 마우스를 올리면 보인다 (DBR D132)
                    let time = r.time.rsplit(' ').next().unwrap_or_default();
                    let texts = [time, &r.route, &r.car, &r.status].map(RichText::new);
                    table_row(ui, row_h, &widths, texts.to_vec(), false, i % 2 == 1)
                        .on_hover_text(format!("{} {} {}\n{}", r.time, r.route, r.car, r.status));
                }
            });
    });
}

impl eframe::App for App {
    /// 그리지 않는 일. 창을 최소화하면 `ui`는 멈추고 이것만 불린다: 로그 시각과 절전 방지가 늦지 않게 (DBR D123)
    fn logic(&mut self, _ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.log.check_file(Local::now().time());
        self.handle_updates();
        self.handle_vault();
    }

    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        if let Some(line) = self
            .diag
            .as_mut()
            .and_then(|d| d.frame(frame.info().cpu_usage))
        {
            self.note(&line);
        }
        // 창 닫기는 묻고 닫는다 (원본 【6-49】)
        if ui.input(|i| i.viewport().close_requested()) && !self.quitting {
            ui.ctx()
                .send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.confirm = Some(Confirm::Quit);
        }
        if ui.input_mut(|i| i.consume_shortcut(&RECORD_KEY))
            && (self.recording() || (self.ready && self.has_key()))
        {
            self.toggle_record();
        }
        self.manual_keys(ui);
        if ui.input_mut(|i| i.consume_shortcut(&FOLDER_KEY))
            && let Some(path) = self.live.clone()
        {
            self.open(&path, true);
        }
        // 메뉴바는 한 단계 올린 바탕으로 본문과 가른다 (DBR D073)
        let menu_frame = egui::Frame::side_top_panel(ui.style()).fill(ui.visuals().faint_bg_color);
        Panel::top("menu")
            .frame(menu_frame)
            .show(ui, |ui| self.menus(ui));
        let log = Panel::bottom(if self.log_open { "log" } else { "log_folded" })
            .resizable(self.log_open)
            .default_size(154.0)
            .min_size(if self.log_open {
                log_min_height(ui)
            } else {
                0.0
            })
            .max_size(log_max_height(ui));
        log.show(ui, |ui| self.log_panel(ui));
        if self.has_key() {
            self.route_panel(ui);
        }
        let (departs, arrives) = (&self.departs, &self.arrives);
        records_panel(ui, &mut self.records_w, |ui| {
            let half = (ui.available_height() / 2.0).max(60.0);
            ui.allocate_ui(egui::vec2(ui.available_width(), half), |ui| {
                record_table(ui, "departs", "운행 출발 시각 기록", departs);
            });
            record_table(ui, "arrives", "운행 종료 시각 기록", arrives);
        });
        // 원본 【4-16】: 기록 중 1초마다 남은 시간을 줄인다 (중지하면 멈춤)
        if self.recording() {
            while self.tick.elapsed() >= Duration::from_secs(1) {
                self.tick += Duration::from_secs(1);
                self.maps.values_mut().for_each(RouteMap::tick);
            }
            ui.ctx()
                .request_repaint_after(Duration::from_secs(1).saturating_sub(self.tick.elapsed()));
        }
        CentralPanel::default().show(ui, |ui| {
            if self.loading_keys {
                loading_keys_card(ui);
                return;
            }
            if !self.has_key() {
                if no_key_card(ui) {
                    self.key_dialog = Some(KeyDialog::new(&self.keys, false));
                }
                return;
            }
            if self.config.selected.is_empty() {
                self.route_cards(ui);
                return;
            }
            // 머리 줄: 노선 제목 한 줄 (DBR D085)
            ui.horizontal(|ui| {
                let shown = self.map_route.as_ref().and_then(|n| self.maps.get(n));
                if let Some(route) = shown {
                    map::header(ui, route);
                }
            });
            ui.separator();
            let Some(name) = &self.map_route else {
                return;
            };
            if let Some(route) = self.maps.get(name) {
                let icons = self.icons.get_or_insert_with(|| Icons::load(ui.ctx()));
                map::show(ui, route, icons, &mut self.pinned);
            } else {
                ui.add_space(100.0);
                ui.weak("노선 데이터 로딩 중...");
            }
        });
        let ctx = self.ctx.clone();
        self.dialogs(&ctx);
        focus_ring(&ctx);
    }

    fn persist_egui_memory(&self) -> bool {
        false
    }

    /// 원본 【6-49】: 마지막 저장, 분석이 끝나기를 기다린다.
    fn on_exit(&mut self) {
        self.send(Command::Quit);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
        // 끝낼 때의 저장 결과까지 로그 파일에 남긴다
        while let Ok(update) = self.updates.try_recv() {
            self.log.update(Local::now().time(), &update);
        }
        self.log.stop_saving();
    }
}

/// 다시 분석 결과 알림 (DBR D108)
fn reanalyzed_text(src: &Path, result: &Result<Done, ReanalyzeError>) -> String {
    let name = |p: &Path| p.file_name().unwrap_or_default().display().to_string();
    match result {
        Ok(done) => {
            let count = done.analysis.as_ref().ok().copied().flatten();
            let judged = if count.is_some() {
                crate::log::illegal_text(count)
            } else {
                // 불법이 없다는 뜻이 아님을 알린다 (D021)
                "불법 판정 없음: 운행 횟수와 교대를 모두 넣은 노선만 판정합니다.".to_owned()
            };
            format!(
                "다시 분석한 파일을 만들었습니다.\n{}\n{}",
                name(&done.path),
                judged.trim()
            )
        }
        Err(e) => format!("다시 분석하지 못했습니다.\n{}: {e}", name(src)),
    }
}

/// 창에서 정한 (노선, 운행 횟수, 교대)를 규칙에 넣는다. 횟수 0이면 지운다. 창에 없던 노선의 값은 남는다 (D023)
fn put_rules(rules: &mut Vec<(String, (usize, usize))>, rows: Vec<(String, usize, usize)>) {
    for (name, trips, shift) in rows {
        let at = rules.iter().position(|(n, _)| *n == name);
        match (at, trips) {
            (Some(i), 0) => {
                rules.remove(i);
            }
            (Some(i), _) => rules[i].1 = (trips, shift),
            (None, 0) => {}
            (None, _) => rules.push((name, (trips, shift))),
        }
    }
}

/// 키보드 초점이 있는 것에 강조색 테두리를 두른다. egui 기본은 바탕만 조금 바뀌어 안 보인다 (DBR D108)
fn focus_ring(ctx: &egui::Context) {
    let Some(r) = ctx
        .memory(egui::Memory::focused)
        .and_then(|id| ctx.read_response(id))
    else {
        return;
    };
    // 스크롤로 가려진 부분은 빼고
    if !r.interact_rect.is_positive() {
        return;
    }
    let dark = ctx.global_style().visuals.dark_mode;
    let c = theme::derive(if dark { &System::DARK } else { &System::LIGHT }, false).accent;
    ctx.layer_painter(r.layer_id).rect_stroke(
        r.interact_rect.expand(1.0),
        4.0,
        Stroke::new(2.0, Color32::from_rgb(c.r, c.g, c.b)),
        egui::StrokeKind::Outside,
    );
}

/// Arche 라이트·다크 색 (DBR D020: 고대비는 따르지 않음, 강조색은 Windows 기본 파랑)
fn arche_visuals(theme: egui::Theme) -> egui::Visuals {
    let dark = theme == egui::Theme::Dark;
    let c = theme::derive(if dark { &System::DARK } else { &System::LIGHT }, false);
    let rgb = |c: theme::Rgb| Color32::from_rgb(c.r, c.g, c.b);
    let line = |c: theme::Rgb| Stroke::new(1.0, rgb(c));
    let mut v = theme.default_visuals();
    v.panel_fill = rgb(c.surface);
    v.window_fill = rgb(c.surface);
    v.window_stroke = line(c.line2);
    v.extreme_bg_color = rgb(c.base);
    v.text_edit_bg_color = Some(rgb(c.base));
    v.faint_bg_color = rgb(c.raised);
    v.weak_text_color = Some(rgb(c.muted));
    v.hyperlink_color = rgb(c.ext);
    v.warn_fg_color = rgb(c.warn);
    v.error_fg_color = rgb(c.danger);
    v.selection.bg_fill = rgb(c.sel);
    v.selection.stroke = line(c.on_sel);
    let w = &mut v.widgets;
    w.noninteractive.bg_fill = rgb(c.surface);
    w.noninteractive.weak_bg_fill = rgb(c.surface);
    w.noninteractive.bg_stroke = line(c.line2);
    w.noninteractive.fg_stroke = line(c.text);
    // 버튼 바탕 surface·테두리 muted, 올리면 raised, 누르면 line
    for (state, fill) in [
        (&mut w.inactive, c.surface),
        (&mut w.hovered, c.raised),
        (&mut w.active, c.line),
        (&mut w.open, c.raised),
    ] {
        state.weak_bg_fill = rgb(fill);
        state.bg_fill = rgb(fill);
        state.bg_stroke = line(c.muted);
        state.fg_stroke = line(c.text);
        state.corner_radius = CornerRadius::same(dip(theme::INPUT_RADIUS));
    }
    v
}

/// Arche 크기 (버튼 안쪽 여백)
fn arche_sizes(style: &mut egui::Style) {
    let (x, y) = (dip(theme::INPUT_PADDING_X), dip(theme::INPUT_PADDING_Y));
    style.spacing.button_padding = egui::vec2(x.into(), y.into());
    // 스크롤 영역 위아래 흐림(그라데이션)을 쓰지 않는다 (DBR D073)
    style.spacing.scroll.fade.strength = 0.0;
}

/// theme.rs 크기 상수(작은 양수)를 egui 값으로
fn dip(n: i32) -> u8 {
    u8::try_from(n).unwrap_or(0)
}

fn theme_preference(theme: Theme) -> ThemePreference {
    match theme {
        Theme::System => ThemePreference::System,
        Theme::Light => ThemePreference::Light,
        Theme::Dark => ThemePreference::Dark,
    }
}

/// 글자 크기: 모두 [`MIN_TEXT`] 이상 (DBR F11 "9pt 이상")
/// 글자 크기, `scale`은 OS 텍스트 크기 배율 (DBR D018·D090). 지도 글자는 원 크기를 따르므로 여기 없다
fn text_styles(scale: f32) -> BTreeMap<TextStyle, FontId> {
    [
        (TextStyle::Small, FontId::proportional(MIN_TEXT * scale)),
        (TextStyle::Body, FontId::proportional(BODY * scale)),
        (TextStyle::Button, FontId::proportional(BODY * scale)),
        (TextStyle::Heading, FontId::proportional(18.0 * scale)),
        (TextStyle::Monospace, FontId::monospace(MIN_TEXT * scale)),
    ]
    .into()
}

/// 글자 크기와 함께 체크 상자·줄 높이도 키운다 (DBR D090)
fn text_scale(style: &mut egui::Style, scale: f32) {
    style.text_styles = text_styles(scale);
    style.spacing.icon_width *= scale;
    style.spacing.icon_width_inner *= scale;
    style.spacing.interact_size.y *= scale;
}

/// 지금 글자 배율: 글자에 맞춰 정한 폭(노선 목록·기록 표·입력 칸)에 곱한다 (DBR D090)
pub fn text_k(ui: &Ui) -> f32 {
    TextStyle::Body.resolve(ui.style()).size / BODY
}

/// Windows 접근성 텍스트 크기(100~225%)를 배율로. 다른 OS·읽기 실패는 1 (DBR D018·D090).
/// 실행할 때 한 번 읽는다: 실행 중에 바꾸면 다시 켜야 반영된다
fn os_text_scale() -> f32 {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        // 콘솔 창을 띄우지 않는다
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let out = std::process::Command::new("reg")
            .args([
                "query",
                r"HKCU\Software\Microsoft\Accessibility",
                "/v",
                "TextScaleFactor",
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
        if let Ok(out) = out
            && let Some(k) = parse_text_scale(&String::from_utf8_lossy(&out.stdout))
        {
            return k;
        }
    }
    1.0
}

/// `reg query` 출력의 `TextScaleFactor    REG_DWORD    0x96` 줄에서 배율 (1~2.25)
#[cfg(any(windows, test))]
fn parse_text_scale(out: &str) -> Option<f32> {
    let line = out.lines().find(|l| l.contains("TextScaleFactor"))?;
    let hex = line.split_whitespace().last()?.strip_prefix("0x")?;
    let percent = u16::from_str_radix(hex, 16).ok()?;
    Some((f32::from(percent) / 100.0).clamp(1.0, 2.25))
}

/// OS UI 글꼴 파일 후보 (DBR D058): (라틴, 한글). 앞의 것부터 쓴다.
/// 글꼴 파일과 그 안의 글꼴 번호 (.ttc)
type Candidates = Vec<(PathBuf, u32)>;

fn font_candidates() -> (Candidates, Candidates) {
    if cfg!(windows) {
        let fonts =
            PathBuf::from(std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into()))
                .join("Fonts");
        (
            vec![
                (fonts.join("SegUIVar.ttf"), 0),
                (fonts.join("segoeui.ttf"), 0),
            ],
            vec![(fonts.join("malgun.ttf"), 0)],
        )
    } else if cfg!(target_os = "macos") {
        // shortcut: macOS 경로는 기억에 기댄 값, 계획 3에서 사용자 Mac으로 확인
        (
            vec![("/System/Library/Fonts/SFNS.ttf".into(), 0)],
            vec![("/System/Library/Fonts/AppleSDGothicNeo.ttc".into(), 0)],
        )
    } else {
        (
            Vec::new(),
            [
                "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
                "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
                "/usr/share/fonts/google-noto-cjk/NotoSansCJK-Regular.ttc",
            ]
            .iter()
            .map(|p| (PathBuf::from(p), 0))
            .collect(),
        )
    }
}

/// OS 글꼴을 읽어 라틴 글꼴 뒤에 한글 글꼴을 잇는다 (DBR D058). 한글 글꼴을 못 찾으면 `None`(egui 기본 글꼴).
/// 창을 띄우기 전에 부른다.
pub fn load_fonts() -> Option<FontDefinitions> {
    let read = |list: Candidates| {
        list.into_iter().find_map(|(path, index)| {
            let bytes = std::fs::read(path).ok()?;
            Some(FontData {
                index,
                ..FontData::from_owned(bytes)
            })
        })
    };
    let (latin, hangul) = font_candidates();
    let hangul = read(hangul)?;
    let mut fonts = FontDefinitions::default();
    let mut add = |name: &str, data: FontData, mono_too: bool| {
        fonts.font_data.insert(name.to_owned(), Arc::new(data));
        let prop = fonts.families.entry(FontFamily::Proportional).or_default();
        prop.insert(usize::from(name == "hangul"), name.to_owned());
        if mono_too {
            // 고정폭 글꼴에는 한글이 없어 뒤에 잇는다
            let mono = fonts.families.entry(FontFamily::Monospace).or_default();
            mono.insert(1, name.to_owned());
        }
    };
    if let Some(latin) = read(latin) {
        add("latin", latin, false);
    }
    add("hangul", hangul, true);
    // 굵은 글꼴 (지도 글자, 원본 QFont.Bold). 없으면 보통 글꼴로 대신한다
    let (latin_bold, hangul_bold) = bold_candidates();
    let mut family = Vec::new();
    for (name, list) in [("latin_bold", latin_bold), ("hangul_bold", hangul_bold)] {
        if let Some(data) = read(list) {
            fonts.font_data.insert(name.to_owned(), Arc::new(data));
            family.push(name.to_owned());
        }
    }
    if !family.iter().any(|n| n == "hangul_bold") {
        family.clone_from(&fonts.families[&FontFamily::Proportional]);
    }
    fonts
        .families
        .insert(FontFamily::Name("bold".into()), family);
    Some(fonts)
}

/// 굵은 글꼴 파일 후보: (라틴, 한글)
fn bold_candidates() -> (Candidates, Candidates) {
    if cfg!(windows) {
        let fonts =
            PathBuf::from(std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into()))
                .join("Fonts");
        (
            vec![(fonts.join("segoeuib.ttf"), 0)],
            vec![(fonts.join("malgunbd.ttf"), 0)],
        )
    } else {
        // shortcut: macOS·리눅스 굵은 글꼴은 보통 글꼴로 대신, 계획 3에서 Mac으로 확인
        (Vec::new(), Vec::new())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 메뉴가 아니라 지도 위 탭으로 옮긴 것
    const ROUTE_PANEL: &str = "지도 왼쪽 노선 목록";

    /// 파이썬 v1.24와 DBR v1.60의 메뉴 항목 → 새 메뉴 (F7: 쓸 수 있던 것은 새 메뉴에서 찾을 수 있다)
    const OLD_TO_NEW: [(&str, &str, &str); 15] = [
        ("[노선 검색] 노선 검색 열기", "노선 검색", ""),
        (
            "[운행 횟수 · 교대 설정]",
            "설정",
            "운행 횟수 · 교대 설정 (휴식시간 부족 여부 판정용)",
        ),
        ("[메뉴] 인증키 입력", "설정", "인증키 입력"),
        ("[메뉴] 갱신주기 입력", "설정", "갱신주기 입력"),
        ("[메뉴] 기록 시작", "기록", "기록 시작"),
        ("[메뉴] 예약 기록 시작", "기록", "예약 기록 시작"),
        ("[메뉴] 프로그램 종료", "기록", "프로그램 종료"),
        (
            "[옵션] 엑셀 출처 표시 시트 추가",
            "설정",
            "엑셀 출처 표시 시트 추가",
        ),
        (
            "[옵션] 실행 즉시 자동 기록시작",
            "설정",
            "실행 시 자동 기록 시작",
        ),
        ("[노선목록]", ROUTE_PANEL, ""),
        ("[노선도 선택]", ROUTE_PANEL, ""),
        ("[테마] 라이트모드", "설정", "라이트모드"),
        ("[테마] 다크모드", "설정", "다크모드"),
        ("[API 현황] API 현황 보기", "도움말", "API 현황 보기"),
        (
            "[프로그램 정보] 프로그램 정보 보기",
            "도움말",
            "프로그램 정보 보기",
        ),
    ];

    #[test]
    fn app_counts_checked_routes_without_rules() {
        let cc = eframe::CreationContext::_new_kittest(egui::Context::default());
        let dir = std::env::temp_dir();
        let config = Config {
            log_file: false,
            selected: ["143", "162", "1114"]
                .map(|n| (n.into(), n.into()))
                .to_vec(),
            // 체크하지 않은 노선의 값은 세지 않고, 하나라도 0이면 넣지 않은 것과 같다
            rules: vec![
                ("143".into(), (4, 2)),
                ("162".into(), (6, 0)),
                ("1113".into(), (14, 7)),
            ],
            ..Config::default()
        };
        let app = App::new(&cc, dir.clone(), dir.join("없음.ini"), config, None, None);
        assert_eq!(app.routes_without_rules(), 2);
    }

    #[test]
    fn app_log_colors_warnings_and_errors() {
        let v = egui::Visuals::light();
        assert_eq!(log_color("[21:18:07] ★ 143 70사1007", &v), None);
        assert_eq!(
            log_color("[21:18:07] [경고] 143 응답 오류", &v),
            Some(v.warn_fg_color)
        );
        assert_eq!(
            log_color("[21:18:07] [오류] 저장 실패", &v),
            Some(v.error_fg_color)
        );
    }

    #[test]
    fn app_menus_cover_original() {
        let themes: Vec<&str> = MENU_THEME.iter().map(|(l, _)| *l).collect();
        for (old, menu, item) in OLD_TO_NEW {
            assert!(
                MENUS.contains(&menu) || menu == ROUTE_PANEL,
                "{old}: [{menu}] 없음"
            );
            let items: Vec<&str> = match menu {
                "기록" => MENU_RECORD.to_vec(),
                "설정" => [&MENU_SETTINGS[..], &themes].concat(),
                "도움말" => MENU_HELP.to_vec(),
                _ => vec![""], // 노선 목록 패널, 바로 창을 여는 [노선 검색]
            };
            assert!(items.contains(&item), "{old} → [{menu}] {item} 없음");
        }
        // DBR 메뉴 그대로 (D022), [기록]과 [설정] 사이에 [노선 검색]만 더함
        assert_eq!(MENUS, ["기록", "노선 검색", "설정", "도움말"]);
        assert_eq!(MENU_RECORD[2], "기록 파일 다시 분석…");
        assert_eq!(MENU_SETTINGS[6], "로그 파일 저장");
        assert_eq!(themes, ["시스템 기본", "라이트모드", "다크모드"]);
        assert_eq!(MENU_HELP[0], "단축키");
        assert_eq!(MENU_HELP[3], "사용 설명");
    }

    #[test]
    fn app_rules_of_unlisted_routes_stay() {
        // 창에는 목록의 노선만 있다: 목록에서 뺀 143의 값은 [확인]해도 남는다 (D023)
        let mut rules = vec![("143".to_owned(), (4, 2)), ("650".to_owned(), (5, 3))];
        let row = |n: &str, t, s| (n.to_owned(), t, s);
        put_rules(
            &mut rules,
            vec![row("650", 6, 3), row("9401", 5, 2), row("6630", 0, 0)],
        );
        assert_eq!(
            rules,
            [
                ("143".into(), (4, 2)),
                ("650".into(), (6, 3)),
                ("9401".into(), (5, 2))
            ]
        );
        put_rules(&mut rules, vec![row("650", 0, 0)]);
        assert_eq!(rules, [("143".into(), (4, 2)), ("9401".into(), (5, 2))]);
    }

    #[test]
    fn app_reanalyzed_notice_says_when_nothing_was_judged() {
        let text = |analysis| {
            let path = PathBuf::from("a_완료_v2.xlsx");
            reanalyzed_text(
                Path::new("a.xlsx"),
                &Ok(Done {
                    path,
                    analysis: Ok(analysis),
                }),
            )
        };
        assert!(
            text(Some((3, 2)))
                .ends_with("a_완료_v2.xlsx\n(불법: 여객자동차법 3회 · 근로기준법 2건)")
        );
        assert!(text(None).ends_with("운행 횟수와 교대를 모두 넣은 노선만 판정합니다."));
    }

    #[test]
    fn app_records_width_comes_back_after_window_grows() {
        // 창을 줄이면 지도 몫을 남기고 줄고, 다시 키우면 고른 폭으로 돌아온다 (DBR D088)
        let wanted = 560.0;
        assert!((records_width(wanted, 1300.0) - wanted).abs() < f32::EPSILON);
        let small = records_width(wanted, 1000.0);
        assert!((small - (1000.0 - CENTER_MIN)).abs() < f32::EPSILON);
        assert!((records_width(wanted, 1300.0) - wanted).abs() < f32::EPSILON);
        // 아무리 좁아도 최소 폭, 최소 창 크기에서도 지도 몫이 남는다
        assert!((records_width(wanted, 500.0) - RECORDS_MIN).abs() < f32::EPSILON);
        const { assert!(MIN_WINDOW[0] >= ROUTES_W + CENTER_MIN + RECORDS_MIN) };
    }

    #[test]
    fn app_records_panel_restores_width_in_real_frames() {
        // egui가 기억한 폭을 실제로 덮어쓰는지: 창 1400 → 900 → 1400 (DBR D088)
        let ctx = egui::Context::default();
        let mut wanted = RECORDS_W;
        let frame = |w: f32, wanted: &mut f32| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(w, 800.0),
                )),
                ..Default::default()
            };
            let mut shown = 0.0;
            let mut out = ctx.run_ui(input, |ui| {
                shown = records_panel(ui, wanted, |ui| {
                    // 실제 기록 표처럼 패널을 채운다 (비면 egui가 최소 폭으로 줄인다)
                    ui.allocate_space(ui.available_size());
                });
            });
            out.textures_delta.clear();
            shown
        };
        let first = frame(1400.0, &mut wanted);
        assert!((first - RECORDS_W).abs() <= 1.0, "{first}");
        let small = frame(900.0, &mut wanted);
        assert!((small - RECORDS_MIN).abs() <= 1.0, "{small}");
        let back = frame(1400.0, &mut wanted);
        assert!((back - RECORDS_W).abs() <= 1.0, "{back}");
        assert!(
            (wanted - RECORDS_W).abs() <= 1.0,
            "고른 폭은 그대로 {wanted}"
        );
    }

    #[test]
    fn app_records_panel_drag_stops_at_both_minimums() {
        // 구분선을 어느 쪽 끝까지 끌어도 지도 몫과 기록 표의 최소 폭에서 멈추고, 놓아도 그 자리다
        let ctx = egui::Context::default();
        let mut wanted = RECORDS_W;
        let mut frame = |events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1400.0, 800.0),
                )),
                events,
                ..Default::default()
            };
            let mut shown = 0.0;
            let mut out = ctx.run_ui(input, |ui| {
                shown = records_panel(ui, &mut wanted, |ui| {
                    ui.allocate_space(ui.available_size());
                });
            });
            out.textures_delta.clear();
            shown
        };
        let at = |x: f32| egui::pos2(x, 400.0);
        let button = |x: f32, pressed: bool| egui::Event::PointerButton {
            pos: at(x),
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let mut width = frame(vec![]);
        for (to, limit) in [(100.0, 1400.0 - CENTER_MIN), (1390.0, RECORDS_MIN)] {
            let edge = 1400.0 - width;
            frame(vec![egui::Event::PointerMoved(at(edge))]);
            frame(vec![button(edge, true)]);
            for _ in 0..3 {
                let dragged = frame(vec![egui::Event::PointerMoved(at(to))]);
                assert!(
                    (RECORDS_MIN - 1.0..=1400.0 - CENTER_MIN + 1.0).contains(&dragged),
                    "{dragged}"
                );
            }
            frame(vec![button(to, false)]);
            width = frame(vec![]);
            assert!((width - limit).abs() <= 1.0, "{to}: {width}");
        }
    }

    #[test]
    fn app_log_panel_keeps_dragged_height() {
        // 끌어 놓은 높이가 다음 프레임들에서 줄거나 늘지 않는다: 패널은 내용 높이를 저장한다
        let ctx = egui::Context::default();
        let lines = ["한 줄"; 30];
        let frame = |drag: Option<(f32, f32)>| {
            let mut input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(800.0, 600.0),
                )),
                ..Default::default()
            };
            if let Some((from, to)) = drag {
                let pos = |y| egui::pos2(400.0, y);
                input.events = vec![
                    egui::Event::PointerMoved(pos(from)),
                    egui::Event::PointerButton {
                        pos: pos(from),
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                    egui::Event::PointerMoved(pos(to)),
                ];
            }
            let mut top = 0.0;
            let mut out = ctx.run_ui(input, |ui| {
                top = Panel::bottom("log")
                    .resizable(true)
                    .default_size(154.0)
                    .show(ui, |ui| log_lines(ui, &lines))
                    .response
                    .rect
                    .top();
            });
            out.textures_delta.clear();
            top
        };
        let start = frame(None);
        assert!((600.0 - start - 154.0).abs() <= 1.0, "{start}");
        // 위로 150 끌어 올리고 놓는다
        frame(Some((start, start)));
        frame(Some((start, start - 150.0)));
        let release = egui::RawInput {
            events: vec![egui::Event::PointerButton {
                pos: egui::pos2(400.0, start - 150.0),
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        };
        let mut out = ctx.run_ui(release, |ui| {
            Panel::bottom("log")
                .resizable(true)
                .default_size(154.0)
                .show(ui, |ui| log_lines(ui, &lines));
        });
        out.textures_delta.clear();
        let dragged = frame(None);
        for _ in 0..20 {
            let now = frame(None);
            assert!((now - dragged).abs() <= 1.0, "끌어 놓은 {dragged} → {now}");
        }
        assert!(
            dragged < start - 100.0,
            "끌기가 먹지 않음: {start} → {dragged}"
        );
    }

    #[test]
    fn app_log_first_line_is_not_cut() {
        // 패널 높이가 줄 높이의 배수가 아니어도 첫 줄이 잘려 보이지 않는다
        let ctx = egui::Context::default();
        let lines = ["한 줄"; 30];
        for h in 100_u8..130 {
            let mut shapes = Vec::new();
            for _ in 0..3 {
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(800.0, 600.0),
                    )),
                    ..Default::default()
                };
                let mut out = ctx.run_ui(input, |ui| {
                    Panel::bottom(egui::Id::unique(h))
                        .exact_size(f32::from(h))
                        .show(ui, |ui| log_lines(ui, &lines));
                });
                out.textures_delta.clear();
                shapes = out.shapes;
            }
            let mut seen = 0;
            for s in &shapes {
                if let egui::Shape::Text(t) = &s.shape {
                    let (text, clip) = (t.visual_bounding_rect(), s.clip_rect);
                    if text.bottom() > clip.top() && text.top() < clip.bottom() {
                        seen += 1;
                        assert!(
                            text.top() + 0.5 >= clip.top(),
                            "높이 {h}: 글자 {text} 칸 {clip}"
                        );
                    }
                }
            }
            assert!(seen >= 3, "높이 {h}: {seen}줄");
        }
    }

    #[test]
    fn app_log_panel_keeps_three_lines_when_shrunk() {
        // 아래 끝까지 끌어 내려도 로그 3줄은 보인다 (DBR D097)
        let ctx = egui::Context::default();
        let lines = ["한 줄"; 30];
        let screen = Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(800.0, 600.0),
        ));
        let run = |events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: screen,
                events,
                ..Default::default()
            };
            let (mut top, mut scroll_h, mut rows) = (0.0, 0.0, 0.0);
            let mut out = ctx.run_ui(input, |ui| {
                let min = log_min_height(ui);
                top = Panel::bottom("log")
                    .resizable(true)
                    .default_size(154.0)
                    .min_size(min)
                    .show(ui, |ui| {
                        ui.label("로그");
                        let before = ui.cursor().top();
                        log_lines(ui, &lines);
                        scroll_h = ui.min_rect().bottom() - before - LOG_BOTTOM;
                    })
                    .response
                    .rect
                    .top();
                rows = log_rows_height(ui, LOG_MIN_LINES);
            });
            out.textures_delta.clear();
            (top, scroll_h, rows)
        };
        let (start, ..) = run(Vec::new());
        let press = |y: f32, pressed: bool| egui::Event::PointerButton {
            pos: egui::pos2(400.0, y),
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        run(vec![
            egui::Event::PointerMoved(egui::pos2(400.0, start)),
            press(start, true),
        ]);
        run(vec![egui::Event::PointerMoved(egui::pos2(400.0, 595.0))]);
        run(vec![press(595.0, false)]);
        let (top, scroll_h, rows) = run(Vec::new());
        assert!(top > start + 20.0, "줄어들어야 한다: {start} → {top}");
        assert!(scroll_h + 1.0 >= rows, "로그 칸 {scroll_h} < 3줄 {rows}");
    }

    #[test]
    fn app_log_panel_leaves_map_min_height() {
        // 로그를 위 끝까지 끌어 올려도 지도 몫 최소 높이는 남는다 (DBR D098)
        let ctx = egui::Context::default();
        let screen = Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(MIN_WINDOW[0], MIN_WINDOW[1]),
        ));
        let run = |events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: screen,
                events,
                ..Default::default()
            };
            let (mut top, mut center) = (0.0, 0.0);
            let mut out = ctx.run_ui(input, |ui| {
                top = Panel::bottom("log")
                    .resizable(true)
                    .default_size(154.0)
                    .min_size(log_min_height(ui))
                    .max_size(log_max_height(ui))
                    .show(ui, |ui| log_lines(ui, &["한 줄"; 30]))
                    .response
                    .rect
                    .top();
                center = CentralPanel::default()
                    .show(ui, |ui| ui.available_height())
                    .inner;
                assert!(center + 0.5 >= map::min_height(ui), "지도 몫 {center}");
            });
            out.textures_delta.clear();
            top
        };
        let start = run(Vec::new());
        let press = |y: f32, pressed: bool| egui::Event::PointerButton {
            pos: egui::pos2(400.0, y),
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        run(vec![
            egui::Event::PointerMoved(egui::pos2(400.0, start)),
            press(start, true),
        ]);
        run(vec![egui::Event::PointerMoved(egui::pos2(400.0, 5.0))]);
        run(vec![press(5.0, false)]);
        let top = run(Vec::new());
        assert!(top < start - 100.0, "끌기가 먹지 않음: {start} → {top}");
    }

    #[test]
    fn app_no_key_card_offers_key_input() {
        // 인증키가 없으면 지도 자리에 안내와 [인증키 입력] (DBR D087)
        let ctx = egui::Context::default();
        let mut clicked = true;
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| clicked = no_key_card(ui));
        // 화면에 올리지 않는 시험이라 글꼴 텍스처는 버린다
        out.textures_delta.clear();
        let texts: Vec<String> = out
            .shapes
            .iter()
            .filter_map(|s| {
                if let egui::Shape::Text(t) = &s.shape {
                    Some(t.galley.text().to_owned())
                } else {
                    None
                }
            })
            .collect();
        assert!(
            texts.iter().any(|t| t.contains("인증키를 등록하세요")),
            "{texts:?}"
        );
        assert!(texts.iter().any(|t| t == "인증키 입력"), "{texts:?}");
        assert!(!clicked, "누르지 않았다");
    }

    #[test]
    fn app_status_shows_recording_state() {
        // 상태 줄 (DBR D083): 기록 전·예약·기록 중·갱신 끊김
        let t = |h, m, s| {
            chrono::NaiveDate::from_ymd_opt(2026, 12, 11)
                .and_then(|d| d.and_hms_opt(h, m, s))
                .expect("시각")
        };
        let idle = Status {
            recording: false,
            refreshed: None,
            resume: None,
            start_at: None,
            stop_at: None,
        };
        assert_eq!(idle.line(t(9, 0, 0)), ("○ 기록 대기".to_owned(), false));
        let booked = Status {
            start_at: Some(t(10, 30, 0)),
            ..idle
        };
        assert_eq!(booked.line(t(9, 0, 0)).0, "○ 시작 예약 2026-12-11 10:30");
        let span = Status {
            stop_at: Some(t(23, 0, 0)),
            ..booked
        };
        assert_eq!(
            span.line(t(9, 0, 0)).0,
            "○ 시작 예약 2026-12-11 10:30 · 중지 예약 2026-12-11 23:00"
        );
        let first = Status {
            recording: true,
            ..idle
        };
        assert_eq!(first.line(t(9, 0, 0)).0, "● 기록 중 · 첫 갱신 기다리는 중");
        let running = Status {
            refreshed: Some((t(9, 0, 0), t(9, 0, 25))),
            stop_at: Some(t(23, 0, 0)),
            ..first
        };
        assert_eq!(
            running.line(t(9, 0, 10)),
            (
                "● 기록 중 · 마지막 갱신 09:00:00 · 다음 15초 · 중지 예약 2026-12-11 23:00"
                    .to_owned(),
                false
            )
        );
        // 모든 노선의 조회가 멈추면 빈 갱신을 세지 않고 다시 조회할 시각을 보인다 (DBR D129)
        let paused = Status {
            resume: Some(t(23, 55, 0)),
            stop_at: None,
            ..running
        };
        assert_eq!(
            paused.line(t(9, 0, 10)),
            (
                "● 기록 중 · 모든 노선 POS 정지 · 23:55에 다시 조회".to_owned(),
                false
            )
        );
        assert!(paused.line(t(9, 3, 30)).1);
        // 다음 갱신 예정에서 60초를 넘기면 경고 (깨어남 판정과 같은 여유, DBR D044)
        assert!(!running.line(t(9, 1, 25)).1);
        let (text, warn) = running.line(t(9, 3, 30));
        assert!(warn);
        assert_eq!(
            text,
            "● 기록 중 · 3분째 갱신 없음 (마지막 09:00:00) · 중지 예약 2026-12-11 23:00"
        );
    }

    #[test]
    fn app_text_scale_follows_windows_text_size() {
        // reg query 출력에서 접근성 텍스트 크기(%)를 읽는다 (DBR D018·D090)
        let out = "KEY\r\n    TextScaleFactor    REG_DWORD    0x96\r\n";
        assert_eq!(parse_text_scale(out), Some(1.5));
        assert_eq!(
            parse_text_scale("    TextScaleFactor    REG_DWORD    0x12c"),
            Some(2.25)
        );
        assert_eq!(parse_text_scale(""), None);
        // 글자만 키운다
        let big = text_styles(1.5);
        assert!((big[&TextStyle::Body].size - BODY * 1.5).abs() < f32::EPSILON);
        assert!((big[&TextStyle::Small].size - MIN_TEXT * 1.5).abs() < f32::EPSILON);
    }

    #[test]
    fn app_text_is_at_least_9pt() {
        for (style, font) in text_styles(1.0) {
            assert!(font.size >= MIN_TEXT, "{style:?} {}", font.size);
        }
        assert!((MIN_TEXT - 9.0 * 96.0 / 72.0).abs() < f32::EPSILON);
    }

    #[test]
    fn diag_counts_frames_over_100ms() {
        let mut d = Diag::new(Instant::now());
        assert!(
            d.frame(None)
                .is_some_and(|l| l.starts_with("[진단] 첫 화면: 실행부터 "))
        );
        assert_eq!(d.frame(Some(0.016)), None);
        assert_eq!(d.frame(Some(0.1)), None);
        assert_eq!(
            d.frame(Some(0.15)).as_deref(),
            Some("[진단] 화면 한 장 150ms — 100ms 초과 1회")
        );
        assert!(d.frame(Some(0.2)).is_some_and(|l| l.ends_with("초과 2회")));
        assert!(d.routes_ready().is_some());
        assert_eq!(d.routes_ready(), None, "노선목록 준비는 처음 한 번만");
    }

    #[test]
    fn app_routes_lock_from_start_until_stop() {
        let at = |s| {
            let day = chrono::NaiveDate::from_ymd_opt(2026, 12, 9).unwrap();
            day.and_hms_opt(10, 0, s).unwrap()
        };
        let locked =
            |recording, starting, start_at| routes_locked(recording, starting, start_at, at(10));
        assert!(!locked(false, false, None));
        assert!(locked(true, false, None) && locked(false, true, None));
        // 예약: 2초 전부터, 지난 뒤에도 (작업 스레드가 아직 답하지 않았다)
        assert!(!locked(false, false, Some(at(13))));
        assert!(locked(false, false, Some(at(12))) && locked(false, false, Some(at(5))));
    }

    #[test]
    fn app_start_closes_dialogs_asked_before_it() {
        let now = Local::now().naive_local();
        for (asked, closes) in [
            (Confirm::CancelSchedule, true),
            (Confirm::PreviousRecords, true),
            (Confirm::ScheduleOver((now, None)), true),
            (Confirm::StopScheduled, false),
            (Confirm::Stop, false),
            (Confirm::Quit, false),
        ] {
            let title = asked.text().0;
            let mut confirm = Some(asked);
            close_start_dialogs(&mut confirm, &mut None);
            assert_eq!(confirm.is_none(), closes, "{title}");
        }
        // 예약 창: 시작 예약만 닫고 중지 예약은 둔다
        for start in [true, false] {
            let mut schedule = Some(ScheduleDialog::new(start, now));
            close_start_dialogs(&mut None, &mut schedule);
            assert_eq!(schedule.is_none(), start);
        }
    }

    #[test]
    fn app_panel_widths_settle_while_recording() {
        // 폭을 픽셀에 맞춘 오차가 다음 화면의 폭에 되먹여 기록 중에 구분선이 떨렸다 (DBR D129)
        let names = ["110A고려대", "143", "N13상계", "성북05"];
        let list: Vec<_> = names.map(|n| (n.to_owned(), n.to_owned())).to_vec();
        let config = Config {
            log_file: false,
            selected: list.clone(),
            list,
            ..Config::default()
        };
        for ppp in [1.0, 1.25, 1.5, 1.75, 2.0] {
            for (scale, buses) in [(1.0, 0), (1.15, 4), (1.3, 17), (1.5, 4)] {
                let ctx = egui::Context::default();
                let cc = eframe::CreationContext::_new_kittest(ctx.clone());
                let dir = std::env::temp_dir();
                let ini = dir.join("busr_no_such.ini");
                let mut app = App::new(&cc, dir, ini, config.clone(), load_fonts(), None);
                ctx.all_styles_mut(|s| text_scale(s, scale));
                app.keys.main = "x".into();
                app.loading_keys = false;
                app.live = Some("a.xlsx".into());
                for (_, name) in &config.selected {
                    let mut map = RouteMap::new(busr_core::judge::Route::default());
                    map.update(HashMap::new(), vec![HashMap::default(); buses]);
                    app.maps.insert(name.clone(), map);
                }
                let mut frame = eframe::Frame::_new_kittest();
                let widths: Vec<_> = (0..12)
                    .map(|_| {
                        let mut input = egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(
                                egui::Pos2::ZERO,
                                egui::vec2(1350.0, 800.0),
                            )),
                            ..egui::RawInput::default()
                        };
                        let root = input.viewports.get_mut(&egui::ViewportId::ROOT);
                        root.expect("창").native_pixels_per_point = Some(ppp);
                        let mut out =
                            ctx.run_ui(input, |ui| eframe::App::ui(&mut app, ui, &mut frame));
                        out.textures_delta.clear();
                        (app.routes_need, app.records_w)
                    })
                    .collect();
                let settled = widths[11];
                assert!(settled.0 > 0.0, "노선 줄을 그림");
                assert!(
                    widths[4..].iter().all(|w| *w == settled),
                    "{ppp} {scale} {widths:?}"
                );
            }
        }
    }
}
