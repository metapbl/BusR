//! 노선 지도 (원본 【4】, F4). 선은 두 겹(DBR D050), 버스는 일반·저상 아이콘 파일(DBR D051).
//! 좌표 계산은 원본 【4-6】【4-14】와 같고, 그리기는 egui painter로 한다.

use std::collections::HashMap;
use std::f32::consts::{FRAC_PI_4, SQRT_2};
use std::sync::Arc;

use busr_core::api::Item;
use busr_core::judge::{Route, Stop};
use eframe::egui::{
    self, Align2, Color32, FontFamily, FontId, Id, Pos2, Rect, RichText, Sense, Stroke,
    TextureHandle, Ui, Vec2, emath::GuiRounding, emath::Rot2, epaint::TextShape, pos2, vec2,
};

use crate::images;
use crate::theme;

// 원본 【2-6】 크기 (화면 점)
const STOPS_PER_ROW: usize = 15;
const CELL_W: f32 = 42.0;
const CELL_H: f32 = 70.0;
const PAD_X: f32 = 55.0;
const PAD_Y: f32 = 110.0;
const CIRCLE_R: f32 = 8.0;
const CIRCLE_R_SPECIAL: f32 = 13.0;
const FONT_CAP: f32 = 150.0;
const MIN_MAP_WIDTH: f32 = 600.0;
/// 선 (DBR D073, DBR D080): 노선 색 띠 위쪽(세로 구간은 바깥쪽) 4px에 속도 색, 그 안쪽 2px 바탕색 틈.
/// 원본 크기 값이고 원이 커지면 같이 굵어진다 (DBR D084)
const SPEED_W: f32 = 4.0;
const GAP_W: f32 = 2.0;

/// 노선 종류 색 (원본 【2-5】). 모두 라이트·다크 바탕에서 3:1 이상인 차분한 색 (DBR D080·D082)
const EXPRESS: Color32 = Color32::from_rgb(0xC0, 0x53, 0x49); // 광역
const TRUNK: Color32 = Color32::from_rgb(0x3A, 0x7A, 0xBB); // 간선
const BRANCH: Color32 = Color32::from_rgb(0x40, 0x91, 0x50); // 지선·마을
const CIRCULAR: Color32 = Color32::from_rgb(0xA9, 0x83, 0x1E); // 순환
const AIRPORT: Color32 = Color32::from_rgb(0x93, 0x63, 0xC4); // 공항
const SUBURB: Color32 = Color32::from_rgb(0x27, 0x86, 0x7E); // 경기·인천
const RETIRED: Color32 = Color32::from_rgb(0x79, 0x79, 0x79); // 폐지
const OTHER: Color32 = Color32::from_rgb(0x69, 0x7B, 0x8E); // 공용·기타

/// 구간 속도 색 [10 km/h 미만, 20 미만, 20 이상] (DBR D050)
const SPEED_LIGHT: [Color32; 3] = [
    Color32::from_rgb(0xD7, 0x26, 0x3D),
    Color32::from_rgb(0xC7, 0x77, 0x00),
    Color32::from_rgb(0x1A, 0x8F, 0x3C),
];
const SPEED_DARK: [Color32; 3] = [
    Color32::from_rgb(0xFF, 0x5C, 0x5C),
    Color32::from_rgb(0xFF, 0xD2, 0x3F),
    Color32::from_rgb(0x3D, 0xDC, 0x84),
];
/// 정류소 번호 원 테두리 (원본 2px)
const STATION_STROKE: f32 = 3.0;
/// 행을 넘는 세로 선과 ↓ 사이 (원본은 선 위에 겹침)
const ARROW_GAP: f32 = 4.0;
/// 지도 맨 위 여백: 가장 높이 올라가는 이름도 이만큼 띄운다 (제목은 지도 밖 머리 줄, DBR D076)
const TOP_GAP: f32 = 8.0;
/// 정류소 이름 최대 글자 수 (넘으면 뒤에 "..", DBR D073)
const NAME_CHARS: usize = 9;
/// 정류소 이름과 원·노선 띠 사이 (DBR D130)
const NAME_GAP: f32 = 3.0;
/// 정류소 번호 글자 상한 (pt, 원 안에 들게)
const NUMBER_MAX: f32 = 9.0;
/// 정류소 이름 글자 상한 (pt, DBR D071)
const NAME_MAX: f32 = 12.0;
/// 버스 아이콘 크기 (DBR D051 약 32px, 원본 25px)
const ICON: f32 = 32.0;
/// 도착 예정 표 한 칸 폭 (원본 100px, "1시간 17분 35초"가 들게, DBR D073)
const ARRIVAL_W: f32 = 116.0;
/// 도착 예정 표 높이 (원본 65px)
const TABLE_H: f32 = 65.0;
/// 머리 줄 막대 높이
const HEADER_H: f32 = 28.0;
/// 지도가 눌려도 남는 높이: 정류소 한 줄(위 여백 + 한 줄 + 아래 60)과 여유 (DBR D098)
const MAP_MIN_H: f32 = 200.0;

/// 지도 몫(머리 줄·지도·도착 예정 표)의 최소 높이. 로그 패널이 이만큼 비켜 준다 (DBR D098)
pub fn min_height(ui: &Ui) -> f32 {
    HEADER_H + ui.spacing().item_spacing.y + MAP_MIN_H + TABLE_H * crate::app::text_k(ui)
}
/// 정류소 이름은 흐린 글자와 본문 글자의 중간 (DBR D073): 라이트는 더 검게, 다크는 더 희게
const NAME_TONE: f32 = 0.5;
/// 버스 번호 둘레 후광 (DBR D073): 안쪽은 배경색, 바깥은 옅은 배경색
const OUTLINE: f32 = 1.5;
const HALO: f32 = 3.0;
const HALO_ALPHA: f32 = 0.5;
/// 버스 번호와 아이콘 오른쪽 위 모서리 사이 (글자 줄 방향 거리, DBR D073)
const NUMBER_GAP: f32 = 4.0;
/// Qt 글자 상자의 안쪽 여백 (`QGraphicsTextItem` 문서 여백 4px). 원본 `setPos`는 이 상자 기준이다
const TEXT_MARGIN: f32 = 4.0;

/// 원본 pt → 화면 점 (96 DPI)
fn pt(size: f32) -> f32 {
    size * 96.0 / 72.0
}

/// 개수 → 좌표 계산용 수 (정류소·행 수는 몇백 이하)
fn f(n: usize) -> f32 {
    u16::try_from(n).map_or(f32::from(u16::MAX), f32::from)
}

pub use busr_core::judge::type_label;

/// 노선 색 (원본 【2-5】 노선 종류 코드, 색은 DBR D080·D082). 마을버스는 실제 차체처럼 지선 색 (DBR D081)
pub fn route_color(rtype: &str) -> Color32 {
    match rtype {
        "1" => AIRPORT,
        "2" | "4" => BRANCH,
        "3" => TRUNK,
        "5" => CIRCULAR,
        "6" => EXPRESS,
        "7" | "8" => SUBURB,
        "9" => RETIRED,
        _ => OTHER,
    }
}

/// 구간 속도 색 (원본 【4-13】 경계 10·20 km/h, 색은 DBR D050: 라이트·다크에서 3:1 이상).
/// 속도가 없으면(음수) `None`
pub fn speed_color(speed: Option<f64>, dark: bool) -> Option<Color32> {
    let speed = speed.filter(|s| *s >= 0.0)?;
    let [red, yellow, green] = if dark { SPEED_DARK } else { SPEED_LIGHT };
    Some(if speed < 10.0 {
        red
    } else if speed < 20.0 {
        yellow
    } else {
        green
    })
}

/// 배치 (원본 【4-6】 `_calc_layout`): 한 행 정류소 수, 칸 크기, 글자 pt, 정류소 이름 글자 pt, 첫 행 y
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Grid {
    pub per_row: usize,
    pub cell_w: f32,
    pub cell_h: f32,
    pub font: f32,
    pub name: f32,
    pub top: f32,
}

/// 이름 글자가 커진 비율만큼 원·번호·버스 번호도 키운다 (DBR D073, 상한 있음)
impl Grid {
    fn grow(&self) -> f32 {
        self.name / self.font
    }

    fn circle(&self) -> f32 {
        CIRCLE_R * self.grow().min(1.5)
    }

    fn circle_special(&self) -> f32 {
        CIRCLE_R_SPECIAL * self.grow().min(1.4)
    }

    /// 선 굵기는 원이 커진 비율만큼, 정수 픽셀로 (DBR D084)
    fn scaled(&self, width: f32) -> f32 {
        (width * self.circle() / CIRCLE_R).round()
    }

    fn speed_w(&self) -> f32 {
        self.scaled(SPEED_W)
    }

    fn gap_w(&self) -> f32 {
        self.scaled(GAP_W)
    }

