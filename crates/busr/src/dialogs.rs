//! 대화상자: 인증키(원본 【6-19】), 갱신 주기(【6-46】), 예약(【6-26】【6-28】), 확인 창.
//!
//! 원본의 경고 팝업은 창 안의 빨간 글씨로 보인다 (창 위에 창을 겹치지 않으려고).

use std::path::PathBuf;
use std::time::Duration;

use busr_core::api::{BASE_URL, Endpoint};
use chrono::{Local, NaiveDate, NaiveDateTime};
use eframe::egui::{
    self, Align, Align2, Button, DragValue, Grid, Id, Key, Layout, Modal, ModalResponse, Rect,
    Sense, TextEdit, TextStyle, Ui, Vec2,
};

use crate::keys::{Keys, valid_key};

/// 인증키 창의 상태 줄
enum Status {
    Idle,
    /// 원본 "인증키 검증 중..."
    Checking,
    /// OS 보관소에 쓰는 중
    Saving,
    /// 빨간 글씨 (원본 `color: red`)
    Refused(String),
}

/// 인증키 창이 화면에 바라는 것
pub enum KeyAction {
    None,
    /// [입력]: 두 키를 확인한다
    Check,
    /// [삭제]를 확인했다
    Delete,
    Close,
}

/// 키를 담아 `Debug`를 두지 않는다 (DBR D014)
pub struct KeyDialog {
    main: String,
    back: String,
    status: Status,
    /// [삭제]를 보인다: 보관소에 키가 있고 기록 중이 아니다
    can_delete: bool,
    confirm_delete: bool,
    /// [보기]: 키를 가리지 않는다. 기본은 가림 (화면 캡처·공유에 키가 찍히지 않게)
    show_keys: bool,
}

impl KeyDialog {
    /// 원본처럼 지금 키를 입력란에 채운다 (입력창에만 표시, 보안 정책 §2)
    pub fn new(keys: &Keys, can_delete: bool) -> Self {
        Self {
            main: keys.main.clone(),
            back: keys.back.clone(),
            status: Status::Idle,
            can_delete,
            confirm_delete: false,
            show_keys: false,
        }
    }

    /// 입력한 키 (앞뒤 공백 제거, 원본 `strip()`)
    pub fn keys(&self) -> Keys {
        Keys {
            main: self.main.trim().to_owned(),
            back: self.back.trim().to_owned(),
        }
    }

    pub fn refuse(&mut self, message: String) {
        self.status = Status::Refused(message);
    }

    pub fn saving(&mut self) {
        self.status = Status::Saving;
    }

    /// 확인을 기다리는 중 (작업 스레드의 결과를 받을 차례)
    pub fn checking(&self) -> bool {
        matches!(self.status, Status::Checking)
    }

    pub fn show(&mut self, ctx: &egui::Context) -> KeyAction {
        let mut action = KeyAction::None;
        let busy = matches!(self.status, Status::Checking | Status::Saving);
        let response = modal(ctx, "key_dialog").show(ctx, |ui| {
            ui.set_width(560.0 * crate::app::text_k(ui));
            let row = ui.horizontal(|ui| {
                heading(ui, "인증키 입력");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if close_button(ui) {
                        action = KeyAction::Close;
                    }
                    ui.toggle_value(&mut self.show_keys, "보기");
                })
                .response
                .rect
            });
            drag_to_move(ui, row.response.rect, row.inner);
            ui.separator();
            let hide = !self.show_keys;
            for (label, text) in [
                ("메인 인증키 (64자리, 필수)", &mut self.main),
                ("보조 인증키 (64자리 또는 공란)", &mut self.back),
            ] {
                ui.label(label);
                ui.add_enabled(
                    !busy,
                    TextEdit::singleline(text)
                        .password(hide)
                        .font(TextStyle::Monospace)
                        .desired_width(f32::INFINITY),
                );
            }
            match &self.status {
                Status::Idle => ui.label(""),
                Status::Checking => ui.weak("인증키 검증 중..."),
                Status::Saving => ui.weak("OS 보관소에 저장 중..."),
                Status::Refused(m) => ui.colored_label(ui.visuals().error_fg_color, m),
            };
            ui.horizontal(|ui| {
                if self.can_delete && ui.add_enabled(!busy, Button::new("삭제")).clicked() {
                    self.confirm_delete = true;
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.add(keyed("취소", "Esc")).clicked() {
                        action = KeyAction::Close;
                    }
                    let ready = !busy && valid_key(&self.main, &self.back);
                    let typed = ready && !self.confirm_delete && enter(ui);
                    if ui.add_enabled(ready, keyed("입력", "Enter")).clicked() || typed {
                        self.status = Status::Checking;
                        action = KeyAction::Check;
                    }
                });
            });
        });
        if cancelled(&response) && !self.confirm_delete {
            action = KeyAction::Close;
        }
        if self.confirm_delete {
            let confirm = modal(ctx, "key_delete").show(ctx, |ui| {
                if title_bar(ui, "인증키 삭제") {
                    self.confirm_delete = false;
                }
                ui.label("OS 보관소에 저장된 인증키를 삭제할까요?");
                ui.label("삭제하면 인증키를 다시 입력할 때까지 기록을 시작할 수 없습니다.");
                ui.horizontal(|ui| {
                    if ui.button("삭제").clicked() {
                        self.confirm_delete = false;
                        self.status = Status::Saving;
                        action = KeyAction::Delete;
                    }
                    // 되돌릴 수 없는 [삭제]에는 Enter를 주지 않는다 (DBR D074)
                    if ui.add(keyed("취소", "Esc")).clicked() {
                        self.confirm_delete = false;
                    }
                });
            });
            if cancelled(&confirm) {
                self.confirm_delete = false;
            }
        }
        action
    }
}

/// 갱신 주기 입력값 검사 (원본 【6-46】 `ok`)
pub fn parse_interval(text: &str) -> Result<u64, &'static str> {
    let value: i64 = text.trim().parse().ok().ok_or("숫자를 입력해주세요.")?;
    u64::try_from(value)
        .ok()
        .filter(|v| *v >= 10)
        .ok_or("갱신주기는 10초 이상이어야 합니다.")
}

