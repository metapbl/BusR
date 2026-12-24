//! 노선 검색 창 (원본 【6-20】, D018·D024): 번호·회사 이름으로 찾아 여러 노선을 체크해 한꺼번에 노선 목록에 더하고,
//! 즐겨찾기를 관리한다.

use busr_core::search::{RouteRow, SearchError, field};
use eframe::egui::{
    self, Align, EventFilter, Id, Key, KeyboardShortcut, Layout, Modifiers, PointerButton, Rect,
    RichText, ScrollArea, Sense, Stroke, TextEdit, TextStyle, Ui,
};

use crate::app::{bold, table_row, text_k, tick_box};
use crate::dialogs::{cancelled, keyed, modal, set_width, title_bar};
use crate::map::{route_color, type_label};

/// [노선 추가 (N)]
pub const ADD_KEY: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Enter);

/// 표 머리글과 폭 비율 (원본 `col_labels`·`base_col_widths`에 체크 칸을 더함)
const COLUMNS: [(&str, f32); 9] = [
    ("선택", 70.0),
    ("노선번호", 90.0),
    ("노선유형", 60.0),
    ("기점", 170.0),
    ("종점", 170.0),
    ("첫차출발시각", 88.0),
    ("막차출발시각", 88.0),
    ("간격(분)", 60.0),
    ("노선길이(km)", 84.0),
];
/// 즐겨찾기 표에 한 번에 보이는 줄 수
const FAVORITE_ROWS: f32 = 5.0;

/// 창이 화면에 바라는 것
pub enum SearchAction {
    None,
    Search(String),
    /// 체크한 노선 (ID, 이름), 체크한 차례대로
    Add(Vec<(String, String)>),
    /// 즐겨찾기가 바뀌었다: ini에 저장
    Favorites,
    Close,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Table {
    Results,
    Favorites,
}

#[derive(Default)]
pub struct SearchDialog {
    query: String,
    /// 답을 기다리는 검색어
    asked: Option<String>,
    hint: String,
    rows: Vec<RouteRow>,
    /// 체크한 노선, 체크한 차례대로. 다시 검색해도 남는다
    picked: Vec<RouteRow>,
    /// 강조된 줄: 즐겨찾기 추가·삭제 대상
    cur: Option<(Table, usize)>,
    /// 처음 그렸다 (검색어 칸에 초점을 한 번 준다)
    shown: bool,
}

/// 원본 `_fmt_time`: 숫자 12자리 이상이면 시·분 자리, 4자리 이상이면 앞 4자리, 아니면 그대로
fn time_text(raw: &str) -> String {
    let digits: String = raw.chars().filter(char::is_ascii_digit).collect();
    let at = match digits.len() {
        12.. => 8,
        4.. => 0,
        _ => return raw.to_owned(),
    };
    let n = |i: usize| digits[i..i + 2].parse::<u32>().unwrap_or_default();
    format!("{}시 {}분", n(at), n(at + 2))
}

/// 원본 `_fmt_length`와 같되 1000 이상만 미터로 보고 km로 바꾼다: 원본은 100부터라 173km인 공항버스 6500을 0.2로 보인다
fn length_text(raw: &str) -> String {
    match raw.trim().parse::<f64>() {
        Ok(v) if v >= 1000.0 => format!("{:.1}", v / 1000.0),
        Ok(v) => format!("{v:.1}"),
        Err(_) => raw.trim().to_owned(),
    }
}

/// 노선유형 이름("간선")의 노선 색
fn label_color(label: &str) -> egui::Color32 {
    let code = ["1", "2", "3", "4", "5", "6", "7", "8", "9"]
        .into_iter()
        .find(|c| type_label(c) == label);
    route_color(code.unwrap_or_default())
}

/// 체크를 켜고 끈다. 이미 노선 목록에 있는 노선은 그대로 둔다.
fn toggle(picked: &mut Vec<RouteRow>, listed: &[(String, String)], row: &RouteRow) {
    let id = field(row, "route_id");
    if id.is_empty() || listed.iter().any(|(i, _)| i == id) {
        return;
    }
    if let Some(at) = picked.iter().position(|p| field(p, "route_id") == id) {
        picked.remove(at);
    } else {
        picked.push(row.clone());
    }
}

/// 즐겨찾기에 더하고 안내 글을 돌려준다 (원본 `_add_fav`). 이미 있으면 `Err`.
fn add_favorite(favorites: &mut Vec<RouteRow>, row: &RouteRow) -> Result<String, String> {
    let id = field(row, "route_id");
    if favorites.iter().any(|f| field(f, "route_id") == id) {
        return Err("이미 즐겨찾기에 있습니다.".into());
    }
    favorites.push(row.clone());
    Ok(format!("'{}' 즐겨찾기 추가됨", field(row, "name")))
}

impl SearchDialog {
    /// 검색 결과. 기다리던 검색어가 아니면(창을 닫았다 다시 연 뒤의 답) 버린다.
    pub fn done(&mut self, query: &str, result: Result<Vec<RouteRow>, SearchError>) {
        if self.asked.as_deref() != Some(query) {
            return;
        }
        self.asked = None;
        self.hint = match &result {
            Ok(rows) if rows.is_empty() => "검색 결과가 없습니다.".into(),
            Ok(rows) => format!("검색 결과 {}건", rows.len()),
            Err(SearchError::NoKey) => "인증키를 먼저 입력하세요.".into(),
            Err(SearchError::Failed { .. }) => {
                "서버 응답을 받지 못했습니다. 잠시 뒤 다시 검색하세요.".into()
            }
        };
        self.rows = result.unwrap_or_default();
    }