    /// 노선 띠: 속도 띠와 남는 노선 띠가 같은 굵기가 되게 속도·틈에서 정한다 (원본 크기 10)
    fn route_w(&self) -> f32 {
        2.0 * self.speed_w() + self.gap_w()
    }

    fn station_stroke(&self) -> f32 {
        self.scaled(STATION_STROKE)
    }

    fn arrow_gap(&self) -> f32 {
        self.scaled(ARROW_GAP)
    }

    /// 정류소 번호 pt
    fn number(&self) -> f32 {
        self.name.min(NUMBER_MAX).max(self.font)
    }

    /// 버스 번호 pt (원본 글자 +4, 이름이 커지면 이름 +2, DBR D073)
    fn bus(&self) -> f32 {
        (self.font + 4.0).max(self.name + 2.0)
    }
}

pub fn grid(n: usize, view_w: f32, view_h: f32) -> Grid {
    let usable_w = view_w.max(MIN_MAP_WIDTH) - PAD_X * 2.0 - 20.0;
    let usable_h = view_h - PAD_Y - 60.0;
    if n == 0 || usable_w <= 0.0 || usable_h <= 0.0 {
        return Grid {
            per_row: STOPS_PER_ROW,
            cell_w: CELL_W,
            cell_h: CELL_H,
            font: 6.0,
            name: 6.0,
            top: PAD_Y,
        };
    }
    // 원본 max(5, int(usable_w // CELL_W)) → 최대 15 → 정류소 수 이하
    let fit = (1..=STOPS_PER_ROW)
        .rev()
        .find(|k| f(*k) * CELL_W <= usable_w)
        .unwrap_or(0);
    let per_row = fit.max(5).min(n);
    let cell_w = usable_w / f(per_row);
    let rows = n.div_ceil(per_row);
    let cell_h = (usable_h / f(rows)).min(cell_w).max(CELL_H);
    let font = if cell_w <= CELL_W {
        6.0
    } else if cell_w >= FONT_CAP {
        10.0
    } else {
        (6.0 + (cell_w - CELL_W) / (FONT_CAP - CELL_W) * 4.0).floor()
    };
    Grid {
        per_row,
        cell_w,
        cell_h,
        font,
        name: font,
        top: PAD_Y,
    }
}

/// 이름이 `size`pt(원본 글자)일 때 줄 간격의 최솟값: 9자 이름의 끝이 윗줄 노선 띠에 닿지 않는 높이 (DBR D130).
/// 글자 상자 높이 1.33em, 한글 0.92em, 뒤의 점 둘 0.5em
fn row_min_h(size: f32) -> f32 {
    let text = pt(size) * (1.33 + f(NAME_CHARS) * 0.92 + 0.5);
    (CIRCLE_R + NAME_GAP + text) / SQRT_2 + SPEED_W + GAP_W / 2.0 + 1.0
}

/// 남는 세로 공간까지 행 간격을 넓히고(원본은 칸 폭 이하), 정류소 이름 글자를 칸에 맞춰 키운다 (DBR D071).
/// 45° 이름은 옆 이름과 `cell_w/√2` 떨어지고, 이름 높이는 `글자 수·글자/√2`라 두 쪽 모두 넘지 않게 한다.
/// 이름을 키우면 첫 행 이름이 지도 위 끝에 닿지 않게 위 여백도 그만큼 둔다 (DBR D073).
pub fn fill(g: Grid, n: usize, view_h: f32) -> Grid {
    let rows = n.div_ceil(g.per_row).max(1);
    let chars = f(NAME_CHARS + 1);
    let cell_h_below = |top: f32| {
        ((view_h - top - 60.0) / f(rows))
            .max(g.cell_h)
            .max(row_min_h(g.font))
    };
    let name_for = |cell_h: f32| {
        let px = (g.cell_w * 0.5).min((cell_h - CIRCLE_R - 12.0) * SQRT_2 / chars);
        (px * 72.0 / 96.0)
            .floor()
            .clamp(g.font, NAME_MAX.max(g.font))
    };
    let name = name_for(cell_h_below(g.top));
    if name <= g.font {
        return Grid {
            cell_h: cell_h_below(g.top),
            ..g
        };
    }
    // 출발 이름(굵게 +1pt)이 가장 높이 올라간다
    let top = (TOP_GAP + pt(name + 1.0) * chars / SQRT_2 + CIRCLE_R_SPECIAL * 1.4).max(g.top);
    let cell_h = cell_h_below(top);
    Grid {
        cell_h,
        name: name_for(cell_h).min(name),
        top,
        ..g
    }
}

/// 정류소 좌표: 뱀 모양, 짝수 행 왼→오·홀수 행 오→왼 (원본 【4-14】 ③)
pub fn coords(n: usize, g: &Grid) -> Vec<Pos2> {
    (0..n)
        .map(|i| {
            let (row, col) = (i / g.per_row, i % g.per_row);
            let col = if row.is_multiple_of(2) {
                col
            } else {
                g.per_row - 1 - col
            };
            pos2(PAD_X + f(col) * g.cell_w, g.top + f(row) * g.cell_h)
        })
        .collect()
}

/// 정류소 사이 선의 띠 하나: `from`→`to` 중심선에서 `normal` 쪽으로 `band[0]`~`band[1]` px
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Line {
    pub from: Pos2,
    pub to: Pos2,
    /// 위쪽(가로 구간) 또는 바깥쪽(세로 구간) 단위 벡터
    pub normal: Vec2,
    pub band: [f32; 2],
    pub color: Color32,
}

impl Line {
    /// 화면 픽셀에 맞춘 띠 사각형 (`origin`은 지도 왼쪽 위)
    fn rect(&self, origin: Vec2, pixels_per_point: f32) -> Rect {
        let snap = |p: Pos2| (p + origin).round_to_pixels(pixels_per_point);
        let (a, b) = (snap(self.from), snap(self.to));
        Rect::from_two_pos(
            a + self.normal * self.band[0],
            b + self.normal * self.band[1],
        )
    }
}

/// 정류소 사이 선 (DBR D073, DBR D080): 노선 색 바탕 띠를 모두 그린 뒤, 속도가 있는 구간은 위쪽(세로 구간은
/// 바깥쪽)을 속도 색으로 덧칠하고 그 안쪽을 `gap`(지도 바탕색)으로 띄운다.
/// 구간 i의 속도는 순번 i+2 (원본 `_speed_color(i + 2)`)
pub fn lines(
    at: &[Pos2],
    g: &Grid,
    speeds: &HashMap<i64, f64>,
    route: Color32,
    dark: bool,
    gap: Color32,
) -> Vec<Line> {
    let (half, speed_w, gap_w) = (g.route_w() / 2.0, g.speed_w(), g.gap_w());
    let segments: Vec<(Pos2, Pos2, Vec2)> = (0..at.len().saturating_sub(1))
        .map(|i| {
            let (a, b) = (at[i], at[i + 1]);
            let row = i / g.per_row;
            if row == (i + 1) / g.per_row {
                (a, b, vec2(0.0, -1.0))
            } else {
                // 행을 넘는 곳은 세로로 내려간다. 짝수 행은 오른쪽 끝, 홀수 행은 왼쪽 끝
                let out = if row.is_multiple_of(2) { 1.0 } else { -1.0 };
                (a, pos2(a.x, b.y), vec2(out, 0.0))
            }
        })
        .collect();
    let line = |(from, to, normal): (Pos2, Pos2, Vec2), band, color| Line {
        from,
        to,
        normal,
        band,
        color,
    };
    let mut out: Vec<Line> = segments
        .iter()
        .map(|&s| line(s, [-half, half], route))
        .collect();
    for (i, &s) in segments.iter().enumerate() {
        let seq = i64::try_from(i + 2).unwrap_or(i64::MAX);
        if let Some(color) = speed_color(speeds.get(&seq).copied(), dark) {
            out.push(line(s, [half - speed_w, half], color));
            out.push(line(s, [half - speed_w - gap_w, half - speed_w], gap));
        }
    }
    out
}

/// 원본 `float(x)` 실패하면 0
fn number(text: &str) -> f32 {
    text.trim().parse().unwrap_or(0.0)
}

fn text<'a>(item: &'a Item, tag: &str) -> &'a str {
    item.get(tag).map_or("", String::as_str)
}

/// 지도에 놓인 버스 (원본 【4-14】 ⑥ `bus_draw_list`)
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placed {
    /// 위치 조회 항목 순서
    pub index: usize,
    pub at: Pos2,
    /// 지난 정류소 위치 (도착 예정 표 정렬)
    pub from: usize,
    pub ratio: f32,
    /// 번호 글자 밀어내기
    pub shift: f32,
}