/// 예약 시각 입력란: 년·월·일·시·분
fn parse_schedule(fields: &[String; 5]) -> Result<NaiveDateTime, &'static str> {
    let bad = "올바른 날짜/시간을 입력해주세요.";
    let mut n = [0_u32; 5];
    for (v, f) in n.iter_mut().zip(fields) {
        *v = f.trim().parse().ok().ok_or(bad)?;
    }
    let year = i32::try_from(n[0]).ok().ok_or(bad)?;
    NaiveDate::from_ymd_opt(year, n[1], n[2])
        .and_then(|d| d.and_hms_opt(n[3], n[4], 0))
        .ok_or(bad)
}

/// 예약 시각과 함께 정한 중지 시각 (정하지 않으면 `None`, DBR D122)
pub type Booking = (NaiveDateTime, Option<NaiveDateTime>);

/// 예약 시각 검사 (원본 【6-26】【6-28】 `ok`). `until`: 시작 예약에 함께 정한 중지 시각
pub fn check_schedule(
    fields: &[String; 5],
    until: Option<&[String; 5]>,
    now: NaiveDateTime,
) -> Result<Booking, &'static str> {
    let at = parse_schedule(fields)?;
    if at <= now {
        return Err("현재 시각 이후로 설정해야 합니다.");
    }
    let until = until.map(parse_schedule).transpose()?;
    if until.is_some_and(|u| u <= at) {
        return Err("중지 시각은 시작 시각보다 뒤여야 합니다.");
    }
    Ok((at, until))
}

/// 운행 횟수·교대 검사: (노선, 하루 운행 횟수, 교대 회차), 0은 없음 (DBR 원본 【6-20-4】 `ok`).
/// 둘 중 하나만 있으면 판정하지 않으므로 받지 않는다 (D021)
pub fn check_rules(rows: &[(String, usize, usize)]) -> Result<(), String> {
    for (name, trips, shift) in rows {
        if (*trips == 0) != (*shift == 0) {
            return Err(format!(
                "[{name}] 운행 횟수와 교대를 모두 입력하거나 둘 다 '없음'으로 두세요."
            ));
        }
        if *shift > 0 && shift >= trips {
            return Err(format!(
                "[{name}] 교대 회차는 하루 운행 횟수보다 작아야 합니다."
            ));
        }
    }
    Ok(())
}

/// 대화상자 하나의 결과
pub enum Outcome<T> {
    Open,
    Ok(T),
    Close,
}

/// 경고 줄 (빨간 글씨)
fn error_line(ui: &mut Ui, error: Option<&str>) {
    if let Some(e) = error {
        ui.colored_label(ui.visuals().error_fg_color, e);
    }
}

/// 대화상자 틀: 가운데에서 제목 줄을 끈 만큼 옮겨 연다 (DBR D072).
/// Modal은 바깥 판까지 한 덩어리라 egui의 창 옮기기를 쓸 수 없어, 옮긴 양을 따로 둔다.
pub fn modal(ctx: &egui::Context, name: &str) -> Modal {
    let id = Id::unique(name);
    let offset = ctx.data(|d| d.get_temp::<Vec2>(offset_key(id)).unwrap_or_default());
    Modal::new(id).area(Modal::default_area(id).anchor(Align2::CENTER_CENTER, offset))
}

/// 창이 옮겨진 양을 두는 곳 (창의 층 ID 기준)
fn offset_key(id: Id) -> Id {
    id.with("offset")
}

/// 제목 줄 `row`에서 단추 자리 `buttons` 왼쪽을 끌면 창을 옮긴다 (단추 위는 덮지 않는다)
fn drag_to_move(ui: &Ui, row: Rect, buttons: Rect) {
    let key = offset_key(ui.layer_id().id);
    let mut row = row;
    row.max.x = buttons.min.x;
    // 끌기만: Tab이 서지 않게 초점은 받지 않는다 (DBR D108)
    let drag = ui.interact(row, key, Sense::DRAG);
    if drag.dragged() {
        let delta = drag.drag_delta();
        ui.ctx()
            .data_mut(|d| *d.get_temp_mut_or_default::<Vec2>(key) += delta);
    }
}

/// 제목 줄 오른쪽 끝의 닫기 단추. 누르면 `true`
fn close_button(ui: &mut Ui) -> bool {
    ui.button("×").on_hover_text("닫기 (Esc)").clicked()
}

/// 단추 글자 뒤에 그 단추를 누르는 키 이름을 흐리게 붙인다 (DBR D074)
pub fn keyed(text: &str, key: &str) -> Button<'static> {
    Button::new((
        egui::RichText::new(text),
        egui::RichText::new(key).small().weak(),
    ))
}

/// 이번 화면에서 Enter를 눌렀는지. 이 창의 단추 등에 초점이 있으면 Enter는 그것을 누르므로 `false`
/// (입력란은 Enter에 초점을 놓는다) (DBR D108)
pub fn enter(ui: &Ui) -> bool {
    let on_widget = ui
        .memory(egui::Memory::focused)
        .and_then(|id| ui.ctx().read_response(id))
        .is_some_and(|r| r.layer_id == ui.layer_id());
    !on_widget && ui.input(|i| i.key_pressed(Key::Enter))
}

/// 제목 글자. 끌면 창이 옮겨지게 글자 선택을 끈다
fn heading(ui: &mut Ui, title: &str) {
    ui.add(egui::Label::new(egui::RichText::new(title).heading()).selectable(false));
}

/// 제목 줄: 제목과 오른쪽 끝 닫기 단추. 닫기를 누르면 `true`
pub fn title_bar(ui: &mut Ui, title: &str) -> bool {
    let mut close = false;
    let row = ui.horizontal(|ui| {
        heading(ui, title);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            close = close_button(ui);
        })
        .response
        .rect
    });
    drag_to_move(ui, row.response.rect, row.inner);
    ui.separator();
    close
}