    /// 검색을 시작한다. 빈 검색어이거나 앞 검색을 기다리는 중이면 `None`.
    fn search(&mut self) -> Option<String> {
        let query = self.query.trim().to_owned();
        if query.is_empty() || self.asked.is_some() {
            return None;
        }
        self.asked = Some(query.clone());
        self.hint = "검색중...".into();
        self.rows.clear();
        self.cur = self.cur.filter(|(t, _)| *t == Table::Favorites);
        Some(query)
    }

    /// `listed`: 이미 노선 목록에 있는 노선 (ID, 이름)
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        listed: &[(String, String)],
        favorites: &mut Vec<RouteRow>,
    ) -> SearchAction {
        let mut action = SearchAction::None;
        // 입력란이나 표 줄이 Enter를 가져가기 전에
        let add = ctx.input_mut(|i| i.consume_shortcut(&ADD_KEY));
        let response = modal(ctx, "search_dialog").show(ctx, |ui| {
            let k = text_k(ui);
            let screen = ctx.content_rect().size();
            set_width(ui, 900.0);
            if title_bar(ui, "노선 검색") {
                action = SearchAction::Close;
            }
            if let Some(query) = self.query_row(ui) {
                action = SearchAction::Search(query);
            }
            ui.vertical_centered(|ui| ui.label(&self.hint));
            let row_h = ui.text_style_height(&TextStyle::Small) + 6.0;
            // 결과 표는 창에 남는 높이만큼
            let results_h = (screen.y - (342.0 + 22.0 * FAVORITE_ROWS) * k).clamp(80.0, 340.0 * k);
            let mut flip = None;
            let mut table = |ui: &mut Ui, which, rows: &[RouteRow], h, cur: &mut Option<_>| {
                let marks = Marks {
                    picked: &self.picked,
                    listed,
                };
                if let Some(i) = route_table(ui, which, rows, h, &marks, cur) {
                    flip = rows.get(i).cloned();
                }
            };
            table(ui, Table::Results, &self.rows, results_h, &mut self.cur);
            ui.add_space(4.0);
            ui.label(bold("★ 즐겨찾기 노선"));
            let fav_h = row_h * FAVORITE_ROWS;
            table(ui, Table::Favorites, favorites, fav_h, &mut self.cur);
            if let Some(row) = flip {
                toggle(&mut self.picked, listed, &row);
            }
            ui.add_space(4.0);
            self.picked_cards(ui);
            if let Some(a) = self.buttons(ui, favorites) {
                action = a;
            }
        });
        if add && !self.picked.is_empty() {
            action = SearchAction::Add(self.routes());
        }
        if cancelled(&response) {
            action = SearchAction::Close;
        }
        action
    }