/// 버스 위치: 지난 정류소와 다음 정류소 사이를 구간 거리 비율로 나누고, 같은 줄에서
/// 번호 글자가 겹치면 오른쪽으로 민다 (원본 【4-14】 ⑥). 정류소를 못 찾은 버스는 뺀다
pub fn place(stations: &[Stop], at: &[Pos2], g: &Grid, buses: &[Item]) -> Vec<Placed> {
    let n = stations.len();
    let mut placed: Vec<Placed> = buses
        .iter()
        .enumerate()
        .filter_map(|(index, bus)| {
            let last = text(bus, "lastStnId");
            let from = stations.iter().position(|s| s.id == last)?;
            let to = if from + 1 < n { from + 1 } else { from };
            let gone = number(text(bus, "sectDist")) * 1000.0;
            let span = number(&stations[to].dist);
            let ratio = if span > 0.0 && to != from {
                (gone / span).min(1.0)
            } else {
                0.0
            };
            let (a, b) = (at[from], at[to]);
            let at = if from / g.per_row == to / g.per_row {
                pos2(a.x + (b.x - a.x) * ratio, a.y)
            } else {
                pos2(a.x, a.y + (b.y - a.y) * ratio)
            };
            Some(Placed {
                index,
                at,
                from,
                ratio,
                shift: 0.0,
            })
        })
        .collect();
    // 원본은 글자 pt 기준, 이름을 키우면 버스 번호도 커지므로 이름 pt 기준 (같으면 원본 그대로)
    let y_step = 12.0 + g.name;
    let sep = 15.0 + (g.name - 6.0) * 3.0;
    // 원본 round()는 반올림이 짝수 쪽이다
    let line = |p: &Placed| (p.at.y / y_step).round_ties_even();
    let mut order: Vec<usize> = (0..placed.len()).collect();
    order.sort_by(|&a, &b| {
        line(&placed[a])
            .total_cmp(&line(&placed[b]))
            .then(placed[a].at.x.total_cmp(&placed[b].at.x))
    });
    let mut prev: Option<(f32, f32)> = None;
    for i in order {
        let key = line(&placed[i]);
        let x = placed[i].at.x;
        let shift = match prev {
            Some((k, px)) if k.total_cmp(&key).is_eq() && x - px < sep => sep - (x - px),
            _ => 0.0,
        };
        placed[i].shift = shift;
        prev = Some((key, x + shift));
    }
    placed
}

/// 정류소 이름: 9자까지, 넘으면 9자 뒤에 ".." (원본 【3-3】 `truncate_name`은 8자·7자, DBR D073)
fn short_name(name: &str) -> String {
    if name.chars().count() <= NAME_CHARS {
        name.to_owned()
    } else {
        name.chars().take(NAME_CHARS).chain("..".chars()).collect()
    }
}

/// 원본 【3-4】 `fmt_bus_no`: "1234사5678" → "서울 1234 사 5678", 그 밖은 "서울 {번호}"
pub fn plate(raw: &str) -> String {
    let digits = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit());
    if let Some((a, b)) = raw.trim().split_once('사')
        && digits(a)
        && digits(b)
    {
        return format!("서울 {a} 사 {b}");
    }
    format!("서울 {raw}")
}

/// 원본 【3-5】 `format_remain_time`
pub fn remain(secs: u64) -> String {
    let (h, m, s) = (secs / 3600, secs % 3600 / 60, secs % 60);
    if h > 0 {
        format!("{h}시간 {m}분 {s}초")
    } else if m > 0 {
        format!("{m}분 {s}초")
    } else {
        format!("{s}초")
    }
}

/// 번호판에서 "서울"을 뺀 번호 (원본 `rpn`)
fn car(bus: &Item) -> String {
    text(bus, "plainNo").replace("서울", "").trim().to_owned()
}

fn is_last(bus: &Item) -> bool {
    text(bus, "islastyn") == "1"
}

fn is_low(bus: &Item) -> bool {
    text(bus, "busType") == "1"
}

/// 말풍선 글 (원본 【4-14】 ⑥ `tip`). 혼잡도 태그는 API 철자 `congetion`
pub fn tip(bus: &Item, rtype: &str, secs: u64) -> String {
    let code = text(bus, "congetion").trim();
    let crowd = if rtype == "6" {
        match code {
            "" | "0" | "99" => String::new(),
            _ => code
                .parse::<i64>()
                .map_or_else(|_| String::new(), |n| format!("잔여{n}석")),
        }
    } else {
        match code {
            "3" => "여유",
            "4" => "보통",
            "5" => "혼잡",
            _ => "",
        }
        .to_owned()
    };
    let mut parts = plate(&car(bus));
    if !crowd.is_empty() {
        parts += "  ";
        parts += &crowd;
    }
    if is_low(bus) {
        parts += "  ( 저상 )";
    }
    if is_last(bus) {
        parts += "  [ 막차 ]";
    }
    format!("{parts}\n종점도착까지 남은 시간 : {}", remain(secs))
}