/// 입력·확인 창은 바깥을 눌러도 닫지 않는다. Esc만 취소
pub fn cancelled<T>(response: &ModalResponse<T>) -> bool {
    !response.backdrop_response.clicked() && response.should_close()
}

/// [확인 Enter]·[취소 Esc] 같은 두 단추 줄. 누른 쪽: `Some(true)` 앞 단추 (Esc는 `cancelled`가 받는다)
fn ok_cancel(ui: &mut Ui, ok: &str, cancel: &str) -> Option<bool> {
    ok_cancel_if(ui, true, ok, cancel)
}

/// `ready`가 아니면 앞 단추를 잠근 [`ok_cancel`]
fn ok_cancel_if(ui: &mut Ui, ready: bool, ok: &str, cancel: &str) -> Option<bool> {
    let mut pressed = None;
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        if ui.add(keyed(cancel, "Esc")).clicked() {
            pressed = Some(false);
        }
        if ui.add_enabled(ready, keyed(ok, "Enter")).clicked() || (ready && enter(ui)) {
            pressed = Some(true);
        }
    });
    pressed
}

/// 갱신 주기 창 (원본 【6-46】)
pub struct IntervalDialog {
    text: String,
    error: Option<&'static str>,
    /// 입력란에 글자 커서를 둔다 (열 때, 경고 뒤 — Enter가 커서를 빼므로)
    focus: bool,
}

impl IntervalDialog {
    pub fn new(interval: u64) -> Self {
        Self {
            text: interval.to_string(),
            error: None,
            focus: true,
        }
    }

    pub fn show(&mut self, ctx: &egui::Context) -> Outcome<u64> {
        let mut pressed = None;
        let response = modal(ctx, "interval_dialog").show(ctx, |ui| {
            ui.set_width(300.0 * crate::app::text_k(ui));
            if title_bar(ui, "갱신주기 설정") {
                pressed = Some(false);
            }
            ui.label("갱신주기(초)를 입력하세요 (10초 이상):");
            let edit = ui.add(TextEdit::singleline(&mut self.text).align(Align2::CENTER_CENTER));
            if std::mem::take(&mut self.focus) {
                edit.request_focus();
            }
            error_line(ui, self.error);
            pressed = ok_cancel(ui, "확인", "취소").or(pressed);
        });
        match pressed {
            Some(true) => match parse_interval(&self.text) {
                Ok(v) => Outcome::Ok(v),
                Err(e) => {
                    self.error = Some(e);
                    self.focus = true;
                    Outcome::Open
                }
            },
            Some(false) => Outcome::Close,
            None if cancelled(&response) => Outcome::Close,
            None => Outcome::Open,
        }
    }
}

/// 기록 파일 다시 분석 창 (DBR D105): 기록 폴더의 기록 파일 하나를 골라 새 `_완료_v2`로
#[derive(Default)]
pub struct ReanalyzeDialog {
    /// 세션이 보낸 기록 파일, 새 것부터 (받기 전 `None`)
    pub files: Option<Vec<PathBuf>>,
    pick: Option<usize>,
}

impl ReanalyzeDialog {
    pub fn show(&mut self, ctx: &egui::Context) -> Outcome<PathBuf> {
        let mut pressed = None;
        let response = modal(ctx, "reanalyze_dialog").show(ctx, |ui| {
            ui.set_width(420.0 * crate::app::text_k(ui));
            if title_bar(ui, "기록 파일 다시 분석") {
                pressed = Some(false);
            }
            ui.label("고른 파일을 바퀴당 한 행으로 다시 분석해 같은 폴더에 _완료_v2 파일을 새로 만듭니다. 원래 파일은 그대로 둡니다.");
            match &self.files {
                None => {
                    ui.label("기록 파일을 찾는 중…");
                }
                Some(files) if files.is_empty() => {
                    ui.label("기록 폴더에 기록 파일이 없습니다.");
                }
                Some(files) => {
                    egui::ScrollArea::vertical()
                        .max_height(240.0 * crate::app::text_k(ui))
                        .show(ui, |ui| {
                            for (i, f) in files.iter().enumerate() {
                                let name = f.file_name().unwrap_or_default().to_string_lossy();
                                if ui.selectable_label(self.pick == Some(i), name).clicked() {
                                    self.pick = Some(i);
                                }
                            }
                        });
                }
            }
            pressed = ok_cancel_if(ui, self.pick.is_some(), "다시 분석", "닫기").or(pressed);
        });
        match pressed {
            Some(true) => self
                .pick
                .and_then(|i| self.files.as_ref()?.get(i).cloned())
                .map_or(Outcome::Open, Outcome::Ok),
            Some(false) => Outcome::Close,
            None if cancelled(&response) => Outcome::Close,
            None => Outcome::Open,
        }
    }
}

/// 예약 시각 입력란 한 줄
fn schedule_row(ui: &mut Ui, fields: &mut [String; 5]) {
    ui.horizontal(|ui| {
        for (text, (unit, width)) in fields.iter_mut().zip([
            ("년", 52.0),
            ("월", 32.0),
            ("일", 32.0),
            ("시", 32.0),
            ("분", 32.0),
        ]) {
            ui.add(
                TextEdit::singleline(text)
                    .desired_width(width * crate::app::text_k(ui))
                    .align(Align2::CENTER_CENTER),
            );
            ui.label(unit);
        }
    });
}

/// 예약 창: 시작 또는 중지 (원본 【6-26】【6-28】)
pub struct ScheduleDialog {
    start: bool,
    fields: [String; 5],
    /// 시작 예약에 함께 정하는 중지 시각. 정하지 않으면 계속 기록한다 (DBR D122)
    until: Option<[String; 5]>,
    error: Option<&'static str>,
}

impl ScheduleDialog {
    /// 입력란은 지금 시각으로 채운다
    pub fn new(start: bool, now: NaiveDateTime) -> Self {
        let f = |fmt: &str| now.format(fmt).to_string();
        Self {
            start,
            fields: [f("%Y"), f("%m"), f("%d"), f("%H"), f("%M")],
            until: None,
            error: None,
        }
    }

    pub fn start(&self) -> bool {
        self.start
    }