    fn query_row(&mut self, ui: &mut Ui) -> Option<String> {
        let mut go = false;
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let ready = !self.query.trim().is_empty() && self.asked.is_none();
                go = ui.add_enabled(ready, keyed("검색", "Enter")).clicked();
                let edit = ui.add(
                    TextEdit::singleline(&mut self.query)
                        .hint_text("노선번호나 버스회사 이름 (예: 101, N37, ○○운수 — 노선번호의 알파벳은 대문자로)")
                        .desired_width(f32::INFINITY),
                );
                let entered = edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                go |= entered;
                if entered || !self.shown {
                    self.shown = true;
                    edit.request_focus();
                }
            });
        });
        go.then(|| self.search()).flatten()
    }

    /// 체크한 노선 (ID, 이름)
    fn routes(&self) -> Vec<(String, String)> {
        let text = |p, key| field(p, key).to_owned();
        let route = |p| (text(p, "route_id"), text(p, "name"));
        self.picked.iter().map(route).collect()
    }

    /// 고른 노선 카드 (DBR D085 노선 카드 모양). 누르면 뺀다: 다시 검색하지 않고도 뺄 수 있게.
    /// 높이는 늘 두 줄 남짓이라 골라도 창이 움직이지 않고, 넘치면 셋째 줄이 조금 보여 스크롤할 것이 있음을 안다
    fn picked_cards(&mut self, ui: &mut Ui) {
        let k = text_k(ui);
        let h = 28.0 * k;
        let height = (h + ui.spacing().item_spacing.y) * 2.0 + 8.0 * k;
        let mut remove = None;
        ScrollArea::vertical()
            .id_salt("picked")
            .auto_shrink(false)
            .max_height(height)
            .min_scrolled_height(height)
            .show(ui, |ui| {
                ui.spacing_mut().interact_size.y = h;
                ui.horizontal_wrapped(|ui| {
                    ui.label("고른 노선:");
                    if self.picked.is_empty() {
                        ui.weak("없음 — 줄의 체크 칸을 누르거나 줄을 두 번 눌러 고르세요.");
                    }
                    for (i, row) in self.picked.iter().enumerate() {
                        let (name, rtype) = (field(row, "name"), field(row, "type"));
                        let text = (
                            RichText::new(format!("{}", i + 1)).small().weak(),
                            RichText::new(name).strong(),
                            RichText::new(rtype).small(),
                            RichText::new("×"),
                        );
                        let card = egui::Button::new(text)
                            .min_size(egui::vec2(0.0, h))
                            .stroke(Stroke::new(2.0, label_color(rtype)));
                        let card = ui.add(card).on_hover_text("누르면 고른 노선에서 뺍니다");
                        card.widget_info(|| {
                            let label = format!("{name} {rtype} 고른 노선에서 빼기");
                            egui::WidgetInfo::labeled(egui::Role::Button, true, label)
                        });
                        if card.clicked() {
                            remove = Some(i);
                        }
                    }
                });
            });
        if let Some(i) = remove {
            self.picked.remove(i);
        }
    }

    fn buttons(&mut self, ui: &mut Ui, favorites: &mut Vec<RouteRow>) -> Option<SearchAction> {
        let mut action = None;
        ui.horizontal(|ui| {
            let result = match self.cur {
                Some((Table::Results, i)) => self.rows.get(i),
                _ => None,
            };
            let add = egui::Button::new("★ 즐겨찾기 추가");
            if ui.add_enabled(result.is_some(), add).clicked()
                && let Some(row) = result
            {
                let added = add_favorite(favorites, row);
                if added.is_ok() {
                    action = Some(SearchAction::Favorites);
                }
                self.hint = added.unwrap_or_else(|e| e);
            }
            let favorite = match self.cur {
                Some((Table::Favorites, i)) if i < favorites.len() => Some(i),
                _ => None,
            };
            let delete = egui::Button::new("✕ 즐겨찾기 삭제");
            if ui.add_enabled(favorite.is_some(), delete).clicked()
                && let Some(i) = favorite
            {
                favorites.remove(i);
                self.cur = None;
                self.hint = "즐겨찾기에서 삭제됨".into();
                action = Some(SearchAction::Favorites);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add(keyed("닫기", "Esc")).clicked() {
                    action = Some(SearchAction::Close);
                }
                let n = self.picked.len();
                let key = ui.ctx().format_shortcut(&ADD_KEY);
                let add = keyed(&format!("노선 추가 ({n})"), &key);
                if ui.add_enabled(n > 0, add).clicked() {
                    action = Some(SearchAction::Add(self.routes()));
                }
            });
        });
        action
    }
}

