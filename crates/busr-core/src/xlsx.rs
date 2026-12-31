//! 엑셀 읽기·쓰기 (`read_data_sheets`, `format_route_sheet`는 대진여객운행분석기 v2.4와 같다).

use std::collections::HashMap;
use std::fmt;
use std::fs::File;
use std::io::Read;
use std::path::Path;

use calamine::{Data, Range, Reader, Xlsx, XlsxError, open_workbook};
use chrono::{Datelike, NaiveDate, NaiveDateTime, NaiveTime};
use quick_xml::XmlVersion;
use quick_xml::events::Event;
use rust_xlsxwriter::{
    ConditionalFormatFormula, Format, FormatAlign, FormatBorder, FormatPattern, FormatUnderline,
    Formula, IgnoreError, Url, Workbook,
};
use zip::ZipArchive;
use zip::result::ZipError;

use crate::analyze::{Analysis, Cell, Form, NO_END, NO_START, Part, RouteSheet, Shift, Span, Trip};

/// 분석에 쓰는 원본 열 (A~E). 첫 행이 이 머리글로 시작하는 시트만 데이터로 읽는다.
pub const DATA_COLS: [&str; 5] = [
    "데이터시각",
    "운행시작/종료",
    "정류소이름(번호)",
    "노선",
    "차량번호",
];

/// 열 폭: (0부터 센 열 번호, 엑셀 문자 폭).
pub type Widths = Vec<(u16, f64)>;

/// 기록 한 행 (A~E열). 빈 칸은 빈 문자열.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    pub time: String,
    pub kind: String,
    pub stop: String,
    pub route: String,
    pub car: String,
}

impl Record {
    fn cells(&self) -> [&str; 5] {
        [&self.time, &self.kind, &self.stop, &self.route, &self.car]
    }
}

/// 도착 누락 관찰 시트 이름 (DBR D093). 열은 데이터 시트와 같고 구분 칸이 "종점도착 누락", 정류소 머리글만 다르다 (DBR D107).
pub const OBSERVED_SHEET: &str = "누락 관찰";
const OBSERVED_COLS: [&str; 5] = [
    DATA_COLS[0],
    DATA_COLS[1],
    "마지막으로 탐지된 정류소이름(번호)",
    DATA_COLS[3],
    DATA_COLS[4],
];

/// 실시간 파일의 출처 시트 이름 (DBR 원본 `_SRC_SHEET_NAME`).
pub const SOURCE_SHEET: &str = "출처 및 수집방법";

/// `_완료`에서 출처와 판정 기준을 함께 적는 시트 이름 (DBR D135)
pub const INFO_SHEET: &str = "수집 출처 및 판정 기준";

/// 출처를 끈 `_완료`의 판정 기준 시트 이름 (DBR D124)
pub const CRITERIA_SHEET: &str = "판정 기준";

/// `_완료` 노선 탭 맨 위 노선 정보 (DBR D101). 기록 중 판정이 받은 값.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RouteInfo {
    /// 노선 종류 이름 (간선·지선 …). 바탕색도 이것으로
    pub kind: String,
    /// 노선 길이 km (응답 글자 그대로, 비면 모름)
    pub length: String,
    /// 정류소 수
    pub stops: usize,
    /// 기점·종점 "이름 (번호)"
    pub first: String,
    pub last: String,
    /// "첫차 04:00  ·  막차 22:10  ·  배차간격 6분" (모르는 것은 뺌, DBR D161)
    pub hours: String,
}

#[derive(Debug)]
pub enum ReadError {
    Xlsx(XlsxError),
    Zip(ZipError),
    Xml(quick_xml::Error),
    /// 시트의 XML 위치를 찾지 못함
    NoSheetPart(String),
    NoDataSheet,
}

impl fmt::Display for ReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Xlsx(e) => write!(f, "엑셀을 읽지 못했습니다: {e}"),
            Self::Zip(e) => write!(f, "엑셀 파일 구조를 읽지 못했습니다: {e}"),
            Self::Xml(e) => write!(f, "엑셀 XML을 읽지 못했습니다: {e}"),
            Self::NoSheetPart(s) => write!(f, "시트 '{s}'의 위치를 찾지 못했습니다."),
            Self::NoDataSheet => write!(
                f,
                "분석할 데이터 시트가 없습니다.\n(필요한 열: {})",
                DATA_COLS.join(", ")
            ),
        }
    }
}

impl std::error::Error for ReadError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Xlsx(e) => Some(e),
            Self::Zip(e) => Some(e),
            Self::Xml(e) => Some(e),
            Self::NoSheetPart(_) | Self::NoDataSheet => None,
        }
    }
}

impl From<XlsxError> for ReadError {
    fn from(e: XlsxError) -> Self {
        Self::Xlsx(e)
    }
}

impl From<ZipError> for ReadError {
    fn from(e: ZipError) -> Self {
        Self::Zip(e)
    }
}

impl From<quick_xml::Error> for ReadError {
    fn from(e: quick_xml::Error) -> Self {
        Self::Xml(e)
    }
}

/// `_완료` 파일의 데이터 시트를 시트 순서대로 합쳐 읽는다. 반환: (기록들, 첫 데이터 시트의 열 폭).
///
/// # Errors
/// 파일을 열거나 읽지 못하면 `Xlsx`·`Zip`·`Xml`·`NoSheetPart`, 데이터 시트가 없으면 `NoDataSheet`.
pub fn read_done(path: &Path) -> Result<(Vec<Record>, Widths), ReadError> {
    let mut wb: Xlsx<_> = open_workbook(path)?;
    let mut records = Vec::new();
    let mut first = None;
    for name in wb.sheet_names() {
        let range = wb.worksheet_range(&name)?;
        let Some((rows, _)) = range.end() else {
            continue;
        };
        // 누락 관찰·노선 분석 탭(6번째 머리글이 있음)은 기록이 아니다
        if name == OBSERVED_SHEET
            || !cell(&range, 0, 5).is_empty()
            || (0..).zip(DATA_COLS).any(|(c, h)| cell(&range, 0, c) != h)
        {
            continue;
        }
        first.get_or_insert(name);
        records.extend(range_records(&range, rows));
    }
    let first = first.ok_or(ReadError::NoDataSheet)?;
    Ok((records, column_widths(path, &first)?))
}

/// 기록 파일의 `누락 관찰` 탭 (없으면 빈 목록, DBR D093).
///
/// # Errors
/// 파일을 열거나 읽지 못하면 `Xlsx`.
pub fn read_observed(path: &Path) -> Result<Vec<Record>, ReadError> {
    let mut wb: Xlsx<_> = open_workbook(path)?;
    if !wb.sheet_names().iter().any(|n| n == OBSERVED_SHEET) {
        return Ok(Vec::new());
    }
    let range = wb.worksheet_range(OBSERVED_SHEET)?;
    Ok(range
        .end()
        .map_or_else(Vec::new, |(rows, _)| range_records(&range, rows)))
}

// shortcut: 숫자·날짜 칸은 Display 문자열로 읽는다(pandas와 표기가 다를 수 있음). 기록 프로그램은 모두 문자열로 쓴다.
fn cell(range: &Range<Data>, r: u32, c: u32) -> String {
    range
        .get_value((r, c))
        .map_or_else(String::new, Data::to_string)
}

/// 2행부터 `rows`행까지 A~E열을 기록으로
fn range_records(range: &Range<Data>, rows: u32) -> Vec<Record> {
    (1..=rows)
        .map(|r| Record {
            time: cell(range, r, 0),
            kind: cell(range, r, 1),
            stop: cell(range, r, 2),
            route: cell(range, r, 3),
            car: cell(range, r, 4),
        })
        .collect()
}

/// 시트의 열 폭 (`<cols>`). calamine이 열 폭을 읽지 않아 시트 XML에서 읽는다.
///
/// # Errors
/// 파일·XML을 읽지 못하거나 시트를 찾지 못하면 오류.
pub fn column_widths(path: &Path, sheet: &str) -> Result<Widths, ReadError> {
    Ok(xml_attrs(&sheet_xml(path, sheet)?, "col")?
        .iter()
        .filter_map(|a| {
            // 원본(openpyxl)처럼 열 묶음(min~max)의 폭은 첫 열에만 둔다
            let col = a.get("min")?.parse::<u16>().ok()?.checked_sub(1)?;
            Some((col, a.get("width")?.parse().ok()?))
        })
        .collect())
}