    pub fn show(&mut self, ctx: &egui::Context) -> Outcome<Booking> {
        let now = Local::now().naive_local();
        // 현재 시각 줄을 1초마다 고친다
        ctx.request_repaint_after(Duration::from_secs(1));
        let (title, what) = if self.start {
            ("예약 기록 시작", "시작")
        } else {
            ("예약 기록 중지", "중지")
        };
        let mut pressed = None;
        let response = modal(ctx, "schedule_dialog").show(ctx, |ui| {
            ui.set_width(340.0 * crate::app::text_k(ui));
            if title_bar(ui, title) {
                pressed = Some(false);
            }
            ui.label(format!("현재 시각: {}", now.format("%Y-%m-%d %H:%M:%S")));
            ui.label(format!("기록을 {what}할 시각을 입력하세요:"));
            schedule_row(ui, &mut self.fields);
            if self.start {
                let on = self.until.is_some();
                if crate::app::tick(ui, on, "중지할 시각도 정하기", false).clicked() {
                    // 날짜를 다시 넣지 않게 시작 시각에서 고친다
                    self.until = (!on).then(|| self.fields.clone());
                    self.error = None;
                }
                if let Some(until) = &mut self.until {
                    schedule_row(ui, until);
                } else {
                    ui.weak("정하지 않으면 직접 중지할 때까지 계속 기록합니다.");
                }
            }
            error_line(ui, self.error);
            pressed = ok_cancel(ui, "확인", "취소").or(pressed);
        });
        match pressed {
            Some(true) => match check_schedule(
                &self.fields,
                self.until.as_ref(),
                Local::now().naive_local(),
            ) {
                Ok(booking) => Outcome::Ok(booking),
                Err(e) => {
                    self.error = Some(e);
                    Outcome::Open
                }
            },
            Some(false) => Outcome::Close,
            None if cancelled(&response) => Outcome::Close,
            None => Outcome::Open,
        }
    }
}

/// 운행 횟수·교대 창 (DBR 원본 【6-20-4】). 0은 "없음"
pub struct RulesDialog {
    rows: Vec<(String, usize, usize)>,
    error: Option<String>,
}

impl RulesDialog {
    /// 노선 목록의 노선 이름과 지금 규칙 (D023)
    pub fn new(names: &[String], rules: &[(String, (usize, usize))]) -> Self {
        let rows = names
            .iter()
            .map(|n| {
                let (t, s) = rules
                    .iter()
                    .find(|(r, _)| r == n)
                    .map_or((0, 0), |(_, v)| *v);
                (n.clone(), t, s)
            })
            .collect();
        Self { rows, error: None }
    }

    pub fn show(&mut self, ctx: &egui::Context) -> Outcome<Vec<(String, usize, usize)>> {
        let mut pressed = None;
        let response = modal(ctx, "rules_dialog").show(ctx, |ui| {
            ui.set_width(480.0 * crate::app::text_k(ui));
            if title_bar(ui, "운행 횟수 · 교대 설정") {
                pressed = Some(false);
            }
            ui.label("노선마다 하루 운행 횟수와 교대 시점(몇 회 운행 후 교대)을 입력하세요.");
            ui.label("두 값을 모두 넣은 노선만 불법 판정을 합니다. 모르면 둘 다 '없음'으로 두세요.");
            // 판정할 수 없는 노선 양해 (D021)
            ui.weak("순번에 따라 운행 횟수나 교대 시점이 달라 하루 평균이 소수로 나오는 노선은 판정할 수 없습니다. 양해 바라며, 두 값을 '없음'으로 두세요.");
            ui.add_space(4.0);
            let none = |v: f64, _| {
                if v < 0.5 {
                    "없음".to_owned()
                } else {
                    format!("{v}")
                }
            };
            // 목록에 노선이 많을 수 있다
            egui::ScrollArea::vertical()
                .max_height(320.0 * crate::app::text_k(ui))
                .show(ui, |ui| {
            Grid::new("rules_grid")
                .striped(true)
                .num_columns(3)
                .spacing([24.0, 6.0])
                .show(ui, |ui| {
                    ui.strong("노선");
                    ui.strong("하루 운행 횟수");
                    ui.strong("교대 (몇 회 운행 후)");
                    ui.end_row();
                    for (name, trips, shift) in &mut self.rows {
                        ui.label(name.as_str());
                        ui.add(DragValue::new(trips).range(0..=50).custom_formatter(none));
                        ui.add(DragValue::new(shift).range(0..=50).custom_formatter(none));
                        ui.end_row();
                    }
                });
                });
            error_line(ui, self.error.as_deref());
            pressed = ok_cancel(ui, "확인", "취소").or(pressed);
        });
        match pressed {
            Some(true) => match check_rules(&self.rows) {
                Ok(()) => Outcome::Ok(self.rows.clone()),
                Err(e) => {
                    self.error = Some(e);
                    Outcome::Open
                }
            },
            Some(false) => Outcome::Close,
            None if cancelled(&response) => Outcome::Close,
            None => Outcome::Open,
        }
    }
}

/// 예·아니오 확인 창 (원본 `QMessageBox.question`, 기본은 아니오). `Some(true)`: 예
pub fn confirm(ctx: &egui::Context, title: &str, text: &str) -> Option<bool> {
    let mut answer = None;
    let response = modal(ctx, "confirm").show(ctx, |ui| {
        ui.set_max_width(420.0 * crate::app::text_k(ui));
        if title_bar(ui, title) {
            answer = Some(false);
        }
        ui.label(text);
        ui.add_space(4.0);
        answer = ok_cancel(ui, "예", "아니오").or(answer);
    });
    answer.or_else(|| cancelled(&response).then_some(false))
}