/// 도착 예정 표에 넣을 버스 (원본 【4-15】): 종점에 가까운 순, 막차는 맨 오른쪽 한 대,
/// 표 너비에 들어가는 만큼. `placed`의 위치들
pub fn arrivals(placed: &[Placed], buses: &[Item], table_w: f32) -> Vec<usize> {
    let mut sorted: Vec<usize> = (0..placed.len()).collect();
    sorted.sort_by(|&a, &b| {
        (placed[b].from, placed[b].ratio)
            .partial_cmp(&(placed[a].from, placed[a].ratio))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let width = if table_w < 200.0 { 700.0 } else { table_w };
    let room = (width - 160.0).max(ARRIVAL_W);
    let max_cols = (1..=64)
        .take_while(|k| f(*k) * ARRIVAL_W <= room)
        .count()
        .max(1);
    let last = sorted
        .iter()
        .copied()
        .find(|&i| is_last(&buses[placed[i].index]));
    let normal = sorted
        .iter()
        .copied()
        .filter(|&i| !is_last(&buses[placed[i].index]));
    match last {
        Some(l) => normal.take(max_cols - 1).chain([l]).collect(),
        None => normal.take(max_cols).collect(),
    }
}

/// 화면 배율에 맞는 아이콘 (DBR D051): 1배면 32px, 그보다 크면 64px (32px를 키우면 번진다, DBR D073)
pub fn icon_index(pixels_per_point: f32) -> usize {
    usize::from(pixels_per_point > 1.0)
}

/// 버스 번호 글자 상자 기준점 (DBR D077, 원본 `(x-2, y-18)`): 정류소 이름(원 바깥 45° 자리)처럼 글자 상자
/// 왼쪽 아래를 아이콘 오른쪽 위 모서리에서 45° 바깥 `NUMBER_GAP` 자리에 두고, 글자 상자 아래 변이
/// 그 모서리에 닿을 때까지(`NUMBER_GAP`·√2) 세로로만 내린다. `h`는 글자 줄 높이
fn number_at(p: Pos2, shift: f32, h: f32) -> Pos2 {
    let corner = p
        + vec2(shift, 0.0)
        + vec2(1.0, -1.0) * (ICON / 2.0 + NUMBER_GAP / SQRT_2)
        + vec2(0.0, NUMBER_GAP * SQRT_2);
    corner - Vec2::splat(h / SQRT_2) - Rot2::from_angle(-FRAC_PI_4) * Vec2::splat(TEXT_MARGIN)
}

/// 노선 하나의 지도 자료
pub struct RouteMap {
    pub route: Route,
    speeds: HashMap<i64, f64>,
    buses: Vec<Item>,
    /// 버스별 종점까지 남은 초 (1초마다 줄어든다, 원본 `_bus_seconds`)
    secs: Vec<u64>,
}

impl RouteMap {
    /// 운행 중인 버스 대수
    pub fn running(&self) -> usize {
        self.buses.len()
    }

    pub fn new(route: Route) -> Self {
        Self {
            route,
            speeds: HashMap::new(),
            buses: Vec::new(),
            secs: Vec::new(),
        }
    }

    /// 원본 `set_sect_speeds`·`update_buses`
    pub fn update(&mut self, speeds: HashMap<i64, f64>, buses: Vec<Item>) {
        self.speeds = speeds;
        self.secs = buses
            .iter()
            .map(|b| text(b, "lastStTm").trim().parse().unwrap_or(0))
            .collect();
        self.buses = buses;
    }

    /// 원본 `_slot_clear_map`: 버스만 지운다
    pub fn clear(&mut self) {
        self.buses.clear();
        self.secs.clear();
    }

    /// 원본 【4-16】 `_tick_countdown`
    pub fn tick(&mut self) {
        for s in &mut self.secs {
            *s = s.saturating_sub(1);
        }
    }
}

/// 버스 아이콘 그림 (일반·저상 × 32·64px)
pub struct Icons {
    bus: [TextureHandle; 2],
    low: [TextureHandle; 2],
}

impl Icons {
    pub fn load(ctx: &egui::Context) -> Self {
        let texture = |name: &str, png: &[u8]| {
            let image = eframe::icon_data::from_png_bytes(png).unwrap_or_default();
            let size = [image.width as usize, image.height as usize];
            let image = egui::ColorImage::from_rgba_unmultiplied(size, &image.rgba);
            ctx.load_texture(name, image, egui::TextureOptions::LINEAR)
        };
        Self {
            bus: [
                texture("bus_32", images::BUS[0]),
                texture("bus_64", images::BUS[1]),
            ],
            low: [
                texture("bus_low_32", images::BUS_LOW[0]),
                texture("bus_low_64", images::BUS_LOW[1]),
            ],
        }
    }
}

/// 굵은 글꼴 (없으면 보통 글꼴로 등록돼 있다, `app::load_fonts`)
pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold".into()))
}

/// 정류소 이름을 `slanted`에 넘길 자리. 글자 크기와 상관없이 글자 상자 왼쪽 아래를 원 바깥 45° 자리에 둔다 (DBR D071·D130).
/// 위에서 세로선이 내려오는 정류소는 상자 왼쪽 끝이 선 밖에 오게 오른쪽으로 민다 (DBR D079)
/// `line_above`: 위에서 세로선이 내려오면 노선 띠 굵기의 반
fn name_origin(p: Pos2, r: f32, h: f32, line_above: Option<f32>) -> Pos2 {
    // `slanted`가 여백을 -45°로 돌려 더하면 가로로 여백·√2 오른쪽이다
    let margin = TEXT_MARGIN * SQRT_2;
    let corner = p + vec2(1.0, -1.0) * (r + NAME_GAP) / SQRT_2;
    let at = corner - Vec2::splat(h / SQRT_2) - vec2(margin, 0.0);
    let left = at.x + margin;
    match line_above.map(|half| p.x + half + NAME_GAP) {
        Some(clear) if left < clear => at + vec2(clear - left, 0.0),
        _ => at,
    }
}

/// 출발·회차·종점 이름 pt: 이름 +1pt에서 1pt씩 줄여 `room`(가장 긴 보통 이름이 올라가는 높이) 안에 드는
/// 가장 큰 크기, 안 되면 원본 글자 크기. `rise(pt)`는 그 크기일 때 원 중심에서 이름 위 끝까지 높이 (DBR D079)
fn special_name_pt(g: &Grid, room: f32, rise: impl Fn(f32) -> f32) -> f32 {
    let mut size = g.name + 1.0;
    while size - 1.0 >= g.font && rise(size) > room {
        size -= 1.0;
    }
    size
}

/// Qt 글자 상자 왼쪽 위 `origin`에 -45° 돌린 글자 (원본 `setRotation(-45)` + `setPos`).
/// `outline`: 글자 둘레에 두를 색 (버스 번호, DBR D073)
fn slanted(
    ui: &Ui,
    origin: Pos2,
    text: &str,
    font: FontId,
    color: Color32,
    outline: Option<Color32>,
) {
    let painter = ui.painter();
    let galley = painter.layout_no_wrap(text.to_owned(), font, color);
    let turn = Rot2::from_angle(-FRAC_PI_4);
    let pos = origin + turn * Vec2::splat(TEXT_MARGIN);
    if let Some(edge) = outline {
        // 여덟 방향으로 밀어 바깥은 옅게, 안쪽은 진하게 배경색으로 먼저 찍는다
        for (dist, color) in [(HALO, edge.gamma_multiply(HALO_ALPHA)), (OUTLINE, edge)] {
            for step in 0..8_u8 {
                let off = Rot2::from_angle(f32::from(step) * FRAC_PI_4) * vec2(dist, 0.0);
                painter.add(
                    TextShape::new(pos + off, Arc::clone(&galley), color)
                        .with_override_text_color(color)
                        .with_angle(-FRAC_PI_4),
                );
            }
        }
    }
    painter.add(TextShape::new(pos, galley, color).with_angle(-FRAC_PI_4));
}

/// 선·↓·정류소 원과 이름 (원본 【4-14】 ④⑤⑦)
fn paint_route(ui: &Ui, map: &RouteMap, layout: &Grid, at: &[Pos2], origin: Vec2) {
    let painter = ui.painter();
    let visuals = ui.visuals();
    let (text_color, weak) = (
        visuals.text_color(),
        visuals
            .weak_text_color()
            .lerp_to_gamma(visuals.text_color(), NAME_TONE),
    );
    let stations = &map.route.stations;
    let n = stations.len();
    let rows = n.div_ceil(layout.per_row);
    let color = route_color(&map.route.rtype);
    let ink = route_ink(color, visuals.panel_fill);
    let ppp = ui.ctx().pixels_per_point();
    let gap = visuals.panel_fill;
    for line in lines(at, layout, &map.speeds, color, visuals.dark_mode, gap) {
        painter.rect_filled(line.rect(origin, ppp), 0.0, line.color);
    }
    // 행을 넘는 곳의 ↓ (원본 【4-14】 ⑦)
    for row in 0..rows - 1 {
        let (y, next) = (
            layout.top + f(row) * layout.cell_h,
            layout.top + f(row + 1) * layout.cell_h,
        );
        // 선(속도 색이 칠해지는 바깥쪽) 밖에 그린다: 선 위에 그리면 같은 색이라 묻힌다.
        // 화살표 중심을 선 중심에서 양쪽 같은 거리에 둔다 (DBR D073)
        let arrow = painter.layout_no_wrap("↓".to_owned(), bold(pt(11.0)), ink);
        let off = layout.route_w() / 2.0 + layout.arrow_gap() + arrow.size().x / 2.0;
        let x = if row.is_multiple_of(2) {
            PAD_X + f(layout.per_row - 1) * layout.cell_w + off
        } else {
            PAD_X - off
        };
        let center = pos2(x, f32::midpoint(y, next)) + origin;
        painter.galley(center - arrow.size() / 2.0, arrow, ink);
    }
    for (i, (stop, spot)) in stations.iter().zip(at).enumerate() {
        let p = *spot + origin;
        let special = if stop.turn {
            Some("회차")
        } else if i == 0 {
            Some("출발")
        } else if i == n - 1 {
            Some("종점")
        } else {
            None
        };
        let (label, label_color, font, r) = if let Some(word) = special {
            // 원본: 흰 원에 노선 색 굵은 글자 (DBR D050 노선 색, 글자는 흰 원에서 4.5:1)
            let r = layout.circle_special();
            painter.circle(p, r, Color32::WHITE, Stroke::new(layout.scaled(2.0), color));
            let label_ink = route_ink(color, Color32::WHITE);
            (
                word.to_owned(),
                label_ink,
                bold(pt(layout.number() + 1.0)),
                r,
            )
        } else {
            // 회차 전후 같은 노선 색 (DBR D073)
            let r = layout.circle();
            // 테두리만 안쪽으로 굵게: 바깥 지름은 2px 때와 같다 (DBR D073)
            let stroke = layout.station_stroke();
            let inner = r - (stroke - 2.0) / 2.0;
            painter.circle(
                p,
                inner,
                visuals.extreme_bg_color,
                Stroke::new(stroke, color),
            );
            let font = FontId::proportional(pt(layout.number()));
            ((i + 1).to_string(), text_color, font, r)
        };
        let name = short_name(&stop.name);
        let line_above =
            (i > 0 && i.is_multiple_of(layout.per_row)).then(|| layout.route_w() / 2.0);
        let place = |font: &FontId| {
            let h = ui.ctx().fonts_mut(|f| f.row_height(font));
            name_origin(p, r, h, line_above)
        };
        let (name_color, name_font) = if special.is_some() {
            let rise = |text: &str, font: &FontId, radius: f32| {
                let width = painter
                    .layout_no_wrap(text.to_owned(), font.clone(), ink)
                    .size()
                    .x;
                let height = ui.ctx().fonts_mut(|f| f.row_height(font));
                let at = name_origin(p, radius, height, None);
                p.y - (at.y - width / SQRT_2)
            };
            // 첫 줄은 위에 원이 없다. 아니면 가장 긴 보통 이름(9글자+..)만큼만 올라간다
            let room = if i < layout.per_row {
                f32::INFINITY
            } else {
                let longest = format!("{}..", "가".repeat(NAME_CHARS));
                let normal = FontId::proportional(pt(layout.name));
                rise(&longest, &normal, layout.circle())
            };
            let size = special_name_pt(layout, room, |s| rise(&name, &bold(pt(s)), r));
            (ink, bold(pt(size)))
        } else {
            (weak, FontId::proportional(pt(layout.name)))
        };
        let name_at = place(&name_font);
        painter.text(p, Align2::CENTER_CENTER, label, font, label_color);
        slanted(ui, name_at, &name, name_font, name_color, None);
    }
}

/// 버스 아이콘·번호·[막차]와 말풍선 (원본 【4-14】 ⑥, 【4-3】; 클릭 고정은 DBR F11)
fn paint_buses(
    ui: &Ui,
    map: &RouteMap,
    icons: &Icons,
    placed: &[Placed],
    layout: &Grid,
    response: &egui::Response,
    pinned: &mut Option<String>,
) {
    let painter = ui.painter();
    let text_color = ui.visuals().text_color();
    let origin = response.rect.min.to_vec2();
    let icon = icon_index(ui.ctx().pixels_per_point());
    let route = &map.route;
    // 버스 번호는 가장 진한 글자를 굵게, 배경색 외곽선을 둘러 흐린 정류소 이름과 가른다 (DBR D073)
    let (number_color, edge) = (ui.visuals().strong_text_color(), ui.visuals().panel_fill);
    let mut hovered = None;
    let hover_at = response.hover_pos();
    for b in placed {
        let bus = &map.buses[b.index];
        let p = b.at + origin;
        // 화면 픽셀에 맞춰야 아이콘(저상 글자)이 번지지 않는다
        let rect = Rect::from_center_size(p, Vec2::splat(ICON))
            .round_to_pixels(ui.ctx().pixels_per_point());
        let texture = if is_low(bus) {
            &icons.low[icon]
        } else {
            &icons.bus[icon]
        };
        painter.image(
            texture.id(),
            rect,
            Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
            Color32::WHITE,
        );
        let font = bold(pt(layout.bus()));
        let h = ui.ctx().fonts_mut(|f| f.row_height(&font));
        slanted(
            ui,
            number_at(p, b.shift, h),
            &car(bus),
            font,
            number_color,
            Some(edge),
        );
        if is_last(bus) {
            painter.text(
                pos2(p.x - 18.0 + b.shift + TEXT_MARGIN, p.y + 7.0 + TEXT_MARGIN),
                Align2::LEFT_TOP,
                "[막차]",
                bold(pt(layout.bus() - 1.0)),
                text_color,
            );
        }
        if hover_at.is_some_and(|q| rect.contains(q)) {
            hovered = Some(*b);
        }
    }
    if response.clicked() {
        *pinned = hovered.map(|b| text(&map.buses[b.index], "vehId").to_owned());
    }
    if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        *pinned = None;
    }
    let bubble = |id: &str, b: &Placed, at: Pos2| {
        let words = tip(&map.buses[b.index], &route.rtype, map.secs[b.index]);
        egui::Area::new(Id::unique(("bus_tip", id)))
            .order(egui::Order::Tooltip)
            .fixed_pos(at + vec2(12.0, 12.0))
            .interactable(false)
            .show(ui.ctx(), |ui| {
                // 줄을 접지 않는다: 올린 말풍선도 고정 말풍선과 같은 모양으로
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.add(egui::Label::new(words).extend());
                });
            });
    };
    let pinned_bus = pinned.as_ref().and_then(|id| {
        placed
            .iter()
            .find(|b| text(&map.buses[b.index], "vehId") == id)
    });
    if let Some(b) = pinned_bus {
        bubble("pinned", b, b.at + origin);
    }
    if let (Some(b), Some(q)) = (hovered, hover_at)
        && pinned_bus.is_none_or(|p| p.index != b.index)
    {
        bubble("hover", &b, q);
    }
}