/// 시트 이름 → 그 시트의 XML 본문.
///
/// # Errors
/// 파일·XML을 읽지 못하거나 시트를 찾지 못하면 오류.
pub fn sheet_xml(path: &Path, sheet: &str) -> Result<String, ReadError> {
    let mut zip = ZipArchive::new(File::open(path).map_err(ZipError::Io)?)?;
    let id = xml_attrs(&zip_text(&mut zip, "xl/workbook.xml")?, "sheet")?
        .into_iter()
        .find(|a| a.get("name").is_some_and(|n| n == sheet))
        .and_then(|mut a| a.remove("id"));
    let target = xml_attrs(
        &zip_text(&mut zip, "xl/_rels/workbook.xml.rels")?,
        "Relationship",
    )?
    .into_iter()
    .find(|a| id.is_some() && a.get("Id") == id.as_ref())
    .and_then(|mut a| a.remove("Target"))
    .ok_or_else(|| ReadError::NoSheetPart(sheet.to_owned()))?;
    let part = target
        .strip_prefix('/')
        .map_or_else(|| format!("xl/{target}"), str::to_owned);
    zip_text(&mut zip, &part)
}

/// zip 안 파일 하나를 글자로 읽는다.
///
/// # Errors
/// 없거나 읽지 못하면 `Zip`.
pub fn zip_text(zip: &mut ZipArchive<File>, name: &str) -> Result<String, ReadError> {
    let mut s = String::new();
    zip.by_name(name)?
        .read_to_string(&mut s)
        .map_err(ZipError::Io)?;
    Ok(s)
}

/// XML에서 이름(접두어 뺀)이 `tag`인 요소들의 속성 (키도 접두어 뺀 이름).
fn xml_attrs(xml: &str, tag: &str) -> Result<Vec<HashMap<String, String>>, quick_xml::Error> {
    let mut reader = quick_xml::Reader::from_str(xml);
    let mut out = Vec::new();
    loop {
        let event = reader.read_event()?;
        if let Event::Start(e) | Event::Empty(e) = &event
            && e.local_name().as_ref() == tag
        {
            let mut attrs = HashMap::new();
            for a in e.attributes() {
                let a = a?;
                attrs.insert(
                    a.key.local_name().as_ref().to_owned(),
                    a.normalized_value(XmlVersion::Implicit1_0)?.into_owned(),
                );
            }
            out.push(attrs);
        } else if matches!(event, Event::Eof) {
            return Ok(out);
        }
    }
}

const HEADER_FILL: u32 = 0xDD_EB_F7;
const WORK_FILL: u32 = 0xD9_D9_D9;
const REST_FILL: u32 = 0xF2_F2_F2;
const FIRST_FILL: u32 = 0xFF_F2_CC;

/// 칸 하나의 서식. 테두리는 [왼쪽, 오른쪽, 위, 아래].
#[derive(Clone, Default)]
struct Style {
    bold: bool,
    fill: Option<u32>,
    right: bool,
    num: Option<String>,
    border: [Option<FormatBorder>; 4],
}

impl Style {
    fn format(&self) -> Format {
        let mut f = Format::new()
            .set_align(if self.right {
                FormatAlign::Right
            } else {
                FormatAlign::Center
            })
            .set_align(FormatAlign::VerticalCenter);
        if self.bold {
            f = f.set_bold();
        }
        if let Some(c) = self.fill {
            f = f.set_pattern(FormatPattern::Solid).set_background_color(c);
        }
        if let Some(n) = &self.num {
            f = f.set_num_format(n);
        }
        let [left, right, top, bottom] = self.border;
        for (side, set) in [
            (
                left,
                Format::set_border_left as fn(Format, FormatBorder) -> Format,
            ),
            (right, Format::set_border_right),
            (top, Format::set_border_top),
            (bottom, Format::set_border_bottom),
        ] {
            if let Some(s) = side {
                f = set(f, s);
            }
        }
        f
    }
}

fn style(j: usize, row: &mut [Option<Style>; 8]) -> &mut Style {
    row[j].get_or_insert_with(Style::default)
}