/// 정보 창 글의 한 조각: 글자 또는 링크(보이는 글자, 주소)
pub enum Span {
    Text(&'static str),
    Link(&'static str, &'static str),
}

use Span::{Link, Text};

/// 메뉴바 오른쪽 정보 줄 (원본 `_make_info_html`)
pub const CORNER: [Span; 4] = [
    Text("● 만든이 : 박 국 환 ( "),
    Link("ggoyong2@gmail.com", "mailto:ggoyong2@gmail.com"),
    Text(" )     ● 데이터 출처 : 공공데이터포털 Open API ( "),
    Link("https://www.data.go.kr", "https://www.data.go.kr"),
];
const CORNER_END: &str = " )";

/// 프로그램 정보 창의 절: 제목과 항목들 (원본 【6-48】). 원본과 다른 곳:
/// Qt·PySide6 LGPL 단락 없음(DBR D015), 인증키 보관 항목은 OS 보관소(DBR D032), 절전 안내 추가(DBR D044), 하루 한도 안내 추가(D015),
/// 사용 라이브러리 이름과 글꼴 고지.
pub const INFO: [(&str, &[&[Span]]); 3] = [
    (
        "■ 이용 안내",
        &[
            &[Text(
                "수집 정보는 서울특별시가 공개한 버스 운행 정보이며, 중앙행정심판위원회 2022-21122(2023-05-16) 재결은 특정 버스의 위치정보를 특정 개인의 위치정보로 볼 수 없다고 판단하였습니다.",
            )],
            &[Text(
                "이 프로그램은 법정 휴게시간 등 근로조건 점검을 목적으로 하며, 개별 운전자에 대한 감시 목적의 사용을 금지합니다.",
            )],
            &[Text(
                "실시간 API 응답을 기록한 것으로 통신 상태에 따라 누락·오차가 있을 수 있습니다.",
            )],
            &[Text(
                "수집 결과를 외부에 제공·공표할 때에는 아래 출처표시를 함께 표기하시기 바랍니다.",
            )],
            &[Text(
                "PC가 절전 상태이면 기록되지 않습니다. 기록 중에는 프로그램이 절전을 막지만, 노트북 덮개를 닫거나 직접 절전하면 그동안은 기록되지 않습니다.",
            )],
            &[Text(
                "하루 API 호출 횟수는 노선 수 × 갱신 횟수입니다. 인증키의 하루 한도를 넘지 않도록 노선 수와 갱신주기를 정하십시오. 자세한 내용은 [도움말] → [사용 설명]에 있습니다.",
            )],
            &[Text(
                "입력하신 인증키는 설정 파일에 저장되지 않고 OS 보관소(Windows 자격 증명 관리자, macOS 키체인)에 보관됩니다. 같은 PC 계정을 쓰는 사람은 인증키를 볼 수 있으니 계정을 함께 쓰지 마십시오.",
            )],
            &[Text(
                "인증키 관리 및 API 이용약관 준수 책임은 이용자에게 있습니다.",
            )],
        ],
    ),
    (
        "■ 오픈소스 고지",
        &[
            &[Text(
                "이 프로그램은 Rust로 만들었으며 egui·eframe, ureq, rust_xlsxwriter, calamine, keyring 등을 사용합니다. 전체 목록과 라이선스 전문은 아래 [라이선스 전문 폴더 열기] 버튼으로 확인할 수 있습니다.",
            )],
            &[Text(
                "저상 버스 아이콘 글꼴 : Noto Sans KR (SIL Open Font License 1.1)",
            )],
            &[Text("아이콘 : 박국환 직접 제작")],
        ],
    ),
    (
        "■ 공공데이터 출처표시",
        &[
            &[Text(
                "본 프로그램은 공공누리 제1유형(출처표시)에 따라 서울특별시(미래첨단교통과)가 개방한 다음 공공저작물을 이용하였습니다.",
            )],
            &[
                Text("  · "),
                Link(
                    "서울특별시_버스위치정보조회 서비스",
                    "https://www.data.go.kr/data/15000332/openapi.do",
                ),
            ],
            &[
                Text("  · "),
                Link(
                    "서울특별시_버스도착정보조회 서비스",
                    "https://www.data.go.kr/data/15000314/openapi.do",
                ),
            ],
            &[
                Text("  · "),
                Link(
                    "서울특별시_정류소정보조회 서비스",
                    "https://www.data.go.kr/data/15000303/openapi.do",
                ),
            ],
            &[
                Text("  · "),
                Link(
                    "서울특별시_노선정보조회 서비스",
                    "https://www.data.go.kr/data/15000193/openapi.do",
                ),
            ],
            &[
                Text("해당 데이터는 공공데이터포털 ("),
                Link("https://www.data.go.kr", "https://www.data.go.kr"),
                Text(")에서 무료로 이용하실 수 있습니다."),
            ],
            &[
                Text("위 데이터에는 제3자 권리가 포함되어 있어 저작권 표시가 필요합니다. ("),
                Link(
                    "제3자 권리 포함 : 저작권 표시",
                    "https://ccl.cckorea.org/about/",
                ),
                Text(")"),
            ],
        ],
    ),
];

/// 글 조각을 이어 그린다 (긴 줄은 접힌다)
fn spans(ui: &mut Ui, parts: &[Span]) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        for part in parts {
            match part {
                Text(t) => ui.label(*t),
                Link(t, url) => ui.hyperlink_to(*t, *url),
            };
        }
    });
}

/// 메뉴바 오른쪽 정보 줄. 오른쪽부터 채우는 자리에서 부르므로 끝 조각부터 놓는다.
pub fn corner(ui: &mut Ui) {
    ui.spacing_mut().item_spacing.x = 0.0;
    ui.style_mut().override_text_style = Some(TextStyle::Small);
    // 메뉴와 겨루지 않게 흐린 글자색, 링크는 링크 색 그대로 (DBR D091)
    let weak = ui.visuals().weak_text_color();
    ui.add_space(8.0);
    ui.label(egui::RichText::new(CORNER_END).color(weak));
    for part in CORNER.iter().rev() {
        match part {
            Text(t) => ui.label(egui::RichText::new(*t).color(weak)),
            Link(t, url) => ui.hyperlink_to(*t, *url),
        };
    }
}