/// 줄의 체크 칸을 정하는 것
struct Marks<'a> {
    picked: &'a [RouteRow],
    listed: &'a [(String, String)],
}

fn row_id(table: Table, i: usize) -> Id {
    Id::unique(("search_row", table == Table::Results, i))
}

/// 노선 표. 체크를 바꿀 줄 번호를 돌려준다: 체크 칸 누름, 줄 두 번 누름, 초점이 있는 줄에서 Enter·Space.
/// Tab은 표마다 한 번만 서고(강조된 줄, 없으면 첫 줄) 위·아래 화살표로 줄을 옮긴다.
fn route_table(
    ui: &mut Ui,
    table: Table,
    rows: &[RouteRow],
    height: f32,
    marks: &Marks,
    cur: &mut Option<(Table, usize)>,
) -> Option<usize> {
    let mut flip = None;
    ui.scope(|ui| {
        ui.style_mut().override_text_style = Some(TextStyle::Small);
        ui.spacing_mut().item_spacing.y = 0.0;
        let row_h = ui.text_style_height(&TextStyle::Small) + 6.0;
        let total: f32 = COLUMNS.iter().map(|(_, w)| w).sum();
        // 오른쪽 끝은 스크롤 막대 자리
        let usable = ui.available_width() - ui.spacing().scroll.bar_width - 4.0;
        let widths = COLUMNS.map(|(_, w)| usable * w / total);
        let head = COLUMNS.map(|(t, _)| bold(t));
        table_row(ui, row_h, &widths, head.to_vec(), true, false);
        ScrollArea::vertical()
            .id_salt(table == Table::Results)
            .auto_shrink(false)
            .max_height(height)
            .min_scrolled_height(height)
            .show(ui, |ui| {
                for (i, row) in rows.iter().enumerate() {
                    let size = egui::vec2(ui.available_width(), row_h);
                    let rect = Rect::from_min_size(ui.cursor().min, size);
                    // 이 화면에서 화살표로 옮겨 온 줄도 바로 초점을 받게 줄마다 다시 본다
                    let here = cur.and_then(|(t, i)| (t == table).then_some(i));
                    let stop = here.filter(|i| *i < rows.len()).unwrap_or(0);
                    let sense = if i == stop {
                        Sense::click()
                    } else {
                        Sense::CLICK
                    };
                    let id = row_id(table, i);
                    let line = ui.interact(rect, id, sense);
                    if line.has_focus() {
                        *cur = Some((table, i));
                        move_focus(ui, table, i, rows.len(), rect, cur);
                    }
                    let by_mouse = line.clicked_by(PointerButton::Primary);
                    if by_mouse {
                        *cur = Some((table, i));
                        line.request_focus();
                    }
                    let on_check = line
                        .interact_pointer_pos()
                        .is_some_and(|p| p.x < rect.left() + widths[0]);
                    if line.clicked() && (!by_mouse || on_check)
                        || line.double_clicked() && !on_check
                    {
                        flip = Some(i);
                    }
                    if ui.is_rect_visible(rect) {
                        let on = *cur == Some((table, i));
                        draw_row(ui, rect, row, &widths, marks, &line, on, i % 2 == 1);
                    } else {
                        ui.allocate_rect(rect, Sense::empty());
                    }
                }
            });
    });
    flip
}