/// 노선 지도와 도착 예정 표를 그린다. `pinned`: 클릭해 고정한 말풍선의 차량 ID
pub fn show(ui: &mut Ui, map: &RouteMap, icons: &Icons, pinned: &mut Option<String>) {
    let text_color = ui.visuals().text_color();
    let route = &map.route;
    let stations = &route.stations;
    let n = stations.len();
    let view = ui.available_size();
    // 도착 예정 표는 OS 텍스트 크기만큼 커진다 (DBR D090)
    let map_h = (view.y - TABLE_H * crate::app::text_k(ui)).max(CELL_H);
    let layout = fill(grid(n, view.x, map_h), n, map_h);
    let rows = n.div_ceil(layout.per_row).max(1);
    let total_w = PAD_X * 2.0 + f(layout.per_row - 1) * layout.cell_w + 20.0;
    let total_h = if n == 0 {
        200.0
    } else {
        layout.top + f(rows - 1) * layout.cell_h + 60.0
    };
    let at = coords(n, &layout);
    let placed = place(stations, &at, &layout, &map.buses);
    egui::ScrollArea::both()
        .id_salt("route_map")
        .max_height(map_h)
        .auto_shrink(false)
        .show(ui, |ui| {
            // 지도 밖 빈 곳을 눌러도 말풍선이 닫히게 보이는 영역 전체를 받는다
            let size = vec2(total_w, total_h).max(ui.available_size());
            let (response, painter) = ui.allocate_painter(size, Sense::click());
            let origin = response.rect.min.to_vec2();
            if n == 0 {
                painter.text(
                    pos2(total_w / 2.0, 110.0 + TEXT_MARGIN) + origin,
                    Align2::CENTER_TOP,
                    "정류소 정보가 없습니다.",
                    FontId::proportional(pt(11.0)),
                    text_color,
                );
                return;
            }
            paint_route(ui, map, &layout, &at, origin);
            paint_buses(ui, map, icons, &placed, &layout, &response, pinned);
        });
    arrival_table(ui, map, &placed);
}

/// 지도 머리 줄 (DBR D076·D085): 노선 색 막대, 큰 노선 이름과 종류 배지, 같은 줄에 기점·종점과 굵은 숫자 정보
pub fn header(ui: &mut Ui, map: &RouteMap) {
    let route = &map.route;
    let color = route_color(&route.rtype);
    let text = ui.visuals().text_color();
    let weak = ui.visuals().weak_text_color();
    let (bar, _) = ui.allocate_exact_size(vec2(5.0, HEADER_H), Sense::hover());
    ui.painter().rect_filled(bar, 2.5, color);
    // 한 줄: 이름 · 종류 배지 · 기점·종점 · 정류소·길이·운행 대수 (DBR D085)
    ui.label(RichText::new(&route.name).font(bold(pt(16.5))).color(text));
    badge(ui, type_label(&route.rtype), color);
    ui.add_space(8.0);
    let info = |parts: &[(&str, bool)]| {
        let mut job = egui::text::LayoutJob::default();
        for (s, strong) in parts {
            let (font, color) = if *strong {
                (bold(pt(13.0)), text)
            } else {
                (FontId::proportional(pt(10.0)), weak)
            };
            job.append(s, 0.0, egui::TextFormat::simple(font, color));
        }
        job
    };
    let length = if route.length.is_empty() {
        "?"
    } else {
        &route.length
    };
    let (stops, buses) = (
        route.stations.len().to_string(),
        map.buses.len().to_string(),
    );
    // 좁으면 짧은 글
    let numbers = |dot: &str, length_tag: &str, bus_tag: &str| {
        info(&[
            ("정류소 ", false),
            (&stops, true),
            ("개", false),
            (dot, false),
            (length_tag, false),
            (length, true),
            (" km", false),
            (dot, false),
            (&buses, true),
            (bus_tag, false),
        ])
    };
    let lay = |ui: &Ui, job| ui.fonts_mut(|f| f.layout_job(job));
    let mut tail = lay(ui, numbers("   ·   ", "노선 길이 ", "대 운행 중"));
    if !route.start.is_empty() && !route.end.is_empty() {
        let ends = info(&[(&route.start, true), ("  ↔  ", true), (&route.end, true)]);
        let mut dot = lay(ui, info(&[("   ·   ", false)]));
        let room = ui.available_width();
        if lay(ui, ends.clone()).size().x + dot.size().x + tail.size().x > room {
            dot = lay(ui, info(&[("  ·  ", false)]));
            tail = lay(ui, numbers("  ·  ", "", "대"));
        }
        // 그래도 좁으면 이름 쪽을 줄여 숫자는 늘 다 보인다. 줄인 이름은 마우스를 올리면 다 나온다
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.scope(|ui| {
            ui.set_max_width((room - dot.size().x - tail.size().x).max(0.0));
            ui.add(egui::Label::new(ends).truncate());
        });
        ui.label(dot);
    }
    ui.label(tail);
}

fn rgb(c: Color32) -> theme::Rgb {
    theme::Rgb::new(c.r(), c.g(), c.b())
}

/// 노선 색 글자: `bg` 위에서 4.5:1이 될 때까지 노선 색을 검정(밝은 바탕)이나 흰색(어두운 바탕) 쪽으로 옮긴다.
/// 선·원은 노선 색 그대로 두고 글자만 바꾼다
fn route_ink(color: Color32, bg: Color32) -> Color32 {
    let contrast = |c: Color32| theme::ratio(rgb(c), rgb(bg));
    let toward = if contrast(Color32::BLACK) >= contrast(Color32::WHITE) {
        Color32::BLACK
    } else {
        Color32::WHITE
    };
    (0..=20)
        .map(|k| color.lerp_to_gamma(toward, f(k) / 20.0))
        .find(|c| contrast(*c) >= 4.5)
        .unwrap_or(toward)
}