/// 프로그램 정보 창 (원본 【6-48】). `kogl`: 공공누리 마크 (원본 픽셀 수를 그대로 화면 크기로).
/// [라이선스 전문 폴더 열기]를 누르면 `true`.
pub fn program_info(
    ctx: &egui::Context,
    kogl: Option<&egui::TextureHandle>,
    open: &mut bool,
) -> bool {
    let mut licenses = false;
    let response = modal(ctx, "program_info").show(ctx, |ui| {
        ui.set_width(660.0 * crate::app::text_k(ui));
        let title = format!(
            "서울시내버스 노선 운행기록 수집 프로그램 v{}",
            env!("CARGO_PKG_VERSION")
        );
        if title_bar(ui, &title) {
            *open = false;
        }
        // 가운데 고정 창은 아래 남은 높이만 받아 줄어드므로 최소 높이도 같이 준다
        let height = ctx.content_rect().height() * 0.75;
        egui::ScrollArea::vertical()
            .max_height(height)
            .min_scrolled_height(height)
            .show(ui, |ui| {
                // 본문은 가장 작은 글자(9pt)로 해 스크롤 없이 보이게 한다
                ui.style_mut().override_text_style = Some(TextStyle::Small);
                spans(
                    ui,
                    &[
                        Text("Copyright © 2026 박국환 ("),
                        Link("ggoyong2@gmail.com", "mailto:ggoyong2@gmail.com"),
                        Text(")"),
                    ],
                );
                spans(
                    ui,
                    &[
                        Text("저장소 : "),
                        Link(
                            "https://github.com/metapbl/BusR",
                            "https://github.com/metapbl/BusR",
                        ),
                    ],
                );
                ui.label("이 프로그램은 MIT 라이선스로 배포됩니다.");
                for (title, items) in &INFO {
                    ui.add_space(10.0);
                    ui.strong(*title);
                    for item in *items {
                        // "  · "로 시작하는 줄은 앞 항목에 딸린 줄 (원본 `<br>&nbsp;&nbsp;·`)
                        let sub = matches!(item.first(), Some(Text(t)) if t.starts_with("  ·"));
                        ui.horizontal_wrapped(|ui| {
                            ui.label(if sub { "   " } else { "•" });
                            spans(ui, item);
                        });
                    }
                }
                if let Some(mark) = kogl {
                    ui.add_space(8.0);
                    ui.vertical_centered(|ui| {
                        // 원본처럼 늘이거나 줄이지 않는다 (공공누리 마크, DBR D015)
                        ui.add(egui::Image::new(mark).fit_to_exact_size(mark.resolution_vec2()));
                    });
                }
            });
        ui.separator();
        ui.horizontal(|ui| {
            if ui.button("라이선스 전문 폴더 열기").clicked() {
                licenses = true;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add(keyed("닫기", "Esc")).clicked() {
                    *open = false;
                }
            });
        });
    });
    if response.should_close() {
        *open = false;
    }
    licenses
}

/// API 현황 표의 구분 (원본 【6-47】, `Endpoint::ALL` 순)
pub const API_LABELS: [&str; 5] = [
    "운행 출발 판정 API",
    "종점 도착 판정 API",
    "노선 정류소 목록 API",
    "버스 노선 정보 API",
    "버스 노선 검색 API (인증키 검증용)",
];

/// 세 자리마다 쉼표 (원본 `f"{n:,}회"`)
pub fn count(n: u32) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out + "회"
}

/// API 현황 창. `stats`: 작업 스레드 답을 기다리는 중이면 `None`. 닫으면 `false`
pub fn api_status(ctx: &egui::Context, stats: Option<&([u32; 5], [u32; 5])>) -> bool {
    let mut open = true;
    let response = modal(ctx, "api_status").show(ctx, |ui| {
        ui.set_width(750.0 * crate::app::text_k(ui));
        if title_bar(ui, "API 현황") {
            open = false;
        }
        match stats {
            None => {
                ui.weak("불러오는 중...");
            }
            Some((today, yesterday)) => {
                Grid::new("api_grid")
                    .striped(true)
                    .num_columns(4)
                    .spacing([16.0, 6.0])
                    .show(ui, |ui| {
                        for head in ["구분", "API URL", "오늘", "어제"] {
                            ui.strong(head);
                        }
                        ui.end_row();
                        for (i, endpoint) in Endpoint::ALL.iter().enumerate() {
                            ui.label(API_LABELS[i]);
                            ui.label(format!("{BASE_URL}{}", endpoint.path()));
                            ui.label(count(today[i]));
                            ui.label(count(yesterday[i]));
                            ui.end_row();
                        }
                    });
            }
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.add(keyed("닫기", "Esc")).clicked() {
                open = false;
            }
        });
    });
    open && !response.should_close()
}

/// 사용 설명 (DBR D116): `# 항목`, `## 제목`, `- 점 줄`, 그 밖은 문단. `` ` `` 사이는 굵게
const MANUAL: &str = include_str!("help.md");

/// 사용 설명의 항목들: (이름, 줄들)
fn manual_sections() -> Vec<(&'static str, Vec<&'static str>)> {
    let mut sections: Vec<(&str, Vec<&str>)> = Vec::new();
    for line in MANUAL.lines().filter(|l| !l.is_empty()) {
        if let Some(name) = line.strip_prefix("# ") {
            sections.push((name, Vec::new()));
        } else if let Some((_, lines)) = sections.last_mut() {
            lines.push(line);
        }
    }
    sections
}

/// 줄바꿈되는 한 문단
fn paragraph(ui: &mut Ui, text: &str) {
    let mut job = egui::text::LayoutJob::default();
    for (i, part) in text.split('`').enumerate() {
        let part = egui::RichText::new(part);
        let part = if i % 2 == 1 {
            part.family(egui::FontFamily::Name("bold".into()))
        } else {
            part
        };
        part.append_to(
            &mut job,
            ui.style(),
            egui::FontSelection::Default,
            Align::Center,
        );
    }
    ui.add(egui::Label::new(job).wrap());
}

fn manual_line(ui: &mut Ui, line: &str) {
    if let Some(title) = line.strip_prefix("## ") {
        ui.add_space(8.0);
        ui.label(egui::RichText::new(title).heading());
    } else if let Some(item) = line.strip_prefix("- ") {
        ui.horizontal_top(|ui| {
            ui.label("•");
            paragraph(ui, item);
        });
    } else {
        paragraph(ui, line);
    }
}