/// 초점이 있는 줄에서 위·아래 화살표
fn move_focus(
    ui: &Ui,
    table: Table,
    i: usize,
    len: usize,
    rect: Rect,
    cur: &mut Option<(Table, usize)>,
) {
    let filter = EventFilter {
        vertical_arrows: true,
        ..Default::default()
    };
    ui.memory_mut(|m| m.set_focus_lock_filter(row_id(table, i), filter));
    let pressed = |key| ui.input_mut(|inp| inp.consume_key(Modifiers::NONE, key));
    let (to, dy) = if pressed(Key::ArrowDown) && i + 1 < len {
        (i + 1, rect.height())
    } else if pressed(Key::ArrowUp) && i > 0 {
        (i - 1, -rect.height())
    } else {
        return;
    };
    *cur = Some((table, to));
    ui.memory_mut(|m| m.request_focus(row_id(table, to)));
    ui.scroll_to_rect(rect.translate(egui::vec2(0.0, dy)), None);
}

#[expect(clippy::too_many_arguments, reason = "줄 하나를 그리는 데 필요한 것")]
fn draw_row(
    ui: &mut Ui,
    rect: Rect,
    row: &RouteRow,
    widths: &[f32],
    marks: &Marks,
    line: &egui::Response,
    current: bool,
    stripe: bool,
) {
    let id = field(row, "route_id");
    let listed = marks.listed.iter().any(|(i, _)| i == id);
    let order = marks.picked.iter().position(|p| field(p, "route_id") == id);
    let checked = listed || order.is_some();
    line.widget_info(|| {
        let name = format!(
            "{} {} {} ~ {}",
            field(row, "name"),
            field(row, "type"),
            field(row, "st"),
            field(row, "ed")
        );
        egui::WidgetInfo::selected(egui::Role::CheckBox, !listed, checked, name)
    });
    if current {
        let fill = ui.visuals().selection.bg_fill;
        ui.painter().rect_filled(rect, 0.0, fill);
    }
    let texts = [
        String::new(),
        field(row, "name").to_owned(),
        field(row, "type").to_owned(),
        field(row, "st").to_owned(),
        field(row, "ed").to_owned(),
        time_text(field(row, "first")),
        time_text(field(row, "last")),
        field(row, "term").to_owned(),
        length_text(field(row, "length")),
    ];
    let weak = ui.visuals().weak_text_color();
    let texts = texts.map(|t| {
        let t = RichText::new(t);
        if listed { t.color(weak) } else { t }
    });
    table_row(
        ui,
        rect.height(),
        widths,
        texts.to_vec(),
        false,
        stripe && !current,
    );
    let side = ui.spacing().icon_width;
    let check = Rect::from_center_size(
        egui::pos2(rect.left() + 8.0 + side / 2.0, rect.center().y),
        egui::Vec2::splat(side),
    );
    tick_box(ui, check, checked, false, !listed, line.hovered());
    // 체크한 차례. 이미 목록에 있는 노선은 번호 대신 알린다
    let label = order.map(|n| (n + 1).to_string());
    if let Some(text) = label.or_else(|| listed.then(|| "추가됨".into())) {
        let color = if listed {
            weak
        } else {
            ui.visuals().text_color()
        };
        ui.painter().text(
            egui::pos2(check.right() + 4.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            text,
            TextStyle::Small.resolve(ui.style()),
            color,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str, name: &str) -> RouteRow {
        [
            ("route_id", id),
            ("name", name),
            ("type", "간선"),
            ("st", "기점"),
            ("ed", "종점"),
            ("first", "20261209041000"),
            ("last", "2330"),
            ("term", "12"),
            ("length", "42.48"),
        ]
        .map(|(k, v)| (k.to_owned(), v.into()))
        .into_iter()
        .collect()
    }

    fn rows(names: &[&str]) -> Vec<RouteRow> {
        names.iter().map(|n| row(&format!("id{n}"), n)).collect()
    }

    /// 창을 실제로 그려 마우스·키보드로 다룬다
    struct Rig {
        ctx: egui::Context,
        dialog: SearchDialog,
        listed: Vec<(String, String)>,
        favorites: Vec<RouteRow>,
        texts: Vec<(String, Rect)>,
        time: f64,
    }

    impl Rig {
        fn new() -> Self {
            let mut rig = Self {
                ctx: egui::Context::default(),
                dialog: SearchDialog::default(),
                listed: Vec::new(),
                favorites: Vec::new(),
                texts: Vec::new(),
                time: 0.0,
            };
            let mut fonts = egui::FontDefinitions::default();
            let regular = fonts.families[&egui::FontFamily::Proportional].clone();
            let bold = egui::FontFamily::Name("bold".into());
            fonts.families.insert(bold, regular);
            rig.ctx.set_fonts(fonts);
            rig.idle();
            // 가장 작은 창에서도 단추 줄까지 다 보인다
            let bottom = rig.at("닫기", 0).y;
            assert!(bottom < crate::app::MIN_WINDOW[1] - 20.0, "{bottom}");
            rig
        }

        fn frame(&mut self, events: Vec<egui::Event>) -> SearchAction {
            self.time += 0.02;
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(
                    egui::Pos2::ZERO,
                    crate::app::MIN_WINDOW.into(),
                )),
                time: Some(self.time),
                events,
                ..Default::default()
            };
            let mut action = SearchAction::None;
            let (dialog, listed, favorites) = (&mut self.dialog, &self.listed, &mut self.favorites);
            let mut out = self.ctx.run_ui(input, |ui| {
                action = dialog.show(&ui.ctx().clone(), listed, favorites);
            });
            out.textures_delta.clear();
            self.texts = out
                .shapes
                .iter()
                .filter_map(|s| {
                    let egui::Shape::Text(t) = &s.shape else {
                        return None;
                    };
                    Some((t.galley.text().to_owned(), t.visual_bounding_rect()))
                })
                .collect();
            action
        }

        fn idle(&mut self) {
            for _ in 0..3 {
                self.frame(Vec::new());
            }
        }

        fn has(&self, text: &str) -> bool {
            self.texts.iter().any(|(t, _)| t == text)
        }

        /// 글자가 있는 자리에서 `dx`만큼 옆
        fn at(&self, text: &str, nth: usize) -> egui::Pos2 {
            let mut hits = self.texts.iter().filter(|(t, _)| t == text);
            hits.nth(nth)
                .unwrap_or_else(|| panic!("[{text}] 없음: {:?}", self.texts))
                .1
                .center()
        }

        fn click_at(&mut self, pos: egui::Pos2) -> SearchAction {
            self.frame(vec![egui::Event::PointerMoved(pos)]);
            let button = |pressed| egui::Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            };
            self.frame(vec![button(true)]);
            let action = self.frame(vec![button(false)]);
            self.frame(Vec::new());
            action
        }

        /// 두 번 누름이 되지 않게 사이를 띄워 누른다
        fn click(&mut self, text: &str, nth: usize) -> SearchAction {
            self.time += 5.0;
            self.click_at(self.at(text, nth))
        }

        /// 줄의 체크 칸
        fn check(&mut self, name: &str, nth: usize) {
            self.time += 5.0;
            let left = self.at("선택", 0).x;
            let y = self.at(name, nth).y;
            self.click_at(egui::pos2(left, y));
        }

        fn key(&mut self, key: Key, modifiers: Modifiers) -> SearchAction {
            let event = |pressed| egui::Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers,
            };
            let action = self.frame(vec![event(true)]);
            self.frame(vec![event(false)]);
            self.idle();
            action
        }

        fn results(&mut self, names: &[&str]) {
            self.dialog.asked = Some("q".into());
            self.dialog.done("q", Ok(rows(names)));
            self.idle();
        }

        fn picked(&self) -> Vec<&str> {
            self.dialog
                .picked
                .iter()
                .map(|p| field(p, "name"))
                .collect()
        }
    }

    #[test]
    fn search_time_and_length_like_original() {
        assert_eq!(time_text("20261209041000"), "4시 10분");
        assert_eq!(time_text("2330"), "23시 30분");
        assert_eq!(time_text("04:05"), "4시 5분");
        assert_eq!(time_text(" - "), " - ");
        assert_eq!(length_text("42.48"), "42.5");
        assert_eq!(length_text("42480"), "42.5");
        assert_eq!(length_text("173"), "173.0");
        assert_eq!(length_text(""), "");
        assert_eq!(length_text("약 3"), "약 3");
    }

    #[test]
    fn search_card_color_follows_type() {
        for code in ["1", "2", "3", "4", "5", "6", "7", "8", "9", "0"] {
            assert_eq!(label_color(type_label(code)), route_color(code), "{code}");
        }
    }

    #[test]
    fn search_enter_asks_once_and_shows_hints() {
        let mut rig = Rig::new();
        // 열면 검색어 칸에 초점이 있다. 빈 검색어는 보내지 않는다
        assert!(matches!(
            rig.key(Key::Enter, Modifiers::NONE),
            SearchAction::None
        ));
        rig.frame(vec![egui::Event::Text(" 650 ".into())]);
        let SearchAction::Search(q) = rig.key(Key::Enter, Modifiers::NONE) else {
            panic!("검색");
        };
        assert_eq!(q, "650");
        assert!(rig.has("검색중..."));
        // 기다리는 동안은 또 보내지 않는다
        assert!(matches!(
            rig.key(Key::Enter, Modifiers::NONE),
            SearchAction::None
        ));
        // 닫기 전 창이 물은 다른 검색의 답은 버린다
        rig.dialog.done("9401", Ok(rows(&["9401"])));
        rig.idle();
        assert!(rig.has("검색중..."));
        for (result, hint) in [
            (Ok(rows(&["650", "6501"])), "검색 결과 2건"),
            (Ok(Vec::new()), "검색 결과가 없습니다."),
            (Err(SearchError::NoKey), "인증키를 먼저 입력하세요."),
            (
                Err(SearchError::Failed { warn_limit: false }),
                "서버 응답을 받지 못했습니다. 잠시 뒤 다시 검색하세요.",
            ),
        ] {
            rig.dialog.asked = Some("650".into());
            rig.dialog.done("650", result);
            rig.idle();
            assert!(rig.has(hint), "{hint}");
        }
        // 검색어 칸에 초점이 남아 바로 이어 쓴다
        rig.frame(vec![egui::Event::Text("1".into())]);
        assert!(rig.dialog.query.contains("650"), "{}", rig.dialog.query);
        assert!(rig.dialog.query.contains('1'), "{}", rig.dialog.query);
    }

    #[test]
    fn search_checks_keep_order_over_searches() {
        let mut rig = Rig::new();
        rig.listed = vec![("id143".into(), "143".into())];
        rig.favorites = rows(&["9401"]);
        rig.results(&["143", "650", "9401"]);
        assert!(matches!(
            rig.key(Key::Enter, Modifiers::COMMAND),
            SearchAction::None
        ));
        rig.check("9401", 0);
        rig.check("650", 0);
        assert_eq!(rig.picked(), ["9401", "650"]);
        // 이미 목록에 있는 노선은 체크되지 않는다
        rig.check("143", 0);
        assert_eq!(rig.picked(), ["9401", "650"]);
        assert!(rig.has("추가됨"));
        // 다시 검색해도 남고, 같은 노선은 즐겨찾기 표에서도 체크되어 있다
        rig.results(&["6630"]);
        rig.check("6630", 0);
        assert!(rig.has("노선 추가 (3)"));
        rig.check("9401", 0); // 즐겨찾기 표의 9401
        assert_eq!(rig.picked(), ["650", "6630"], "풀면 뒤 번호가 당겨진다");
        // 카드를 누르면 지금 결과 표에 없는 노선도 뺀다 (표의 6630 다음이 카드)
        rig.click("6630", 1);
        assert_eq!(rig.picked(), ["650"]);
        rig.check("6630", 0);
        rig.click("650", 0);
        assert_eq!(rig.picked(), ["6630"]);
        rig.results(&["650"]);
        rig.check("650", 0);
        assert_eq!(rig.picked(), ["6630", "650"]);
        let SearchAction::Add(routes) = rig.key(Key::Enter, Modifiers::COMMAND) else {
            panic!("노선 추가");
        };
        let want = [("id6630", "6630"), ("id650", "650")];
        assert_eq!(routes, want.map(|(i, n)| (i.to_owned(), n.to_owned())));
    }

    #[test]
    fn search_rows_by_double_click_and_keyboard() {
        let mut rig = Rig::new();
        let names: Vec<String> = (100..150).map(|n| n.to_string()).collect();
        rig.results(&names.iter().map(String::as_str).collect::<Vec<_>>());
        // 한 번 누름은 강조만, 두 번 누름은 체크
        rig.click("101", 0);
        assert_eq!(rig.picked(), [""; 0]);
        assert_eq!(rig.dialog.cur, Some((Table::Results, 1)));
        rig.time += 5.0;
        let at = rig.at("102", 0);
        rig.click_at(at);
        rig.click_at(at);
        assert_eq!(rig.picked(), ["102"]);
        // 화살표로 옮기고 Enter·Space로 체크. 검색으로 넘어가지 않는다
        for _ in 0..30 {
            rig.key(Key::ArrowDown, Modifiers::NONE);
        }
        assert!(matches!(
            rig.key(Key::Enter, Modifiers::NONE),
            SearchAction::None
        ));
        assert_eq!(rig.picked(), ["102", "132"]);
        for _ in 0..30 {
            rig.idle();
        }
        assert!(rig.has("132"), "옮긴 줄이 보이게 따라간다");
        rig.key(Key::ArrowUp, Modifiers::NONE);
        rig.key(Key::Space, Modifiers::NONE);
        assert_eq!(rig.picked(), ["102", "132", "131"]);
    }

    #[test]
    fn search_favorites_add_and_delete() {
        let mut rig = Rig::new();
        rig.results(&["650", "9401"]);
        // 강조된 줄이 없으면 두 단추 모두 잠김
        assert!(matches!(
            rig.click("★ 즐겨찾기 추가", 0),
            SearchAction::None
        ));
        rig.click("9401", 0);
        assert!(matches!(
            rig.click("★ 즐겨찾기 추가", 0),
            SearchAction::Favorites
        ));
        assert_eq!(rig.favorites, rows(&["9401"]));
        rig.idle();
        assert!(rig.has("'9401' 즐겨찾기 추가됨"));
        assert!(matches!(
            rig.click("★ 즐겨찾기 추가", 0),
            SearchAction::None
        ));
        rig.idle();
        assert!(rig.has("이미 즐겨찾기에 있습니다."));
        assert_eq!(rig.favorites.len(), 1);
        // 결과 줄이 강조된 동안은 삭제가 잠긴다
        rig.click("✕ 즐겨찾기 삭제", 0);
        assert_eq!(rig.favorites.len(), 1);
        rig.click("9401", 1);
        assert!(matches!(
            rig.click("✕ 즐겨찾기 삭제", 0),
            SearchAction::Favorites
        ));
        assert_eq!(rig.favorites, []);
        assert!(matches!(
            rig.key(Key::Escape, Modifiers::NONE),
            SearchAction::Close
        ));
    }
}