/// 노선 탭 하나의 칸별 서식 (원본 `format_route_sheet`, `apply_medium_border`). `None`은 손대지 않은 칸.
fn sheet_styles(sheet: &RouteSheet) -> Vec<[Option<Style>; 8]> {
    let last_col = if sheet.judge { 8 } else { 7 };
    let header = Style {
        bold: true,
        fill: Some(HEADER_FILL),
        ..Style::default()
    };
    let mut grid: Vec<[Option<Style>; 8]> = vec![Default::default(); sheet.rows.len() + 1];
    for c in &mut grid[0][..last_col] {
        *c = Some(header.clone());
    }
    let (mut start, mut car_count, mut trip) = (1, 0, 0);
    for (idx, r) in sheet.rows.iter().enumerate() {
        let i = idx + 1;
        car_count += 1;
        for (j, c) in grid[i][..last_col].iter_mut().enumerate() {
            *c = Some(Style {
                right: j >= 6,
                ..Style::default()
            });
        }
        let row = &mut grid[i];
        if i == start {
            trip = 0;
            for j in 0..5 {
                style(j, row).fill = Some(FIRST_FILL);
            }
        }
        if r.kind == "운행시작" {
            // 값은 "운행시작" 그대로 두고 표시만 "운행시작 (n회)"
            trip += 1;
            style(1, row).num = Some(format!(r#"@" ({trip}회)""#));
        }
        let fill = match r.kind.as_str() {
            "운행시작" => Some(WORK_FILL),
            "운행종료" => Some(REST_FILL),
            _ => None,
        };
        if fill.is_some() {
            for j in 5..last_col {
                style(j, row).fill = fill;
            }
        }
        let short = sheet.short_cars.contains(&r.car);
        if !short && sheet.limit.is_some_and(|l| car_count == l - 1) {
            // 원본은 판정 없는 탭에서도 H열까지 그린다
            for j in 0..8 {
                style(j, row).border[3] = Some(FormatBorder::Thin);
            }
        }
        if sheet.rows.get(idx + 1).is_none_or(|x| x.car != r.car) {
            for j in 0..last_col {
                style(j, &mut grid[start]).border[2] = Some(FormatBorder::Medium);
                style(j, &mut grid[i]).border[3] = Some(FormatBorder::Medium);
            }
            for row in &mut grid[start..=i] {
                style(0, row).border[0] = Some(FormatBorder::Medium);
                style(last_col - 1, row).border[1] = Some(FormatBorder::Medium);
            }
            start = i + 1;
            car_count = 0;
        }
    }
    grid
}

/// 노선 종류 바탕색: 프로그램 노선 목록·지도 색(`dbr` map.rs, DBR D080·DBR D082)과 같은 값. 마을은 지선 색 (DBR D081)
fn kind_fill(kind: &str) -> u32 {
    match kind {
        "광역" => 0xC0_53_49,
        "간선" => 0x3A_7A_BB,
        "지선" | "마을" => 0x40_91_50,
        "순환" => 0xA9_83_1E,
        "공항" => 0x93_63_C4,
        "경기" | "인천" => 0x27_86_7E,
        "폐지" => 0x79_79_79,
        _ => 0x69_7B_8E,
    }
}

/// 바퀴 탭 행: 0 날짜, 1~2 노선 정보, 3 빈 행, 4 머리글, 5부터 바퀴 (DBR D103)
const TRIP_TOP: u32 = 5;

/// 노선 분석 탭을 바퀴당 한 행으로 쓴다 (DBR D103, DBR D104). 시각은 첫 영업일 0시부터 지난 시간(`[hh]:mm:ss`).
fn write_trip_sheets(
    wb: &mut Workbook,
    analysis: &Analysis,
) -> Result<(), rust_xlsxwriter::XlsxError> {
    const WEEK: [&str; 7] = ["월", "화", "수", "목", "금", "토", "일"];
    let (first_day, last_day) = analysis.days;
    let day = |d: NaiveDate| {
        format!(
            "{d} ({})",
            WEEK[d.weekday().num_days_from_monday() as usize]
        )
    };
    let title = if first_day == last_day {
        day(first_day)
    } else {
        format!("{} ~ {}", day(first_day), day(last_day))
    };
    let center = Format::new()
        .set_align(FormatAlign::Center)
        .set_align(FormatAlign::VerticalCenter);
    // 정류소 열 폭: 모든 노선 탭의 첫·마지막 정류소 중 가장 긴 것 (탭마다 같은 폭)
    let stop_w = analysis
        .sheets
        .iter()
        .map(|s| {
            let info = s.info.clone().unwrap_or_default();
            let trips = s.trips();
            let stops = trips
                .iter()
                .flat_map(|t| [t.start.stop.as_str(), t.end.stop.as_str()]);
            stop_width(stops.chain([info.first.as_str(), info.last.as_str()]))
        })
        .fold(0.0, f64::max);
    for sheet in &analysis.sheets {
        let ws = wb.add_worksheet();
        ws.set_name(&sheet.name)?;
        let trips = sheet.trips();
        let last = TRIP_TOP + u32::try_from(trips.len()).unwrap_or(u32::MAX - TRIP_TOP) - 1;
        // 바퀴 열의 끝. 그 오른쪽은 근무별 근로기준법 판정 (DBR D124)
        let width = if sheet.judge { 8 } else { 7 };
        let shifts = sheet.shifts();
        let full = if shifts.is_empty() { width } else { 11 };
        let big = center
            .clone()
            .set_bold()
            .set_font_size(14)
            .set_pattern(FormatPattern::Solid)
            .set_background_color(HEADER_FILL)
            .set_border(FormatBorder::Medium);
        ws.merge_range(0, 0, 0, full, &title, &big)?;
        ws.set_row_height(0, 24)?;
        // 엑셀 행 번호(1부터): 첫 바퀴·마지막 바퀴
        write_trip_banner(ws, sheet, TRIP_TOP + 1, last + 1)?;
        let hours = sheet.info.as_ref().map_or("", |i| i.hours.as_str());
        write_trip_header(ws, width, !shifts.is_empty(), hours)?;
        let pm: Vec<bool> = shifts
            .iter()
            .flat_map(|s| std::iter::repeat_n(s.part == Some(Part::Pm), s.trips))
            .collect();
        write_trip_rows(ws, &trips, &pm, first_day.and_time(NaiveTime::MIN), width)?;
        write_shifts(ws, &shifts)?;
        if sheet.judge {
            let illegal = Format::new()
                .set_pattern(FormatPattern::Solid)
                .set_background_color(ILLEGAL)
                .set_font_color(0xFF_FF_FF)
                .set_bold();
            ws.add_conditional_format(
                TRIP_TOP,
                6,
                last,
                8,
                &ConditionalFormatFormula::new()
                    .set_rule(Formula::new(format!(r#"$I{}="불법""#, TRIP_TOP + 1)))
                    .set_stop_if_true(true)
                    .set_format(illegal),
            )?;
        }
        // 누락 근처 수식에 초록 삼각형이 뜨지 않게
        ws.ignore_error_range(TRIP_TOP, 6, last, full, IgnoreError::FormulaDiffers)?;
        // 시각 15: `도착 API 누락`이 들어가는 폭. 운행·휴식·판정은 모두 12
        for c in 0..=full {
            let w = match c {
                0 => 16.0,
                1 => 8.0,
                3 | 5 => stop_w,
                2 | 4 => 15.0,
                _ => 12.0,
            };
            set_width(ws, c, w)?;
        }
        ws.set_freeze_panes(TRIP_TOP, 0)?;
    }
    Ok(())
}

/// 바퀴 탭 머리글(5행)과 그 위 첫차·막차·배차간격, 필요한 휴식, 판정 법 이름(4행).
/// `width`: 바퀴 열의 끝, `labor`: 근무별 근로기준법 열이 있다
fn write_trip_header(
    ws: &mut rust_xlsxwriter::Worksheet,
    width: u16,
    labor: bool,
    hours: &str,
) -> Result<(), rust_xlsxwriter::XlsxError> {
    const NAMES: [&str; 9] = [
        "차량번호",
        "근무",
        "출발시각",
        "첫 정류소",
        "도착시각",
        "마지막 정류소",
        "운행(분)",
        "휴식(분)",
        "정상/불법",
    ];
    const SHIFT_NAMES: [&str; 3] = ["총 운행(분)", "총 휴식(분)", "정상/불법"];
    let header = Format::new()
        .set_align(FormatAlign::Center)
        .set_align(FormatAlign::VerticalCenter)
        .set_bold()
        .set_pattern(FormatPattern::Solid)
        .set_background_color(HEADER_FILL)
        .set_border(FormatBorder::Thin)
        .set_border_top(FormatBorder::Medium)
        .set_border_bottom(FormatBorder::Medium);
    let group = header
        .clone()
        .set_border(FormatBorder::Medium)
        .set_border_bottom(FormatBorder::Thin);
    let (top, row) = (TRIP_TOP - 2, TRIP_TOP - 1);
    let cell = Format::new()
        .set_align(FormatAlign::Center)
        .set_align(FormatAlign::VerticalCenter)
        .set_shrink()
        .set_border(FormatBorder::Medium);
    let bold = cell.clone().set_font_size(10).set_bold();
    ws.merge_range(top, 0, top, 2, hours, &bold)?;
    if width == 8 {
        ws.merge_range(top, 6, top, 8, "여객자동차운수사업법 (바퀴마다)", &group)?;
        let mut note =
            "필요한 휴식 — 여객자동차운수사업법: 운행 2시간 미만 10분, 2시간 이상 15분, 4시간 이상 30분"
                .to_owned();
        if labor {
            note.push_str(" / 근로기준법: 총 운행 4시간 이상 30분, 8시간 이상 60분");
        }
        let small = cell.set_font_size(8).set_font_color(0x59_59_59);
        ws.merge_range(top, 3, top, 5, &note, &small)?;
    }
    let shift_names: &[&str] = if labor {
        ws.merge_range(top, 9, top, 11, "근로기준법 (근무마다)", &group)?;
        &SHIFT_NAMES
    } else {
        &[]
    };
    for (names, first, last) in [
        (&NAMES[..=usize::from(width)], 0, width),
        (shift_names, 9, 11),
    ] {
        for (c, h) in (first..).zip(names) {
            let mut f = header.clone();
            if c == first {
                f = f.set_border_left(FormatBorder::Medium);
            }
            if c == last {
                f = f.set_border_right(FormatBorder::Medium);
            }
            ws.write_string_with_format(row, c, *h, &f)?;
        }
    }
    Ok(())
}

/// 바퀴 행들: 출발·도착 시각(`base`부터 지난 날 수)·정류소, 운행·휴식·판정, 차량번호 병합. `width`: 마지막 열.
fn write_trip_rows(
    ws: &mut rust_xlsxwriter::Worksheet,
    trips: &[Trip<'_>],
    pm: &[bool],
    base: NaiveDateTime,
    width: u16,
) -> Result<(), rust_xlsxwriter::XlsxError> {
    let center = Format::new()
        .set_align(FormatAlign::Center)
        .set_align(FormatAlign::VerticalCenter);
    let time_fmt = center.clone().set_num_format("[hh]:mm:ss");
    let mut row = TRIP_TOP;
    for (k, car) in trips
        .chunk_by(|a, b| a.start.car == b.start.car)
        .enumerate()
    {
        let top = row;
        let bottom = top + u32::try_from(car.len()).unwrap_or(1) - 1;
        for t in car {
            let pm = pm.get((row - TRIP_TOP) as usize) == Some(&true);
            // 선 기준: 칸은 가는 선, 표 바깥과 차 묶음 경계는 굵은 선 (DBR D106)
            let edge = |f: &Format, c: u16| {
                let mut f = f.clone().set_border(FormatBorder::Thin);
                if pm {
                    f = f
                        .set_pattern(FormatPattern::Solid)
                        .set_background_color(PM_FILL);
                }
                if row == top {
                    f = f.set_border_top(FormatBorder::Medium);
                }
                if row == bottom {
                    f = f.set_border_bottom(FormatBorder::Medium);
                }
                if c == 2 {
                    f = f.set_border_left(FormatBorder::Medium);
                }
                if c == width {
                    f = f.set_border_right(FormatBorder::Medium);
                }
                f
            };
            for (c, rec, missing) in [(2, t.start, NO_START), (4, t.end, NO_END)] {
                match NaiveDateTime::parse_from_str(&rec.time, "%Y-%m-%d %H:%M:%S") {
                    #[expect(clippy::cast_precision_loss, reason = "몇 날의 초, f64에 정확히 든다")]
                    Ok(at) => ws.write_number_with_format(
                        row,
                        c,
                        (at - base).num_seconds() as f64 / 86_400.0,
                        &edge(&time_fmt, c),
                    )?,
                    Err(_) => ws.write_string_with_format(row, c, missing, &edge(&center, c))?,
                };
                ws.write_string_with_format(row, c + 1, &rec.stop, &edge(&center, c + 1))?;
            }
            // 교대·운행 끝·바퀴 수 미달은 판정이 없으니 휴식·불법 칸을 합쳐 적는다 (DBR D106)
            let joined = width == 8 && matches!(t.rest, Span::Shift | Span::End | Span::Short);
            for (c, cell) in (6u16..=width).zip(trip_cells(t, row + 1)) {
                if joined && c >= 7 {
                    if let Cell::Text(x) = cell {
                        ws.merge_range(row, 7, row, 8, &x, &edge(&center, 8))?;
                    }
                    continue;
                }
                match cell {
                    Cell::Formula(x) => {
                        ws.write_formula_with_format(row, c, Formula::new(x), &edge(&center, c))?
                    }
                    // 글자(교대·운행 끝·확인 불가·판정 불가)는 가운데
                    Cell::Text(x) => ws.write_string_with_format(row, c, &x, &edge(&center, c))?,
                    Cell::Empty => ws.write_blank(row, c, &edge(&center, c))?,
                };
            }
            row += 1;
        }
        // 차량번호: 그 차 바퀴 행 병합, 아래 줄에 바퀴 수
        let car_fmt = center
            .clone()
            .set_text_wrap()
            .set_pattern(FormatPattern::Solid)
            .set_background_color(CAR_FILLS[k % 2])
            .set_border(FormatBorder::Medium);
        let name = &car[0].start.car;
        if pm.is_empty() {
            // 판정하지 않는 노선은 근무 칸이 빈다
            let blank = Format::new().set_border(FormatBorder::Medium);
            ws.write_blank(top, 1, &blank)?;
            if bottom > top {
                ws.merge_range(top, 1, bottom, 1, "", &blank)?;
            }
        }
        if bottom > top {
            ws.merge_range(top, 0, bottom, 0, name, &car_fmt)?;
        }
        let bold = Format::new().set_bold();
        let small = Format::new().set_font_size(9);
        let count = format!("{}바퀴", car.len());
        ws.write_rich_string_with_format(
            top,
            0,
            &[(&bold, name.as_str()), (&small, "\n"), (&small, &count)],
            &car_fmt,
        )?;
    }
    Ok(())
}

/// 근무별 칸: B 근무(오전·오후)와 J~L 근로기준법 총 운행·총 휴식·판정을 그 근무 바퀴 행에 합쳐 적는다 (DBR D124).
/// 근무를 가릴 수 없거나 시각이 빠졌으면 빈칸 (DBR D125).
fn write_shifts(
    ws: &mut rust_xlsxwriter::Worksheet,
    shifts: &[Shift],
) -> Result<(), rust_xlsxwriter::XlsxError> {
    let illegal = Format::new()
        .set_pattern(FormatPattern::Solid)
        .set_background_color(ILLEGAL)
        .set_font_color(0xFF_FF_FF)
        .set_bold();
    let mut top = TRIP_TOP;
    for s in shifts {
        let bottom = top + row_num(s.trips)? - 1;
        let mut f = Format::new()
            .set_align(FormatAlign::Center)
            .set_align(FormatAlign::VerticalCenter)
            .set_border(FormatBorder::Thin)
            .set_border_top(FormatBorder::Medium)
            .set_border_bottom(FormatBorder::Medium);
        if s.part == Some(Part::Pm) {
            f = f
                .set_pattern(FormatPattern::Solid)
                .set_background_color(PM_FILL);
        }
        // 엑셀 행 번호(1부터): 근무의 첫·끝 바퀴
        let (r1, rn) = (top + 1, bottom + 1);
        let part = match s.part {
            Some(Part::Am) => Cell::Text("오전".into()),
            Some(Part::Pm) => Cell::Text("오후".into()),
            None => Cell::Empty,
        };
        let work = if s.work.is_some() {
            // 초로 모두 더한 뒤 분으로 내린다: 바퀴마다 내린 값의 합보다 몇 분 많을 수 있다
            let rest = if s.trips == 1 {
                "0".into()
            } else {
                let (next, prev) = (r1 + 1, rn - 1);
                format!("INT(ROUND((SUM(C{next}:C{rn})-SUM(E{r1}:E{prev}))*86400,0)/60)")
            };
            [
                format!("INT(ROUND((SUM(E{r1}:E{rn})-SUM(C{r1}:C{rn}))*86400,0)/60)"),
                rest,
                format!(
                    r#"IF(OR(AND(J{r1}>=480, K{r1}<60), AND(J{r1}>=240, K{r1}<30)), "불법", "정상")"#
                ),
            ]
            .map(Cell::Formula)
        } else {
            [Cell::Empty, Cell::Empty, Cell::Empty]
        };
        for (c, cell) in [1, 9, 10, 11]
            .into_iter()
            .zip([part].into_iter().chain(work))
        {
            let mut f = f.clone();
            if c == 9 {
                f = f.set_border_left(FormatBorder::Medium);
            }
            if c == 11 {
                f = f.set_border_right(FormatBorder::Medium);
            }
            if bottom > top {
                ws.merge_range(top, c, bottom, c, "", &f)?;
            }
            match cell {
                Cell::Formula(x) => ws.write_formula_with_format(top, c, Formula::new(x), &f)?,
                Cell::Text(x) => ws.write_string_with_format(top, c, &x, &f)?,
                Cell::Empty => ws.write_blank(top, c, &f)?,
            };
        }
        let rule = Formula::new(format!(r#"$L${r1}="불법""#));
        let red = ConditionalFormatFormula::new()
            .set_rule(rule)
            .set_format(illegal.clone());
        ws.add_conditional_format(top, 9, bottom, 11, &red)?;
        top = bottom + 1;
    }
    Ok(())
}

/// 바퀴 하나의 운행·휴식·판정 칸 (엑셀 행 `r`). 수식은 같은 행·다음 행 시각을 읽어 고친 시각을 따라간다.
fn trip_cells(t: &Trip<'_>, r: u32) -> [Cell; 3] {
    // 초로 반올림한 뒤 분으로 내림: 날짜 숫자 소수 오차로 1분 모자라지 않게 (DBR D103)
    let span = |s: Span, from: String, to: String| match s {
        Span::Minutes(_) => Cell::Formula(format!("INT(ROUND(({to}-{from})*86400,0)/60)")),
        Span::Unknown => Cell::Text("확인 불가".into()),
        Span::Shift => Cell::Text("교대".into()),
        Span::End => Cell::Text("운행 끝".into()),
        Span::Short => Cell::Text("바퀴 수 미달".into()),
    };
    let verdict = match (t.verdict, t.run) {
        (None, _) => Cell::Empty,
        (Some(_), _) if t.rest == Span::Unknown => Cell::Text("판정 불가".into()),
        (Some(_), Span::Minutes(_)) => Cell::Formula(format!(
            r#"IF(OR(AND(G{r}<120, H{r}<10), AND(G{r}>=120, G{r}<240, H{r}<15), AND(G{r}>=240, H{r}<30)), "불법", "정상")"#
        )),
        // 앞 운행시간을 모르면 10분 미만만 불법 확정 (DBR D093③)
        (Some(_), _) => Cell::Formula(format!(r#"IF(H{r}<10, "불법", "판정 불가")"#)),
    };
    [
        span(t.run, format!("C{r}"), format!("E{r}")),
        span(t.rest, format!("E{r}"), format!("C{}", r + 1)),
        verdict,
    ]
}

/// 정류소 열 폭: 가장 긴 값(한글 2칸) + 4, 최소 16
fn stop_width<'a>(texts: impl Iterator<Item = &'a str>) -> f64 {
    let w = texts.map(text_width).max().unwrap_or(0) + 4;
    #[expect(clippy::cast_precision_loss, reason = "열 폭은 255 이하")]
    let w = w.max(16) as f64;
    w
}

/// 불법 빨강 (v2.4 조건부 서식과 같은 색)
const ILLEGAL: u32 = 0xC0_00_00;
/// 바퀴 탭 차량번호 칸: 홀수째·짝수째 차 (DBR D106)
const CAR_FILLS: [u32; 2] = [WORK_FILL, 0xBD_D7_EE];
/// 바퀴 탭 교대 뒤(오후) 바퀴 행 (DBR D106)
const PM_FILL: u32 = FIRST_FILL;

/// 바퀴 탭 2~3행 노선 정보 (DBR D103): 위 이름표·아래 값, 열마다 굵은 테두리. A2:A3 노선 이름·B2:B3 종류(노선 색 바탕),
/// C 정류소 수·D 기점·E 노선 길이·F 종점·G 1회 평균 운행시간·H~I 여객자동차운수사업법 불법 횟수(0 녹색·1회 이상 빨강),
/// J 1일 평균 운행시간(근무마다 총 운행의 평균)·K~L 근로기준법 불법 건수 (DBR D124). 정보가 없으면(그날 체크를 푼 노선) 값 칸은 빈 칸.
/// `r1`·`rn`: 첫·마지막 바퀴의 엑셀 행 번호.
fn write_trip_banner(
    ws: &mut rust_xlsxwriter::Worksheet,
    sheet: &RouteSheet,
    r1: u32,
    rn: u32,
) -> Result<(), rust_xlsxwriter::XlsxError> {
    let info = sheet.info.clone().unwrap_or_default();
    let medium = FormatBorder::Medium;
    let big = |size: u8| {
        Format::new()
            .set_bold()
            .set_font_size(size)
            .set_font_color(0xFF_FF_FF)
            .set_pattern(FormatPattern::Solid)
            .set_background_color(kind_fill(&info.kind))
            .set_align(FormatAlign::Center)
            .set_align(FormatAlign::VerticalCenter)
            .set_shrink()
            .set_border(medium)
    };
    let label = Format::new()
        .set_font_size(9)
        .set_font_color(0x59_59_59)
        .set_pattern(FormatPattern::Solid)
        .set_background_color(WORK_FILL)
        .set_align(FormatAlign::Center)
        .set_align(FormatAlign::VerticalCenter)
        // `1회 평균 운행시간`은 열 폭보다 조금 길어 글자를 줄여 맞춘다
        .set_shrink()
        .set_border_top(medium)
        .set_border_bottom(FormatBorder::Thin)
        .set_border_left(medium)
        .set_border_right(medium);
    let value = Format::new()
        .set_bold()
        .set_align(FormatAlign::Center)
        .set_align(FormatAlign::VerticalCenter)
        .set_shrink()
        .set_border_bottom(medium)
        .set_border_left(medium)
        .set_border_right(medium);
    ws.set_row_height(1, 18)?;
    ws.set_row_height(2, 21)?;
    ws.merge_range(1, 0, 2, 0, &sheet.name, &big(20))?;
    ws.merge_range(1, 1, 2, 1, &info.kind, &big(14))?;
    let length = if info.length.is_empty() {
        String::new()
    } else {
        format!("{} km", info.length)
    };
    let stops = if info.stops == 0 {
        String::new()
    } else {
        format!("{}개", info.stops)
    };
    for (c, name, v) in [
        (2, "정류소", &stops),
        (3, "기점", &info.first),
        (4, "노선 길이", &length),
        (5, "종점", &info.last),
    ] {
        ws.write_string_with_format(1, c, name, &label)?;
        ws.write_string_with_format(2, c, v, &value)?;
    }
    let average = |c: &str| {
        Formula::new(format!(
            r#"IFERROR(ROUND(AVERAGE({c}{r1}:{c}{rn}), 0), "")"#
        ))
    };
    let minutes = value.clone().set_num_format(r#"0"분""#);
    if !sheet.judge {
        // 판정 칸이 없으면 휴식 열까지 합쳐 빈칸을 남기지 않는다
        ws.merge_range(1, 6, 1, 7, "", &label)?;
        ws.merge_range(2, 6, 2, 7, "", &minutes)?;
    }
    ws.write_string_with_format(1, 6, "1회 평균 운행시간", &label)?;
    ws.write_formula_with_format(2, 6, average("G"), &minutes)?;
    let count = |unit: &str| {
        value
            .clone()
            .set_num_format(format!(r#"0"{unit}""#))
            .set_font_color(0x1E_7B_34)
    };
    let red = |rule: &str| {
        ConditionalFormatFormula::new()
            .set_rule(rule)
            .set_format(Format::new().set_font_color(ILLEGAL))
    };
    if sheet.judge {
        ws.merge_range(1, 7, 1, 8, "여객자동차운수사업법 상 불법", &label)?;
        ws.merge_range(2, 7, 2, 8, "", &count("회"))?;
        let n = Formula::new(format!(r#"COUNTIF(I{r1}:I{rn}, "불법")"#));
        ws.write_formula_with_format(2, 7, n, &count("회"))?;
        ws.add_conditional_format(2, 7, 2, 8, &red("$H$3>0"))?;
    }
    if !sheet.shifts().is_empty() {
        // 근무마다 한 칸인 총 운행의 평균: 한 사람이 하루에 운행한 시간
        ws.write_string_with_format(1, 9, "1일 평균 운행시간", &label)?;
        ws.write_formula_with_format(2, 9, average("J"), &minutes)?;
        ws.merge_range(1, 10, 1, 11, "근로기준법 상 불법", &label)?;
        ws.merge_range(2, 10, 2, 11, "", &count("건"))?;
        let n = Formula::new(format!(r#"COUNTIF(L{r1}:L{rn}, "불법")"#));
        ws.write_formula_with_format(2, 10, n, &count("건"))?;
        ws.add_conditional_format(2, 10, 2, 11, &red("$K$3>0"))?;
    }
    Ok(())
}

/// 분석 결과를 노선별 탭으로 쓴다 (v2.4 두 행). `widths`는 첫 데이터 시트의 열 폭.
fn write_route_sheets(
    wb: &mut Workbook,
    analysis: &Analysis,
    widths: &[(u16, f64)],
) -> Result<(), rust_xlsxwriter::XlsxError> {
    for sheet in &analysis.sheets {
        let ws = wb.add_worksheet();
        ws.set_name(&sheet.name)?;
        let styles = sheet_styles(sheet);
        for (r, (cells, styles)) in sheet.cells().iter().zip(&styles).enumerate() {
            let r = row_num(r)?;
            for (c, style) in (0u16..).zip(styles) {
                let format = style.as_ref().map(Style::format);
                match (cells.get(usize::from(c)), &format) {
                    (Some(Cell::Text(t)), Some(f)) => ws.write_string_with_format(r, c, t, f)?,
                    (Some(Cell::Text(t)), None) => ws.write_string(r, c, t)?,
                    (Some(Cell::Formula(t)), Some(f)) => {
                        ws.write_formula_with_format(r, c, Formula::new(t), f)?
                    }
                    (Some(Cell::Formula(t)), None) => ws.write_formula(r, c, Formula::new(t))?,
                    (_, Some(f)) => ws.write_blank(r, c, f)?,
                    (_, None) => ws,
                };
            }
        }
        // F2:H(판정 없으면 G)마지막 행
        let (last_row, last_col) = (row_num(sheet.rows.len())?, if sheet.judge { 7 } else { 6 });
        let white = Format::new()
            .set_pattern(FormatPattern::Solid)
            .set_background_color(0xFF_FF_FF);
        ws.add_conditional_format(
            1,
            5,
            last_row,
            last_col,
            &ConditionalFormatFormula::new()
                .set_rule(r#"OR($G2="교대", $G2="운행 끝", $G2="바퀴 수 미달")"#)
                .set_stop_if_true(true)
                .set_format(white),
        )?;
        if sheet.judge {
            let illegal = Format::new()
                .set_pattern(FormatPattern::Solid)
                .set_background_color(0xC0_00_00)
                .set_font_color(0xFF_FF_FF)
                .set_bold();
            ws.add_conditional_format(
                1,
                5,
                last_row,
                7,
                &ConditionalFormatFormula::new()
                    .set_rule(r#"$H2="불법""#)
                    .set_stop_if_true(true)
                    .set_format(illegal),
            )?;
        }
        for &(col, w) in widths {
            set_width(ws, col, w)?;
        }
        set_width(ws, 1, 18.0)?; // 기록 프로그램(운행시작/종료 18 고정)과 같은 폭, "운행시작 (n회)" 표시 공간
        // 정류소 순번("… · 23번째")·"판정 불가"가 잘리지 않는 폭 (DBR D093)
        let stop = widths
            .iter()
            .find(|&&(c, _)| c == 2)
            .map_or(0.0, |&(_, w)| w);
        set_width(ws, 2, stop.max(42.0))?;
        set_width(ws, 6, 13.0)?; // "바퀴 수 미달"이 잘리지 않는 폭
        if sheet.judge {
            set_width(ws, 7, 10.0)?;
        }
        if sheet.rows.iter().any(crate::analyze::is_missing) {
            // 누락 행 근처의 다른 수식에 초록 삼각형이 뜨지 않게
            ws.ignore_error_range(1, 5, last_row, last_col, IgnoreError::FormulaDiffers)?;
        }
    }
    Ok(())
}

/// 실시간·완료 기록 파일을 쓴다 (원본 【6-43】 `_core_excel_save`의 쓰기, 【6-45】 `_axs`).
/// 탭 순서: 노선별 분석 탭(`analysis`, `_완료`, DBR D092) → `sheets`(시트 이름, 기록들) → 관찰이 있으면 [`OBSERVED_SHEET`] (DBR D093)
/// → 분석 탭이 있으면 맨 뒤에 [`INFO_SHEET`](출처를 끄면 [`CRITERIA_SHEET`], DBR D135).
/// 분석 탭이 없으면(실시간 파일) 원본처럼 [`SOURCE_SHEET`]가 맨 앞. 기록이 없는 시트는 머리글만 쓰고 꾸미지 않는다(원본 빈 표).
///
/// # Errors
/// 시트 이름·쓰기 오류.
pub fn write_live(
    sheets: &[(String, Vec<&Record>)],
    observed: &[&Record],
    analysis: Option<&Analysis>,
    source: bool,
    path: &Path,
) -> Result<(), rust_xlsxwriter::XlsxError> {
    let mut wb = Workbook::new();
    // 실시간 파일은 원본처럼 출처가 맨 앞
    if source && analysis.is_none() {
        write_source_sheet(&mut wb)?;
    }
    if let Some(analysis) = analysis {
        // 첫 데이터 시트의 열 폭을 이어받는다 (원본 v2.4는 원본 파일의 열 폭을 복사)
        let first = sheets
            .iter()
            .find(|(_, rows)| !rows.is_empty())
            .map_or_else(Vec::new, |(_, rows)| data_widths(rows, DATA_COLS));
        match analysis.form {
            Form::V24 => write_route_sheets(&mut wb, analysis, &first)?,
            Form::Trips => write_trip_sheets(&mut wb, analysis)?,
        }
    }
    let header = Format::new()
        .set_bold()
        .set_font_size(11)
        .set_pattern(FormatPattern::Solid)
        .set_background_color(0x00DD_EBF7)
        .set_align(FormatAlign::Center)
        .set_align(FormatAlign::VerticalCenter);
    let observed = (!observed.is_empty()).then_some((OBSERVED_SHEET, observed));
    let all = sheets.iter().map(|(n, r)| (n.as_str(), r.as_slice()));
    for (name, rows) in all.chain(observed) {
        let ws = wb.add_worksheet();
        ws.set_name(name)?;
        let cols = if name == OBSERVED_SHEET {
            OBSERVED_COLS
        } else {
            DATA_COLS
        };
        for (c, h) in (0u16..).zip(cols) {
            if rows.is_empty() {
                ws.write_string(0, c, h)?;
            } else {
                ws.write_string_with_format(0, c, h, &header)?;
            }
        }
        for (r, rec) in (1u32..).zip(rows) {
            for (c, v) in (0u16..).zip(rec.cells()) {
                ws.write_string(r, c, v)?;
            }
        }
        if rows.is_empty() {
            continue;
        }
        for (c, w) in data_widths(rows, cols) {
            set_width(ws, c, w)?;
        }
    }
    match (analysis.map(|a| a.form), source) {
        (Some(Form::Trips), _) => write_criteria_sheet(&mut wb, source)?,
        (Some(Form::V24), true) => write_source_sheet(&mut wb)?,
        _ => {}
    }
    wb.save(path)
}

/// 기록 시트 A~E열 폭 (원본 _axs의 cw: 열별 덧셈, 운행시작/종료는 분석 파일과 같은 18 고정).
fn data_widths(rows: &[&Record], cols: [&str; 5]) -> Widths {
    (0u16..)
        .zip(cols)
        .map(|(c, h)| {
            let i = usize::from(c);
            let longest = rows
                .iter()
                .map(|r| r.cells()[i].chars().count())
                .chain([h.chars().count()])
                .max()
                .unwrap_or(0);
            let width = match c {
                0 => longest + 1,
                1 => 18,
                // 한글이 많으면 원본 덧셈보다 넓게 (순번·`기록 중지`가 붙은 칸, DBR D101)
                2 => rows
                    .iter()
                    .map(|r| text_width(&r.stop))
                    .fold(text_width(h), usize::max)
                    .saturating_add(4)
                    .max(longest + 15),
                3 => longest + 8,
                _ => longest + 5,
            };
            #[expect(clippy::cast_precision_loss, reason = "열 폭은 255 이하")]
            (c, width as f64)
        })
        .collect()
}

/// 엑셀 열 폭 단위로 잰 글자 폭: 한글·한자 등 넓은 글자는 2, 나머지는 1.
fn text_width(s: &str) -> usize {
    s.chars().map(|c| if c >= '\u{1100}' { 2 } else { 1 }).sum()
}

/// 칸 하나: (이름표, 차지하는 줄 수, 글). 이름표가 `■`로 시작하면 항목 제목, 비면 윗줄 이름표에 이어진다.
/// 합친 칸은 엑셀이 높이를 맞춰 주지 않아 줄 수를 미리 정한다. 글이나 [`INFO_WIDTHS`]를 바꾸면 엑셀에서 잘리지 않는지 본다.
type Block = (&'static str, u32, &'static str);

/// 출처를 켰을 때 수집 방법 맨 앞: 부르는 API와 수집 판정 (DBR D146). 판정을 바꾸면 함께 고친다
const METHOD: [Block; 11] = [
    (
        "수집 API",
        1,
        "getBusPosByRtid : 마지막으로 지난 정류소(lastStnId), 종점까지 남은 시간(lastStTm) → 운행 시작 판정",
    ),
    (
        "",
        1,
        "getBusPosByRouteSt : 마지막으로 지난 정류소(lastStnId) → 운행 종료 판정",
    ),
    (
        "",
        1,
        "getStaionByRoute : 정류소 순번(seq), ID(station), 이름(stationNm), 번호(arsId) → 첫 정류소와 종점",
    ),
    (
        "",
        1,
        "getRouteInfo : 노선 종류(routeType), 길이(length), 첫차(firstBusTm), 막차(lastBusTm), 배차간격(term)",
    ),
    (
        "",
        1,
        "getBusRouteList : 노선 번호(busRouteNm), 노선 ID(busRouteId) → 기록할 노선 찾기",
    ),
    (
        "",
        1,
        "차량번호(plainNo)와 시각(dataTm)은 버스 위치를 주는 위의 두 API에서 함께 받습니다.",
    ),
    (
        "운행 시작",
        2,
        "getBusPosByRtid API 호출에서 버스의 lastStTm 값이 0보다 큰 것이 바퀴마다 최초로 확인된 때를 운행 시작으로 적습니다.",
    ),
    (
        "시작 시각\n고침",
        3,
        "앞차와의 간격이 배차간격의 절반보다 짧거나, 첫 정류소를 떠나기 전에 다른 버스가 먼저 출발했으면 차고지에서 일찍 잡힌 것으로 보고, 첫 정류소에서 움직이기 전 마지막으로 잡힌 시각으로 고칩니다.\n10분 넘게 안 보이다 2~4번째 정류소에서 잡히면 그 시각으로 고치고, 끝내 떠나지 않은 버스의 운행 시작은 지웁니다.",
    ),
    (
        "운행 종료",
        1,
        "운행 중인 버스가 마지막으로 지난 정류소(lastStnId)가 종점이면 적습니다.",
    ),
    (
        "도착 누락",
        1,
        "종점 도착을 받지 못한 버스는 마지막으로 확인된 정류소와 시각을 씁니다.",
    ),
    (
        "적는 시각",
        1,
        "서울시가 API 응답에 적어 보낸 시각(dataTm)입니다.",
    ),
];

/// 출처를 켰을 때 수집 방법에 붙는 칸
const PLACE: Block = (
    "위치정보",
    5,
    "이 기록은 서울특별시가 공개한 버스 차량의 위치정보로 만들었으며, 운전자의 이름 등 개인을 식별하는 정보는 담지 않습니다.\n중앙행정심판위원회 2022-21122 재결(2023. 5. 16.)은 버스 개별 차량의 정류장 출발ㆍ도착시간이 「위치정보의 보호 및 이용 등에 관한 법률」 제15조 제1항에서 제한하는 특정 개인의 위치정보라고 할 수 없고, 다른 정보와 쉽게 결합하여 특정 개인의 위치를 알 수 있다고 보기 어렵다고 판단하였습니다.",
);

/// 왼쪽 아래: 유의사항
const NOTES: [Block; 9] = [
    ("■ 유의사항", 1, ""),
    (
        "기록 오차",
        1,
        "실시간 API 응답을 기록한 것으로 통신 상태에 따라 누락·오차가 있을 수 있습니다.",
    ),
    (
        "출처 표기",
        1,
        "본 자료를 외부에 제공할 때에는 서울특별시·공공데이터포털 출처임을 함께 표기해야 합니다.",
    ),
    (
        "특수한 상황",
        2,
        "근무 도중 운전자의 건강이 악화되거나 차량이 고장나는 등 데이터로 알 수 없는 특수한 상황이 존재할 수도 있습니다.",
    ),
    (
        "판정 제외 노선",
        1,
        "하루 운행 횟수를 입력하지 않거나 교대 회차를 입력하지 않은 노선은 불법여부를 판정하지 않습니다.",
    ),
    (
        "시각 누락ㆍ\n바퀴 수 미달",
        4,
        "출발이나 도착 시각을 받지 못해 시간을 셀 수 없으면 여객자동차운수사업법은 '판정 불가'로 적고 근로기준법은 빈칸으로 둡니다.\n차량이 고장으로 바뀌거나, 정체 등 여러 사정으로 하루 바퀴 수를 채우지 못한 차(바퀴 수 미달)는, 여객자동차운수사업법은 판정하지 않고 근로기준법은 온전한 한 근무가 있을 때만 판정하며 나머지는 빈칸으로 둡니다.",
    ),
    (
        "오전ㆍ오후\n구분",
        3,
        "같은 날 같은 노선에서 바퀴 수를 다 채운 차들의 오전 마지막 출발과 오후 첫 출발로 오전과 오후를 나눕니다. 그 근무의 바퀴 수가 모두 있고 중간에 한 바퀴를 돌 만큼 빈 시간이 없어야 온전한 근무로 봅니다. 오전과 오후가 쉼 없이 이어져 교대한 곳을 알 수 없으면 빈칸으로 둡니다.",
    ),
    (
        "4시간 근무\n예외",
        6,
        "새로 개정된 근로기준법[시행 2026. 12. 10.] (법률 제21784호)에 따라 근로시간이 정확히 4시간이고 근로자가 명시적으로 요청하면 휴게시간을 주지 않아도 됩니다. 근로시간이 4시간을 넘으면 적용되지 않습니다(고용노동부 개정 근로기준법 설명자료, 2026. 12.).\n한 바퀴만 운행하고 근무를 마치는 등 근로시간이 4시간인 근무가 있다면 참고하시기 바랍니다. 이때 근로시간에는 운행시간뿐 아니라 운행 전 준비와 운행 후 정리 등도 들어갑니다. 근로자가 요청했는지는 데이터로 알 수 없어 이 판정에는 반영하지 않았습니다.",
    ),
    (
        "참고 자료",
        2,
        "서울시가 보내 준 시각으로 계산한 참고 자료이며 법률 자문이 아닙니다. 법령이 바뀌었을 수 있으니 중요한 일에 쓰기 전에 확인하세요.",
    ),
];

/// 오른쪽: 판정 방법과 법적 근거 (DBR D124). 조문은 국가법령정보센터 2026-12-25 확인
const CRITERIA: [Block; 19] = [
    ("■ 운행 시작ㆍ운행 종료 판정 방법 및 한계", 1, ""),
    (
        "운행 시작 판정",
        5,
        "차량이 첫 정류소에 진입하거나, 차량이 처음 API값에 탐지된 시각(단말기를 켠 시간이 아님)\n차고지에서 운전자가 단말기에 운행 시작을 입력하면, 첫 번째 정류소에 도착하지 않았는데도 첫 번째 정류소에 lastStTm 값이 0인 채로 나타나는 경우가 종종 있습니다. 그래서 lastStTm 값이 0보다 클 때만 운행 시작으로 판정합니다.\n보통 첫 정류소에서 차량이 탐지되면서 운행 시작 판정이 이루어지나, 다른 정류소에서 처음 잡히면 몇 번째 정류소인지 운행 시작 데이터에 함께 표기합니다.",
    ),
    (
        "운행 종료 판정",
        2,
        "차량이 마지막 정류소에 진입하거나, 차량이 API에서 사라진 경우 마지막으로 탐지된 API 시각(단말기를 끈 시간이 아님)",
    ),
    (
        "단말기로 판정하지 않는 이유",
        2,
        "사용자(회사)는 운전자가 단말기를 부주의로 일찍 켜거나, 끄는 것을 잊는 경우가 존재한다고 주장할 수 있기 때문입니다.\n즉, 최대한 보수적으로 판정했음에도 불법이 존재한다면 실제로는 불법횟수가 같거나 훨씬 많을 수 있다는 뜻입니다.",
    ),
    (
        "운행시간\n산정방식의\n한계",
        4,
        "차고지에서 출발 준비 및 단말기를 켠 뒤 차고지 승차대로 이동하고 승차대에서 승객을 승하차 하는 등의 업무시간과 차고지에서 첫 정류소까지 이동한 시간, 마지막정류소에서 차고지까지 이동하는 시간과 차고지 승객하차 및 주차하는데 소요된 시간은 운행시간으로 계산하지 않습니다. 그 시간들은 수치 데이터로 일률적으로 정할 수 없고 API값으로 판정할 마땅한 방법이 없음을 너그러이 양해해 주시기 바랍니다.",
    ),
    (
        "근로시간\n산정방식의\n한계",
        4,
        "불법 판정은 버스의 운행 시작, 운행 종료 시각으로 계산한 운행시간과 휴식시간만 사용합니다.\n주차ㆍ운행 전 준비ㆍ운행 후 정리ㆍ운행 사이의 검차ㆍ세차ㆍ연료 충전ㆍ차량 정비ㆍ배차 지시 수령ㆍ사용자의 지휘·감독 아래에 있는 대기시간 등도 명백한 근로시간이지만, 수치 데이터로 일률적으로 정할 수 없고 API값으로 판정할 마땅한 방법이 없어 근로시간 판정에 넣지 못함을 너그러이 양해해 주시기 바랍니다.",
    ),
    (
        "결론",
        2,
        "따라서 상기와 같은 사정을 종합해보자면, 실제 운행시간과 근로시간은 이 엑셀 데이터보다 길 수밖에 없고 실제 휴게시간은 이 엑셀 데이터보다 반드시 짧을 수밖에 없습니다.",
    ),
    ("■ 여객자동차운수사업법 판정 (바퀴마다)", 1, ""),
    (
        "근거",
        1,
        "여객자동차 운수사업법 제21조 제11항  https://www.law.go.kr/법령/여객자동차운수사업법/제21조",
    ),
    (
        "",
        1,
        "동법 시행규칙 제44조의6 제1항  https://www.law.go.kr/법령/여객자동차운수사업법시행규칙/제44조의6",
    ),
    (
        "내용",
        3,
        "시내버스는 1회 운행을 마친 뒤 10분 이상(1회 운행이 2시간 미만 소요되는 경우),\n운행시간이 2시간 이상이면 15분 이상,\n4시간 이상이면 30분 이상의 휴식시간을 보장해야 합니다.",
    ),
    (
        "계산 방법",
        2,
        "운행 = 도착시각 - 출발시각\n휴식 = 다음 출발시각 - 도착시각 (휴식이 위 기준보다 짧으면 불법)",
    ),
    ("■ 근로기준법 판정 (근무마다)", 1, ""),
    (
        "근거",
        1,
        "근로기준법 제50조(근로시간)  https://www.law.go.kr/법령/근로기준법/제50조",
    ),
    (
        "",
        1,
        "근로기준법 제54조 제1항 (휴게)  https://www.law.go.kr/법령/근로기준법/제54조",
    ),
    (
        "내용",
        3,
        "근로시간은 휴게시간을 제외하여 산정하고 사용자의 지휘ㆍ감독 아래에 있는 대기시간도 근로시간입니다.\n근로시간이 4시간인 경우 30분 이상, 8시간인 경우 1시간 이상의 휴게시간을 근로시간 도중에 주어야 합니다.\n4시간 이상 8시간 미만이면 30분 이상으로 봅니다(법제처 법령해석 15-0847, 2015. 12. 24.).",
    ),
    (
        "오전/오후\n근로시간",
        4,
        "교대 앞 바퀴들을 오전, 교대 뒤 바퀴들을 오후 근무로 보고, 오전과 오후의 각 운행시간의 합으로만 근로시간을 추정합니다. 상기된 검차ㆍ세차ㆍ연료 충전 등 그 밖의 다른 업무 시간과 사용자의 지휘ㆍ감독 아래에 있는 대기시간도 근로시간임이 명확하나, 그 시간은 개인마다 변동이 존재하고 API데이터 값으로는 증명할 수가 없어 이 프로그램에서는 근로시간으로 계산하지 못하게 되었음을 양해해 주십시오.",
    ),
    (
        "휴게시간",
        3,
        "같은 근무 안에서 바퀴와 바퀴 사이에 쉰 시간을 모두 더합니다.\n교대하는 사이, 첫 운행 전, 마지막 운행 뒤는 넣지 않습니다.\n근로기준법 제54조에 따라 휴게시간은 근로시간 도중에만 부여할 수 있습니다.",
    ),
    (
        "계산 방법",
        4,
        "총 운행이 8시간(480분) 이상인데 총 휴식이 60분 미만이거나,\n총 운행이 4시간(240분) 이상이고 8시간(480분) 미만인데 총 휴식이 30분 미만이면 불법입니다.\n총 운행 시간은 초까지 모두 더한 뒤 반올림하지 않고 분 단위로 내림합니다. 여기에 위의 다른 업무시간도 넣지 않았으므로, 이 근로시간은 가장 보수적으로 잡은 최소값입니다. 따라서 실제로는 불법이 더 많이 존재할 수 있습니다.",
    ),
];

/// 글의 이 부분에 링크를 건다 (주소가 글에 그대로 적힌 칸은 [`find_url`])
const CELL_LINKS: [(&str, &str); 2] = [
    (
        "법제처 법령해석 15-0847, 2015. 12. 24.",
        "https://www.moleg.go.kr/lawinfo/nwLwAnInfo.mo?mid=a10106020000&cs_seq=361090",
    ),
    (
        "고용노동부 개정 근로기준법 설명자료, 2026. 12.",
        "https://www.moel.go.kr/policy/policydata/view.do?bbs_seq=20261200141",
    ),
];

/// 열 폭(문자): 이름표·글·사이·이름표·글. 한글 엑셀(1문자 8px)에서 1920 화면에 100%로 다 보인다.
/// shortcut: 기본 글꼴이 Calibri인 영문 엑셀은 1문자 7px라 글이 잘릴 수 있다. 그런 사용자가 생기면 줄 수를 늘린다.
const INFO_WIDTHS: [f64; 5] = [14.625, 95.625, 2.625, 14.625, 101.625];
/// 글 한 줄 높이(pt)
const INFO_LINE: f64 = 17.25;

/// 출처(켰을 때)와 판정 기준을 한 시트에 좌우 표로 쓴다 (DBR D135).
fn write_criteria_sheet(wb: &mut Workbook, source: bool) -> Result<(), rust_xlsxwriter::XlsxError> {
    let own = |&(a, n, b): &Block| (a.to_owned(), n, b.to_owned());
    let mut left: Vec<(String, u32, String)> = Vec::new();
    if source {
        let rows = source_rows().into_iter();
        for (label, text) in rows.take_while(|(a, _)| *a != "■ 유의사항") {
            match left.last_mut() {
                // 아래 줄에 따로 있는 주소는 글 옆으로
                Some((.., above)) if label.is_empty() && text.starts_with("https://") => {
                    *above = format!("{above}  {text}");
                }
                _ if label.is_empty() && text.is_empty() => {}
                _ => {
                    left.push((label.to_owned(), 1, text.to_owned()));
                    if label == "■ 수집 방법" {
                        left.extend(METHOD.iter().map(own));
                    }
                }
            }
        }
        left.push(own(&PLACE));
    }
    left.extend(NOTES.iter().map(own));
    let right: Vec<_> = CRITERIA.iter().map(own).collect();

    let name = if source { INFO_SHEET } else { CRITERIA_SHEET };
    let ws = wb.add_worksheet();
    ws.set_name(name)?;
    let title = info_font()
        .set_font_size(16)
        .set_bold()
        .set_align(FormatAlign::VerticalCenter);
    ws.merge_range(0, 0, 0, 4, name, &title)?;
    let end = write_blocks(ws, 0, &left)?.max(write_blocks(ws, 3, &right)?);
    for (c, width) in (0u16..).zip(INFO_WIDTHS) {
        set_width(ws, c, width)?;
    }
    ws.set_row_height(0, 30)?;
    ws.set_row_height(1, 6)?;
    for r in 2..end {
        ws.set_row_height(r, INFO_LINE)?;
    }
    ws.set_screen_gridlines(false);
    ws.set_landscape();
    ws.set_paper_size(9); // A4
    ws.set_print_fit_to_pages(1, 1);
    ws.set_margins(0.28, 0.28, 0.28, 0.28, 0.3, 0.3);
    Ok(())
}

fn info_font() -> Format {
    Format::new().set_font_name("맑은 고딕").set_font_size(11)
}

/// 이름표 열 `col`과 그 오른쪽 글 열에 3행부터 칸들을 쌓고, 마지막 칸 다음 행을 돌려준다.
fn write_blocks(
    ws: &mut rust_xlsxwriter::Worksheet,
    col: u16,
    blocks: &[(String, u32, String)],
) -> Result<u32, rust_xlsxwriter::XlsxError> {
    let cell = info_font()
        .set_border(FormatBorder::Thin)
        .set_border_color(0x00BF_BFBF)
        .set_align(FormatAlign::VerticalCenter);
    let head = cell.clone().set_bold().set_background_color(0x00DD_EBF7);
    let label = cell
        .clone()
        .set_align(FormatAlign::Center)
        .set_background_color(0x00F2_F2F2)
        .set_text_wrap();
    let body = cell.set_align(FormatAlign::Left).set_text_wrap();
    let plain = info_font();
    let link = info_font()
        .set_font_color(0x0005_63C1)
        .set_underline(FormatUnderline::Single);

    let mut row = 2;
    for (i, (name, lines, text)) in blocks.iter().enumerate() {
        if name.starts_with('■') {
            // 항목 사이는 한 줄 띈다
            row += u32::from(i > 0);
            ws.merge_range(row, col, row, col + 1, name, &head)?;
            row += 1;
            continue;
        }
        if !name.is_empty() {
            // 이름표는 이어지는 칸까지 덮는다
            let more = blocks[i + 1..].iter().take_while(|b| b.0.is_empty());
            let last = row + lines + more.map(|b| b.1).sum::<u32>() - 1;
            write_merged(ws, row, last, col, name, &label)?;
        }
        write_merged(ws, row, row + lines - 1, col + 1, text, &body)?;
        let found = find_url(text).map(|u| (u, u));
        let found = found.or_else(|| CELL_LINKS.into_iter().find(|(s, _)| text.contains(s)));
        if let Some((shown, url)) = found
            && let Some((before, after)) = text.split_once(shown)
        {
            // 링크는 칸 전체에 걸리고, 색과 밑줄은 `shown`에만
            ws.write_url_with_format(row, col + 1, Url::new(url).set_text(text), &body)?;
            let parts: Vec<_> = [(&plain, before), (&link, shown), (&plain, after)]
                .into_iter()
                .filter(|(_, s)| !s.is_empty())
                .collect();
            ws.write_rich_string_with_format(row, col + 1, &parts, &body)?;
        }
        row += lines;
    }
    Ok(row)
}

/// 한 열의 `first`~`last` 행을 한 칸으로 합쳐 쓴다 (한 행이면 그냥 쓴다).
fn write_merged(
    ws: &mut rust_xlsxwriter::Worksheet,
    first: u32,
    last: u32,
    col: u16,
    text: &str,
    format: &Format,
) -> Result<(), rust_xlsxwriter::XlsxError> {
    if first == last {
        ws.write_string_with_format(first, col, text, format)?;
    } else {
        ws.merge_range(first, col, last, col, text, format)?;
    }
    Ok(())
}

/// 출처 시트의 두 열 (원본 【6-44】). 데이터셋은 실제로 부르는 두 서비스만 (DBR D142)
fn source_rows() -> [(&'static str, &'static str); 16] {
    [
        ("■ 출처 표시", ""),
        ("출처", "서울특별시(미래첨단교통과)"),
        ("제공처", "공공데이터포털"),
        ("", "https://www.data.go.kr"),
        (
            "이용허락범위",
            "공공누리 제1유형(출처표시) / 제3자 권리 포함 : 저작권 표시",
        ),
        (
            "이용 데이터셋",
            "서울특별시_버스위치정보조회 서비스 (15000332)",
        ),
        ("", "https://www.data.go.kr/data/15000332/openapi.do"),
        ("", "서울특별시_노선정보조회 서비스 (15000193)"),
        ("", "https://www.data.go.kr/data/15000193/openapi.do"),
        ("", ""),
        ("■ 수집 방법", ""),
        ("소스 코드", "https://github.com/metapbl/BusR"),
        ("", ""),
        ("■ 유의사항", ""),
        (
            "",
            "실시간 API 응답을 기록한 것으로 통신 상태에 따라 누락·오차가 있을 수 있습니다.",
        ),
        (
            "",
            "본 자료를 외부에 제공·공표할 때에는 위 출처를 함께 표기하시기 바랍니다.",
        ),
    ]
}

/// 출처 시트를 지금 위치에 쓴다. URL이 든 칸에는 링크를 건다.
fn write_source_sheet(wb: &mut Workbook) -> Result<(), rust_xlsxwriter::XlsxError> {
    let bold = Format::new().set_bold();
    let link = Format::new()
        .set_font_color(0x0005_63C1)
        .set_underline(FormatUnderline::Single);
    let ws = wb.add_worksheet();
    ws.set_name(SOURCE_SHEET)?;
    for (r, (a, b)) in (0u32..).zip(source_rows()) {
        if a.starts_with('■') {
            ws.write_string_with_format(r, 0, a, &bold)?;
        } else if !a.is_empty() {
            ws.write_string(r, 0, a)?;
        }
        if let Some(url) = find_url(b) {
            ws.write_url_with_format(r, 1, Url::new(url).set_text(b), &link)?;
        } else if !b.is_empty() {
            ws.write_string(r, 1, b)?;
        }
    }
    set_width(ws, 0, 18.0)?;
    set_width(ws, 1, 78.0)
}

/// 글자 안의 첫 URL (원본 정규식 `https?://\S+`).
fn find_url(text: &str) -> Option<&str> {
    let start = ["http://", "https://"]
        .iter()
        .filter_map(|p| text.find(p))
        .min()?;
    let rest = &text[start..];
    Some(rest.split(char::is_whitespace).next().unwrap_or(rest))
}

fn row_num(r: usize) -> Result<u32, rust_xlsxwriter::XlsxError> {
    u32::try_from(r).map_err(|_too_many| rust_xlsxwriter::XlsxError::RowColumnLimitError)
}

/// 파일에 적히는 폭이 원본(openpyxl)처럼 `width` 그대로가 되게 픽셀로 준다 (1문자 = 7px).
fn set_width(
    ws: &mut rust_xlsxwriter::Worksheet,
    col: u16,
    width: f64,
) -> Result<(), rust_xlsxwriter::XlsxError> {
    // shortcut: 1/7 단위가 아닌 폭은 가장 가까운 1/7로 적힌다. 기록 프로그램은 정수 폭만 쓴다.
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "열 폭은 0~255 문자"
    )]
    let px = (width * 7.0).round() as u32;
    ws.set_column_width_pixels(col, px)?;
    Ok(())
}