/// 사용 설명 창 (DBR D116). `section`: 고른 항목. 닫으면 `false`
pub fn manual(ctx: &egui::Context, section: &mut usize) -> bool {
    let mut open = true;
    let response = modal(ctx, "manual").show(ctx, |ui| {
        let k = crate::app::text_k(ui);
        let screen = ctx.content_rect();
        ui.set_width((780.0 * k).min(screen.width() * 0.9));
        if title_bar(ui, "사용 설명") {
            open = false;
        }
        let sections = manual_sections();
        let height = screen.height() * 0.7;
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(160.0 * k);
                for (i, (name, _)) in sections.iter().enumerate() {
                    if ui.selectable_label(*section == i, *name).clicked() {
                        *section = i;
                    }
                }
            });
            egui::ScrollArea::vertical()
                .id_salt(*section)
                .auto_shrink(false)
                .max_height(height)
                .min_scrolled_height(height)
                .show(ui, |ui| {
                    // 마우스 없이도 넘길 수 있게
                    for (key, way) in [(Key::PageDown, -0.9), (Key::PageUp, 0.9)] {
                        if ui.input(|i| i.key_pressed(key)) {
                            ui.scroll_with_delta(Vec2::new(0.0, height * way));
                        }
                    }
                    // 스크롤 칸은 바깥의 가로 배치를 물려받는다
                    ui.vertical(|ui| {
                        for line in &sections[*section].1 {
                            manual_line(ui, line);
                        }
                    });
                });
        });
        ui.separator();
        // 한 줄 높이로 묶는다: 남은 높이를 차지하면 앱 창을 줄여도 이 창이 줄지 않는다
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add(keyed("닫기", "Esc")).clicked() {
                    open = false;
                }
            });
        });
    });
    open && !response.should_close()
}