/// 노선 종류 배지: 노선 색 알약에 흰 굵은 글자. 흰 글자가 4.5:1이 되도록 바탕만 어둡게 한다
fn badge(ui: &mut Ui, word: &str, color: Color32) {
    let fill = (0..=10)
        .map(|k| color.lerp_to_gamma(Color32::BLACK, f(k) / 10.0))
        .find(|c| theme::ratio(rgb(Color32::WHITE), rgb(*c)) >= 4.5)
        .unwrap_or(Color32::BLACK);
    let galley = ui
        .painter()
        .layout_no_wrap(word.to_owned(), bold(pt(10.0)), Color32::WHITE);
    let size = galley.size() + vec2(16.0, 6.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter().rect_filled(rect, size.y / 2.0, fill);
    ui.painter()
        .galley(rect.center() - galley.size() / 2.0, galley, Color32::WHITE);
}

/// 종점 도착 예정 표 (원본 【4-15】, 글자는 9pt 이상, DBR F11)
fn arrival_table(ui: &mut Ui, map: &RouteMap, placed: &[Placed]) {
    // 열 수는 100% 기준 폭으로 세고, 그리는 폭은 텍스트 크기만큼 키운다 (DBR D090)
    let k = crate::app::text_k(ui);
    let cols = arrivals(placed, &map.buses, ui.available_width() / k);
    ui.allocate_ui(vec2(ui.available_width(), TABLE_H * k), |ui| {
        if cols.is_empty() {
            return;
        }
        // 머리글 줄(버스 번호)과 남은 시간 줄, 열 사이 선 (DBR D073)
        ui.spacing_mut().item_spacing.y = 0.0;
        let widths: Vec<f32> = std::iter::once(160.0 * k)
            .chain(cols.iter().map(|_| ARRIVAL_W * k))
            .collect();
        let head = std::iter::once(crate::app::bold("종점 도착 예정 버스 번호"))
            .chain(cols.iter().map(|&i| {
                let bus = &map.buses[placed[i].index];
                let name = if is_last(bus) {
                    format!("{} (막차)", car(bus))
                } else {
                    car(bus)
                };
                crate::app::bold(name)
            }))
            .collect();
        crate::app::table_row(ui, 26.0 * k, &widths, head, true, false);
        let times = std::iter::once(crate::app::bold("종점 도착까지 남은 시간"))
            .chain(
                cols.iter()
                    .map(|&i| RichText::new(remain(map.secs[placed[i].index]))),
            )
            .collect();
        crate::app::table_row(ui, 26.0 * k, &widths, times, false, false);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 기준값의 정류소: S0..S39, 구간 거리 300 + (i*37)%200 m (첫 정류소는 빈 값)
    fn stations() -> Vec<Stop> {
        (0..40)
            .map(|i: u64| Stop {
                seq: i + 1,
                name: format!("정류소{i}"),
                id: format!("S{i}"),
                dist: if i == 0 {
                    String::new()
                } else {
                    (300 + (i * 37) % 200).to_string()
                },
                ..Stop::default()
            })
            .collect()
    }

    fn bus(last: &str, sect: &str) -> Item {
        [("lastStnId", last), ("sectDist", sect)]
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .collect()
    }

    fn buses() -> Vec<Item> {
        [
            ("S3", "0.15"),
            ("S3", "0.2"),
            ("S14", "0.1"),
            ("S39", "0.3"),
            ("S20", "0.5"),
            ("X", "0.1"),
            ("S4", "abc"),
            ("S16", "0.05"),
        ]
        .into_iter()
        .map(|(l, s)| bus(l, s))
        .collect()
    }

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    #[test]
    fn map_layout_is_a_snake_of_15_per_row() {
        // 원본 【4-6】 기준값: tools 없이 원본 식을 파이썬으로 돌린 값 (넓은 창 1000x600)
        let g = grid(40, 1000.0, 600.0);
        assert_eq!(g.per_row, 15);
        assert!(near(g.cell_w, 58.0) && near(g.cell_h, 70.0) && near(g.font, 6.0));
        let at = coords(40, &g);
        let expect = [
            (0, 55.0, 110.0),
            (1, 113.0, 110.0),
            (14, 867.0, 110.0),
            (15, 867.0, 180.0),
            (29, 55.0, 180.0),
            (30, 55.0, 250.0),
            (39, 577.0, 250.0),
        ];
        for (i, x, y) in expect {
            assert!(near(at[i].x, x) && near(at[i].y, y), "{i}: {:?}", at[i]);
        }
        // 짝수 행은 왼→오, 홀수 행은 오→왼
        assert!(at[0].x < at[1].x && at[15].x > at[16].x && at[30].x < at[31].x);
        // 좁은 창 (420x300 → 최소 600 폭)
        let g = grid(40, 420.0, 300.0);
        assert_eq!(g.per_row, 11);
        assert!(near(g.cell_w, 42.727_272));
        let at = coords(40, &g);
        assert!(near(at[14].x, 354.090_9) && near(at[39].x, 225.909_09) && near(at[39].y, 320.0));
    }

    #[test]
    fn map_fill_uses_spare_height_and_grows_names() {
        // 1000x600, 40개 → 3행: 원본은 칸 폭(58) 이하로 묶여 70. 이름을 키우니 위 여백을 늘리고
        // 남는 높이를 3행에 나눈다
        let g = fill(grid(40, 1000.0, 600.0), 40, 600.0);
        assert!(g.top > PAD_Y && near(g.cell_h, (600.0 - g.top - 60.0) / 3.0));
        assert!(g.cell_h > 70.0 && near(g.font, 6.0));
        // 이름: 위 여백 148.8 → 행 130.4 → min(58·0.5, (130.4-20)·√2/10 ≈ 15.6px) → 11pt
        assert!(near(g.name, 11.0));
        // 첫 행에서 가장 높은 이름(출발, 굵게 +1pt, 10글자 폭)도 맨 위 여백 아래
        assert!(g.top - pt(g.name + 1.0) * 10.0 / SQRT_2 - g.circle_special() >= TOP_GAP);
        // 원·번호·버스 번호도 커지되 상한
        assert!(g.circle() > CIRCLE_R && g.circle() <= CIRCLE_R * 1.5);
        assert!(near(g.number(), NUMBER_MAX) && near(g.bus(), 13.0));
        // 높이가 모자라면 이름 끝이 윗줄에 닿지 않을 만큼만 넓힌다 (좁은 창, DBR D130)
        let narrow = grid(40, 420.0, 300.0);
        let cell_h = row_min_h(narrow.font);
        assert!(cell_h > 70.0 && cell_h < 73.0, "{cell_h}");
        assert_eq!(fill(narrow, 40, 300.0), Grid { cell_h, ..narrow });
        // 88개(6행)·높이 900: 행 간격이 늘고 이름 글자는 원본 글자와 상한 사이
        let g = fill(grid(88, 1000.0, 900.0), 88, 900.0);
        assert!(g.cell_h > 70.0 && g.name >= g.font && g.name <= NAME_MAX);
    }

    #[test]
    fn map_line_widths_grow_with_circles() {
        // 원본 크기(좁은 창)는 지금 값 그대로: 띠 10 = 속도 4 + 틈 2 + 노선 4, 테두리 3, ↓ 간격 4
        let base = grid(40, 420.0, 300.0);
        let widths = |g: &Grid| {
            [
                g.route_w(),
                g.speed_w(),
                g.gap_w(),
                g.station_stroke(),
                g.arrow_gap(),
            ]
        };
        assert_eq!(widths(&base), [10.0, 4.0, 2.0, 3.0, 4.0]);
        // 창이 커지면 원이 커진 비율만큼 굵어진다 (DBR D084)
        for (n, w, h) in [
            (40, 1000.0, 600.0),
            (88, 1000.0, 900.0),
            (20, 1600.0, 1000.0),
        ] {
            let g = fill(grid(n, w, h), n, h);
            let all = widths(&g);
            assert!(all.iter().all(|v| v.fract() == 0.0), "정수 픽셀 {all:?}");
            assert!(
                all.iter().zip(widths(&base)).all(|(v, b)| *v >= b),
                "{all:?}"
            );
            // 속도 띠와 남는 노선 띠가 같은 굵기, 띠는 원 지름보다 가늘다
            assert!(near(g.route_w(), 2.0 * g.speed_w() + g.gap_w()));
            assert!(g.route_w() < 2.0 * g.circle(), "{all:?} 원 {}", g.circle());
        }
        let big = fill(grid(40, 1000.0, 600.0), 40, 600.0);
        assert!(big.route_w() > 10.0, "{:?}", widths(&big));
    }

    /// (항목 순서, x, y, 지난 정류소, 비율, 밀어내기)
    type Expect = (usize, f32, f32, usize, f32, f32);

    #[test]
    fn map_buses_interpolate_and_push_apart_like_original() {
        // (항목 순서, x, y, 지난 정류소, 비율, 밀어내기) — 원본 【4-14】 ⑥ 파이썬 기준값
        let cases: [(f32, f32, &[Expect]); 2] = [
            (
                1000.0,
                600.0,
                &[
                    (0, 248.419_64, 110.0, 3, 0.334_821, 0.0),
                    (1, 254.892_86, 110.0, 3, 0.446_429, 8.526_786),
                    (2, 867.0, 125.384_61, 14, 0.219_78, 0.0),
                    (3, 577.0, 250.0, 39, 0.0, 0.0),
                    (4, 519.0, 180.0, 20, 1.0, 0.0),
                    (6, 287.0, 110.0, 4, 0.0, 0.0),
                    (7, 800.185_4, 180.0, 16, 0.151_976, 0.0),
                ],
            ),
            (
                420.0,
                300.0,
                &[
                    (0, 197.487_83, 110.0, 3, 0.334_821, 0.0),
                    (1, 202.256_5, 110.0, 3, 0.446_429, 10.231_331),
                    (2, 344.700_3, 180.0, 14, 0.219_78, 0.0),
                    (3, 225.909_09, 320.0, 39, 0.0, 0.0),
                    (4, 55.0, 180.0, 20, 1.0, 0.0),
                    (6, 225.909_09, 110.0, 4, 0.0, 1.578_734),
                    (7, 262.142_86, 180.0, 16, 0.151_976, 0.0),
                ],
            ),
        ];
        let st = stations();
        for (w, h, expect) in cases {
            let g = grid(40, w, h);
            let placed = place(&st, &coords(40, &g), &g, &buses());
            assert_eq!(placed.len(), expect.len(), "정류소 없는 버스(X)는 빠진다");
            for (p, &(index, x, y, from, ratio, shift)) in placed.iter().zip(expect) {
                assert_eq!((p.index, p.from), (index, from));
                assert!(
                    near(p.at.x, x)
                        && near(p.at.y, y)
                        && near(p.ratio, ratio)
                        && near(p.shift, shift),
                    "{w}: {p:?}"
                );
            }
        }
    }

    #[test]
    fn map_lines_put_speed_on_upper_half() {
        let g = grid(40, 1000.0, 600.0);
        let at = coords(40, &g);
        let route = route_color("3");
        // 구간 0(순번 2) 빠름, 구간 1 정보 없음(-1), 구간 14(행 넘김, 순번 16) 느림
        let speeds = HashMap::from([(2, 25.0), (3, -1.0), (16, 5.0)]);
        let gap = Color32::from_rgb(0xF0, 0xF0, 0xF0);
        let all = lines(&at, &g, &speeds, route, false, gap);
        assert_eq!(all.len(), 39 + 2 * 2, "속도 있는 두 구간만 속도·틈 띠");
        // 바탕 띠 39개가 먼저, 모두 같은 노선 색 10px (회차 전후 같음)
        for l in &all[..39] {
            assert_eq!((l.color, l.band), (route, [-5.0, 5.0]));
        }
        assert_eq!((all[0].from, all[0].to), (at[0], at[1]));
        // 구간 0(가로): 위쪽 4px 초록, 그 아래 2px 바탕색 틈, 남는 노선 색 4px
        assert_eq!(all[39].normal, vec2(0.0, -1.0));
        assert_eq!(all[39].band, [1.0, 5.0]);
        assert_eq!(all[39].color, speed_color(Some(25.0), false).expect("초록"));
        assert_eq!((all[40].band, all[40].color), ([-1.0, 1.0], gap));
        // 구간 14: 짝수 행 끝은 세로로 내려가고, 속도는 바깥쪽(오른쪽)
        assert_eq!(
            (all[41].from, all[41].to),
            (at[14], pos2(at[14].x, at[15].y))
        );
        assert_eq!(all[41].normal, vec2(1.0, 0.0));
        assert_eq!(all[41].color, speed_color(Some(5.0), false).expect("빨강"));
        // 구간 1(정보 없음)은 바탕 띠만
        assert!(!all[39..].iter().any(|l| l.from == at[1]));
        // 화면 픽셀에 맞춘 사각형: 가로 구간 바탕 10px, 속도 4px가 맨 위, 틈 2px가 중심선에 걸침
        let base = all[0].rect(Vec2::ZERO, 1.0);
        let speed = all[39].rect(Vec2::ZERO, 1.0);
        let gap_rect = all[40].rect(Vec2::ZERO, 1.0);
        assert_eq!((base.height(), speed.height()), (10.0, 4.0));
        assert_eq!((speed.top(), speed.bottom()), (base.top(), gap_rect.top()));
        assert_eq!(gap_rect.bottom(), base.center().y + 1.0);
    }

    #[test]
    fn map_colors_match_original_rules() {
        // 원본 【4-13】 경계: 10 미만 빨강, 20 미만 노랑, 그 이상 초록, 음수는 없음
        for dark in [false, true] {
            let c = |s| speed_color(Some(s), dark);
            assert_eq!(c(0.0), c(9.99));
            assert_ne!(c(9.99), c(10.0));
            assert_eq!(c(10.0), c(19.99));
            assert_ne!(c(19.99), c(20.0));
            assert_eq!(c(20.0), c(80.0));
            assert_eq!(c(-1.0), None);
            assert_eq!(speed_color(None, dark), None);
        }
        assert_eq!(route_color("3"), TRUNK);
        assert_eq!(route_color("?"), route_color("0"));
    }

    #[test]
    fn map_route_colors_show_on_both_themes() {
        // 모든 노선 종류 선은 라이트·다크 지도 바탕 모두에서 3:1 이상 (DBR D080·D082), 마을은 지선 색 (DBR D081)
        use crate::theme::{self, System};
        for system in [&System::LIGHT, &System::DARK] {
            let bg = theme::derive(system, false).surface;
            let all = [
                ("1", AIRPORT),
                ("2", BRANCH),
                ("3", TRUNK),
                ("4", BRANCH),
                ("5", CIRCULAR),
                ("6", EXPRESS),
                ("7", SUBURB),
                ("8", SUBURB),
                ("9", RETIRED),
                ("0", OTHER),
            ];
            for (rtype, color) in all {
                assert_eq!(route_color(rtype), color);
                let ratio = theme::ratio(rgb(color), bg);
                assert!(ratio >= 3.0, "{rtype}: {ratio}");
            }
        }
    }

    #[test]
    fn map_names_read_well_but_differ_from_bus_numbers() {
        // 이름(흐린 글자와 본문 글자의 중간)은 배경에서 4.5:1 이상, 버스 번호(본문 글자)와는 밝기가 다르다
        use crate::theme::{self, Rgb, System};
        for system in [&System::LIGHT, &System::DARK] {
            let c = theme::derive(system, false);
            let rgb = |c: Rgb| Color32::from_rgb(c.r, c.g, c.b);
            let name = rgb(c.muted).lerp_to_gamma(rgb(c.text), NAME_TONE);
            let name = Rgb {
                r: name.r(),
                g: name.g(),
                b: name.b(),
            };
            let ratio = theme::ratio(name, c.surface);
            assert!(ratio >= 4.5, "{ratio}");
            assert!(theme::ratio(name, c.text) >= 1.5, "{name:?}");
        }
    }

    #[test]
    fn map_names_keep_place_and_clear_speed_band() {
        // 창 크기·정류소 수가 달라 글자 크기가 바뀌어도 이름 상자 왼쪽 아래는
        // 원 바깥 45°로 같은 거리이고 노선 띠에서 2px 넘게 떨어진다
        let mut sizes = Vec::new();
        for n in [20, 54, 77, 91, 113] {
            for (w, h) in [
                (620.0, 500.0),
                (790.0, 750.0),
                (1300.0, 640.0),
                (1450.0, 800.0),
            ] {
                let g = fill(grid(n, w, h), n, h);
                sizes.push(g.name > g.font);
                let p = pos2(100.0, 300.0);
                let text_h = pt(g.name) * 1.33;
                for r in [g.circle(), g.circle_special()] {
                    let at = name_origin(p, r, text_h, None);
                    let corner =
                        at + vec2(TEXT_MARGIN * SQRT_2, 0.0) + Vec2::splat(text_h / SQRT_2);
                    let off = corner - p;
                    assert!(
                        near(off.x, -off.y) && near(off.x, (r + NAME_GAP) / SQRT_2),
                        "{off:?}"
                    );
                    assert!(-off.y > g.route_w() / 2.0 + 2.0, "{off:?} {g:?}");
                }
                // 9글자+.. (한글 0.92em, 점 둘 0.5em) 이름의 끝도 윗줄 노선 띠에 안 닿는다
                let width = pt(g.name) * (f(NAME_CHARS) * 0.92 + 0.5);
                let rise = (g.circle() + NAME_GAP + text_h + width) / SQRT_2;
                assert!(rise < g.cell_h - g.route_w() / 2.0, "{rise} {g:?}");
            }
        }
        // 글자를 키운 화면과 원본 크기인 화면이 모두 들어 있어야 시험이 된다
        assert!(sizes.contains(&true) && sizes.contains(&false));
    }

    #[test]
    fn map_name_clears_line_from_row_above() {
        // 위에서 세로선이 내려오는 정류소: 45° 이름 상자 왼쪽 끝이 선 밖
        let p = pos2(100.0, 300.0);
        for (r, h) in [(8.0, 10.0), (12.0, 18.0)] {
            let at = name_origin(p, r, h, Some(5.0));
            assert!(at.x + TEXT_MARGIN * SQRT_2 >= p.x + 5.0, "{at:?}");
            // 세로선이 없으면 자리 그대로 (DBR D071)
            let plain = name_origin(p, r, h, None);
            assert!(near(plain.y, at.y) && plain.x <= at.x);
        }
        let plain = name_origin(p, 12.0, 18.0, None);
        // 세로선이 없으면 상자 왼쪽 아래가 원 바깥 45° 자리
        let left = plain.x + TEXT_MARGIN * SQRT_2;
        let corner = p + vec2(1.0, -1.0) * (12.0 + NAME_GAP) / SQRT_2;
        assert!(near(left, corner.x - 18.0 / SQRT_2));
    }

    #[test]
    fn map_special_name_shrinks_to_clear_row_above() {
        // 1020(54개)을 1366 창의 지도 칸(780x750)에: 굵고 큰 종점 이름이 윗줄 원에 닿지 않을 때까지 줄인다
        let g = fill(grid(54, 780.0, 750.0), 54, 750.0);
        let room = g.cell_h - g.circle() - TEXT_MARGIN;
        // 11글자(9글자+..)를 글자 폭 1em으로 어림한 높이
        let rise = |size: f32| (g.circle_special() + 1.0 + (11.0 + 1.3) * pt(size)) / SQRT_2;
        let size = special_name_pt(&g, room, rise);
        assert!(rise(size) <= room || near(size, g.font), "{size} {room}");
        assert!(size < g.name + 1.0);
        // 자리가 넉넉하면(첫 줄) 원래대로 이름 +1pt
        assert!(near(special_name_pt(&g, f32::INFINITY, rise), g.name + 1.0));
    }

    #[test]
    fn map_header_keeps_one_line_and_fits() {
        // 기점·종점 이름이 길고 자리가 좁아도 한 줄이고 밖으로 넘치지 않는다. 넓으면 이름이 다 보인다
        let width = |start: &str, room: f32| {
            let mut map = RouteMap::new(Route::default());
            map.route.start = start.into();
            map.route.end = "중앙보훈병원역.보훈교육연구원.종합운동장".into();
            let ctx = egui::Context::default();
            let mut used = Vec2::ZERO;
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                ui.set_max_width(room);
                used = ui.horizontal(|ui| header(ui, &map)).response.rect.size();
            });
            out.textures_delta.clear();
            assert!(used.y <= HEADER_H + 1.0, "{room}: {used:?}");
            used.x
        };
        let long = "외발산동기점.강서공영차고지.방화동";
        for room in [500.0, 600.0, 800.0] {
            assert!(width(long, room) <= room + 0.5, "{room}");
        }
        assert!(width(long, 3000.0) > width("정릉", 3000.0));
    }

    #[test]
    fn map_route_text_reads_on_every_background() {
        // 출발·회차·종점 글자와 ↓: 지도 바탕(라이트·다크)과 흰 원 위에서 모두 4.5:1 이상
        use crate::theme::{self, System};
        let backgrounds = [System::LIGHT, System::DARK]
            .iter()
            .map(|s| theme::derive(s, false).surface)
            .map(|c| Color32::from_rgb(c.r, c.g, c.b))
            .chain([Color32::WHITE]);
        for bg in backgrounds {
            for rtype in ["0", "1", "2", "3", "4", "5", "6", "7", "9"] {
                let ink = route_ink(route_color(rtype), bg);
                let ratio = theme::ratio(rgb(ink), rgb(bg));
                assert!(ratio >= 4.5, "{rtype} on {bg:?}: {ratio}");
            }
        }
        // 이미 읽히는 색은 그대로 (다크 바탕의 순환)
        let dark = theme::derive(&System::DARK, false).surface;
        let dark = Color32::from_rgb(dark.r, dark.g, dark.b);
        assert_eq!(route_ink(CIRCULAR, dark), CIRCULAR);
    }

    #[test]
    fn map_bus_number_clears_icon() {
        // 글자 상자 왼쪽 아래는 아이콘 모서리 45° 바깥 NUMBER_GAP에서 세로로만 NUMBER_GAP·√2 내린 자리,
        // 시프트가 없으면 아래 변이 모서리에 닿기만 하고 아이콘을 덮지 않는다
        for shift in [0.0, 12.5] {
            let (p, h) = (pos2(100.0, 200.0), 20.0);
            let at =
                number_at(p, shift, h) + Rot2::from_angle(-FRAC_PI_4) * Vec2::splat(TEXT_MARGIN);
            let corner = at + Vec2::splat(h / SQRT_2);
            let d = NUMBER_GAP / SQRT_2;
            let expect = pos2(p.x + shift + ICON / 2.0 + d, p.y - ICON / 2.0 - d + 2.0 * d);
            assert!(corner.distance(expect) < 1e-3, "{corner:?}");
            // 글자 상자(왼쪽 변 x - y 이상, 아래 변 x + y 이하) 안에 아이콘 점이 없다
            for k in 0..=32_u8 {
                let t = f32::from(k) - 16.0;
                for q in [pos2(p.x + t, p.y - 16.0), pos2(p.x + 16.0, p.y + t)] {
                    let inside = q.x - q.y > corner.x - corner.y + 1e-3
                        && q.x + q.y < corner.x + corner.y - 1e-3;
                    assert!(!inside, "{q:?}");
                }
            }
        }
    }

    #[test]
    fn map_icon_follows_screen_scale() {
        assert_eq!(icon_index(1.0), 0);
        assert_eq!(icon_index(1.25), 1);
        assert_eq!(icon_index(2.0), 1);
        assert_eq!(images::BUS.len(), 2);
    }

    #[test]
    fn map_texts_match_original_formats() {
        assert_eq!(plate("1234사5678"), "서울 1234 사 5678");
        assert_eq!(plate("74사1234"), "서울 74 사 1234");
        assert_eq!(plate("1234"), "서울 1234");
        assert_eq!(remain(3661), "1시간 1분 1초");
        assert_eq!(remain(125), "2분 5초");
        assert_eq!(remain(45), "45초");
        assert_eq!(short_name("정릉4동주민센터.경국사"), "정릉4동주민센터...");
        assert_eq!(short_name("정릉4동주민센터."), "정릉4동주민센터.");
        assert_eq!(short_name("고려대앞"), "고려대앞");
        let mut b = bus("S1", "0");
        for (k, v) in [
            ("plainNo", "서울74사1234"),
            ("congetion", "5"),
            ("busType", "1"),
            ("islastyn", "1"),
        ] {
            b.insert(k.into(), v.into());
        }
        assert_eq!(
            tip(&b, "3", 125),
            "서울 74 사 1234  혼잡  ( 저상 )  [ 막차 ]\n종점도착까지 남은 시간 : 2분 5초"
        );
        b.insert("congetion".into(), "12".into());
        assert!(tip(&b, "6", 0).starts_with("서울 74 사 1234  잔여12석"));
        b.insert("congetion".into(), "99".into());
        assert!(tip(&b, "6", 0).starts_with("서울 74 사 1234  ( 저상 )"));
    }

    #[test]
    fn map_arrivals_put_nearest_first_and_last_bus_at_end() {
        let st = stations();
        let g = grid(40, 1000.0, 600.0);
        let mut list = buses();
        list[0].insert("islastyn".into(), "1".into());
        let placed = place(&st, &coords(40, &g), &g, &list);
        // 표 너비 160 + 4칸 → 버스 4칸: 정류소 39, 20, 16 다음 막차(항목 0)
        let cols = arrivals(&placed, &list, 160.0 + 4.0 * ARRIVAL_W);
        let order: Vec<usize> = cols.iter().map(|&i| placed[i].index).collect();
        assert_eq!(order, [3, 4, 7, 0]);
        let mut tick = RouteMap::new(Route::default());
        tick.update(
            HashMap::new(),
            vec![[("lastStTm".to_owned(), "2".to_owned())].into()],
        );
        tick.tick();
        tick.tick();
        tick.tick();
        assert_eq!(tick.secs, [0]);
    }
}