/// 단축키 창 (DBR F11). (단축키, 하는 일). 닫으면 `false`
pub fn shortcuts(ctx: &egui::Context, keys: &[(String, &str)]) -> bool {
    let mut open = true;
    let response = modal(ctx, "shortcuts").show(ctx, |ui| {
        if title_bar(ui, "단축키") {
            open = false;
        }
        Grid::new("shortcut_grid")
            .num_columns(2)
            .spacing([24.0, 6.0])
            .show(ui, |ui| {
                for (key, what) in keys {
                    ui.strong(key.as_str());
                    ui.label(*what);
                    ui.end_row();
                }
            });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.add(keyed("닫기", "Esc")).clicked() {
                open = false;
            }
        });
    });
    open && !response.should_close()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dialogs_parse_interval_like_original() {
        assert_eq!(parse_interval("25"), Ok(25));
        assert_eq!(parse_interval(" 10 "), Ok(10));
        assert_eq!(
            parse_interval("9"),
            Err("갱신주기는 10초 이상이어야 합니다.")
        );
        assert_eq!(
            parse_interval("-30"),
            Err("갱신주기는 10초 이상이어야 합니다.")
        );
        assert_eq!(parse_interval("abc"), Err("숫자를 입력해주세요."));
        assert_eq!(parse_interval("1.5"), Err("숫자를 입력해주세요."));
        assert_eq!(parse_interval(""), Err("숫자를 입력해주세요."));
    }

    #[test]
    fn dialogs_check_schedule_rejects_past_and_bad_dates() {
        let now = NaiveDate::from_ymd_opt(2026, 12, 9)
            .and_then(|d| d.and_hms_opt(10, 30, 20))
            .expect("시각");
        let f = |v: [&str; 5]| v.map(str::to_owned);
        let later = NaiveDate::from_ymd_opt(2026, 12, 9)
            .and_then(|d| d.and_hms_opt(10, 31, 0))
            .expect("시각");
        assert_eq!(
            check_schedule(&f(["2026", "12", "09", "10", "31"]), None, now),
            Ok((later, None))
        );
        assert_eq!(
            check_schedule(&f([" 2026", "12", "9", "10 ", "31"]), None, now),
            Ok((later, None))
        );
        let past = Err("현재 시각 이후로 설정해야 합니다.");
        // 지금 분(초는 0)은 지난 시각
        assert_eq!(
            check_schedule(&f(["2026", "12", "09", "10", "30"]), None, now),
            past
        );
        assert_eq!(
            check_schedule(&f(["2025", "12", "09", "11", "00"]), None, now),
            past
        );
        let bad = Err("올바른 날짜/시간을 입력해주세요.");
        assert_eq!(
            check_schedule(&f(["2027", "02", "30", "10", "00"]), None, now),
            bad
        );
        assert_eq!(
            check_schedule(&f(["2027", "01", "01", "24", "00"]), None, now),
            bad
        );
        assert_eq!(
            check_schedule(&f(["2027", "01", "01", "가", "00"]), None, now),
            bad
        );
        assert_eq!(
            check_schedule(&f(["2027", "01", "01", "-1", "00"]), None, now),
            bad
        );
        // 함께 정한 중지 시각은 시작보다 뒤 (DBR D122)
        let start = f(["2026", "12", "09", "10", "31"]);
        let until = f(["2026", "12", "10", "02", "00"]);
        let end = NaiveDate::from_ymd_opt(2026, 12, 10)
            .and_then(|d| d.and_hms_opt(2, 0, 0))
            .expect("시각");
        assert_eq!(
            check_schedule(&start, Some(&until), now),
            Ok((later, Some(end)))
        );
        assert_eq!(
            check_schedule(&start, Some(&start), now),
            Err("중지 시각은 시작 시각보다 뒤여야 합니다.")
        );
        assert_eq!(
            check_schedule(&start, Some(&f(["2026", "12", "", "02", "00"])), now),
            bad
        );
    }

    #[test]
    fn dialogs_check_rules_needs_both_values() {
        let check = |trips, shift| check_rules(&[("650".to_owned(), trips, shift)]);
        assert_eq!(check(0, 0), Ok(()));
        assert_eq!(check(5, 3), Ok(()));
        let both = Err("[650] 운행 횟수와 교대를 모두 입력하거나 둘 다 '없음'으로 두세요.".into());
        assert_eq!(check(5, 0), both);
        assert_eq!(check(0, 3), both);
        let less = Err("[650] 교대 회차는 하루 운행 횟수보다 작아야 합니다.".into());
        assert_eq!(check(5, 5), less);
        assert_eq!(check(3, 5), less);
    }

    /// 확인 창에서 Tab을 `tabs`번 누르고 Enter: 답
    fn confirm_enter(tabs: usize) -> Option<bool> {
        let ctx = egui::Context::default();
        let mut press = vec![None, None];
        press.extend(std::iter::repeat_n(Some(Key::Tab), tabs));
        press.push(Some(Key::Enter));
        let mut answer = None;
        for key in press {
            let events = key.map(|key| egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            });
            let input = egui::RawInput {
                events: events.into_iter().collect(),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| answer = confirm(ui.ctx(), "제목", "글"));
            out.textures_delta.clear();
        }
        answer
    }

    #[test]
    fn dialogs_enter_presses_the_focused_button() {
        // 초점이 없으면 기본 단추 [예], 있으면 그 단추: ×, 아니오, 예 순 (DBR D108)
        assert_eq!(confirm_enter(0), Some(true));
        assert_eq!(confirm_enter(1), Some(false));
        assert_eq!(confirm_enter(2), Some(false));
        assert_eq!(confirm_enter(3), Some(true));
    }

    /// 원본 【6-48】 글자만 이어 붙인 것 (HTML 태그·줄바꿈 제거)
    fn original_info() -> String {
        let source = include_str!("../../../Seoul_Bus_Drive_Recorder_v1_23.py");
        let start = source
            .find("def _show_program_info")
            .expect("원본 【6-48】");
        let end = start
            + source[start..]
                .find("inner = QWidget()")
                .expect("원본 【6-48】");
        let mut text = String::new();
        for line in source[start..end].lines() {
            if let (Some(a), Some(b)) = (line.find('"'), line.rfind('"'))
                && a < b
            {
                text.push_str(&line[a + 1..b]);
            }
        }
        let mut plain = String::new();
        let mut in_tag = false;
        for c in text.chars() {
            match c {
                '<' => in_tag = true,
                '>' => in_tag = false,
                _ if !in_tag => plain.push(c),
                _ => {}
            }
        }
        normalize(&plain.replace("&nbsp;", " ").replace("&copy;", "©"))
    }

    fn normalize(text: &str) -> String {
        text.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    fn plain(parts: &[Span]) -> String {
        let text: String = parts
            .iter()
            .map(|p| match p {
                Text(t) | Link(t, _) => *t,
            })
            .collect();
        normalize(&text)
    }

    #[test]
    fn dialogs_info_matches_original_except_known_changes() {
        let original = original_info();
        // 원본과 달라진 항목 (DBR D015 LGPL 삭제, DBR D032 인증키 보관, DBR D044 절전, Rust 라이브러리·글꼴)
        let changed = [
            "PC가 절전 상태이면",
            "하루 API 호출 횟수는",
            "OS 보관소",
            "Rust로 만들었으며",
            "Noto Sans KR",
        ];
        let mut kept = 0;
        for (title, items) in &INFO {
            assert!(original.contains(title), "{title}");
            for item in *items {
                let text = plain(item);
                if changed.iter().any(|c| text.contains(c)) {
                    continue;
                }
                assert!(original.contains(&text), "원본에 없음: {text}");
                kept += 1;
            }
        }
        // 이용 안내 5 + 오픈소스 1 + 출처 7
        assert_eq!(kept, 13);
        // 원본에 있던 Qt LGPL 단락과 Fernet 암호화 안내는 없다
        let all: String = INFO
            .iter()
            .flat_map(|(_, items)| items.iter().map(|i| plain(i)))
            .collect();
        assert!(original.contains("GNU LGPL v3") && !all.contains("LGPL"));
        assert!(original.contains("암호화되어 보관") && !all.contains("암호화"));
        // 원본에서 링크였던 주소는 모두 링크로 남았다
        for url in [
            "https://www.data.go.kr/data/15000332/openapi.do",
            "https://www.data.go.kr/data/15000314/openapi.do",
            "https://www.data.go.kr/data/15000303/openapi.do",
            "https://www.data.go.kr/data/15000193/openapi.do",
            "https://ccl.cckorea.org/about/",
        ] {
            let linked = INFO
                .iter()
                .flat_map(|(_, i)| i.iter())
                .any(|item| item.iter().any(|p| matches!(p, Link(_, u) if *u == url)));
            assert!(linked, "{url}");
        }
        // 메뉴바 정보 줄은 원본 `_make_info_html`과 같은 글자
        let source = include_str!("../../../Seoul_Bus_Drive_Recorder_v1_23.py");
        assert!(source.contains("● 만든이 : 박 국 환 ( "));
        assert!(source.contains("● 데이터 출처 : 공공데이터포털 Open API ( "));
    }

    #[test]
    fn dialogs_manual_names_real_menus() {
        use crate::app::{MENU_HELP, MENU_RECORD, MENU_SETTINGS, MENUS};
        let menus = [&MENUS[..], &MENU_RECORD, &MENU_SETTINGS, &MENU_HELP].concat();
        let sections = manual_sections();
        assert_eq!(sections.len(), 8);
        for (name, lines) in sections {
            assert!(!lines.is_empty(), "{name}");
            for line in lines {
                assert_eq!(line.matches('`').count() % 2, 0, "{line}");
                for part in line.split('[').skip(1) {
                    let menu = part.split(']').next().unwrap_or_default();
                    assert!(menus.contains(&menu), "메뉴에 없음: [{menu}]");
                }
            }
        }
    }

    #[test]
    fn dialogs_count_has_thousands_separator() {
        assert_eq!(count(0), "0회");
        assert_eq!(count(999), "999회");
        assert_eq!(count(1000), "1,000회");
        assert_eq!(count(1_234_567), "1,234,567회");
    }
}
