//! `_완료`의 노선 분석 탭이 대진여객운행분석기 v2.4 결과(`fixtures/analysis/*_분석완료.xlsx`)와 셀 단위로 같은지 (D004, D092).

use std::collections::HashMap;
use std::fs::{self, File};
use std::path::{Path, PathBuf};

use busr_core::analyze::{Cell, RouteRules, analyze};
use busr_core::xlsx::{column_widths, read_done, sheet_xml, write_live, zip_text};
use calamine::{BorderStyle, Data, FillPattern, Reader, Style, Xlsx, open_workbook};
use quick_xml::XmlVersion;
use quick_xml::events::Event;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/analysis")
        .join(name)
}

/// 기준 파일을 만들 때 쓴 v2.4 규칙 = 기록 프로그램 기본값 (하루 운행 횟수, 교대 회차)
fn default_rules() -> RouteRules {
    [
        ("110A고려대", (6, 3)),
        ("110B국민대", (6, 3)),
        ("143", (4, 2)),
        ("162", (6, 3)),
        ("1020", (10, 5)),
        ("1113", (14, 7)),
    ]
    .into_iter()
    .map(|(r, v)| (r.to_owned(), v))
    .collect()
}

/// 기준 파일의 시트별 칸 (수식이 있으면 수식, 없으면 값)
fn golden(path: &Path) -> Vec<(String, Vec<Vec<Cell>>)> {
    let mut wb: Xlsx<_> = open_workbook(path).expect("기준 파일 열기");
    wb.sheet_names()
        .into_iter()
        .map(|sheet| {
            let values = wb.worksheet_range(&sheet).expect("값 읽기");
            let formulas = wb.worksheet_formula(&sheet).expect("수식 읽기");
            // 수식만 있는 칸은 값 범위에 안 잡히므로 두 범위 중 큰 끝을 쓴다
            let (vr, vc) = values.end().expect("빈 시트");
            let (fr, fc) = formulas.end().unwrap_or((0, 0));
            let (rows, cols) = (vr.max(fr), vc.max(fc));
            let grid = (0..=rows)
                .map(|r| {
                    (0..=cols)
                        .map(|c| match formulas.get_value((r, c)) {
                            Some(f) if !f.is_empty() => Cell::Formula(f.clone()),
                            _ => match values.get_value((r, c)) {
                                None | Some(Data::Empty) => Cell::Empty,
                                Some(v) => Cell::Text(v.to_string()),
                            },
                        })
                        .collect()
                })
                .collect();
            (sheet, grid)
        })
        .collect()
}

#[test]
#[ignore = "대진 v2.4 기준 파일 — busr 서울 v1.0 기준으로 바꿈 (계획 1 작업 6·7)"]
fn analyze_values_match_v24_golden() {
    for (day, illegal) in [("20261202", 1), ("20261205", 30), ("20261206", 2)] {
        let (records, _) =
            read_done(&fixture(&format!("대진여객운행기록_{day}_완료.xlsx"))).unwrap();
        let got = analyze(records, &[], &default_rules()).unwrap();
        let want = golden(&fixture(&format!("대진여객운행기록_{day}_분석완료.xlsx")));
        let names: Vec<_> = got.sheets.iter().map(|s| s.name.as_str()).collect();
        let want_names: Vec<_> = want.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, want_names, "{day} 시트 순서");
        for (sheet, (name, grid)) in got.sheets.iter().zip(&want) {
            let cells = sheet.cells();
            assert_eq!(cells.len(), grid.len(), "{day} {name} 행 수");
            for (r, (a, b)) in cells.iter().zip(grid).enumerate() {
                assert_eq!(a, b, "{day} {name} {}행", r + 1);
            }
        }
        assert_eq!(got.illegal, illegal, "{day} 불법 횟수");
    }
}

#[test]
#[ignore = "대진 v2.4 기준 파일 — busr 서울 v1.0 기준으로 바꿈 (계획 1 작업 6·7)"]
fn analyze_values_route_without_trip_count_has_no_h_column() {
    let (records, _) = read_done(&fixture("대진여객운행기록_20261202_완료.xlsx")).unwrap();
    let mut rules = default_rules();
    rules.remove("143");
    let got = analyze(records, &[], &rules).unwrap();
    let sheet = got.sheets.iter().find(|s| s.name == "143").unwrap();
    assert!(!sheet.judge && sheet.short_cars.is_empty());
    assert!(sheet.cells().iter().all(|row| row.len() == 7));
    assert!(
        got.sheets
            .iter()
            .filter(|s| s.name != "143")
            .all(|s| s.cells()[0].len() == 8)
    );
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("dbr-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("임시 폴더");
    dir
}

/// 칸 서식 비교용 요약. v2.4 머리글은 이름·크기·색 없는 굵은 글꼴(엑셀 기본 글꼴: 검정)이고 `rust_xlsxwriter`는 Calibri 11·테마 검정을 적는다.
/// 그래서 글꼴 이름·크기는 빼고, 색이 없으면 검정(0)으로 본다.
fn style_key(s: Option<&Style>) -> String {
    let default = Style::default();
    let s = s.unwrap_or(&default);
    let rgb = |c: calamine::Color| c.to_argb() & 0x00FF_FFFF;
    let font = s.font.as_ref();
    let fill = s
        .fill
        .as_ref()
        .filter(|f| f.pattern == FillPattern::Solid)
        .and_then(calamine::Fill::get_color)
        .map(rgb);
    let align = s.alignment.as_ref().map(|a| (a.horizontal, a.vertical));
    let borders = s.borders.as_ref().map(|b| {
        [b.left.style, b.right.style, b.top.style, b.bottom.style].map(|x| {
            if x == BorderStyle::None {
                None
            } else {
                Some(x)
            }
        })
    });
    let num = s
        .number_format
        .as_ref()
        .map(|n| n.format_code.as_str())
        .filter(|c| *c != "General")
        .unwrap_or("");
    format!(
        "bold={:?} color={:?} fill={fill:?} align={align:?} border={borders:?} num={num}",
        font.is_some_and(calamine::Font::is_bold),
        font.and_then(|f| f.color).map_or(0, rgb),
    )
}

fn styles(path: &Path, sheet: &str) -> HashMap<(u32, u32), String> {
    let mut wb: Xlsx<_> = open_workbook(path).expect("열기");
    let range = wb.worksheet_style(sheet).expect("서식 읽기");
    let (rows, cols) = range.end().unwrap_or((0, 0));
    (0..=rows)
        .flat_map(|r| (0..=cols).map(move |c| (r, c)))
        .map(|p| (p, style_key(range.get(p))))
        .collect()
}

/// 작은 XML 나무 (조건부 서식 비교용)
#[derive(Default)]
struct Node {
    name: String,
    attrs: HashMap<String, String>,
    text: String,
    kids: Vec<Node>,
}

impl Node {
    fn parse(xml: &str) -> Node {
        let mut reader = quick_xml::Reader::from_str(xml);
        let mut stack = vec![Node::default()];
        loop {
            let ev = reader.read_event().expect("XML");
            match ev {
                Event::Start(ref e) | Event::Empty(ref e) => {
                    let node = Node {
                        name: e.local_name().as_ref().to_owned(),
                        attrs: e
                            .attributes()
                            .map(|a| {
                                let a = a.expect("속성");
                                let v = a.normalized_value(XmlVersion::Implicit1_0).expect("값");
                                (a.key.local_name().as_ref().to_owned(), v.into_owned())
                            })
                            .collect(),
                        ..Node::default()
                    };
                    if matches!(ev, Event::Start(_)) {
                        stack.push(node);
                    } else {
                        stack.last_mut().expect("부모").kids.push(node);
                    }
                }
                Event::End(_) => {
                    let node = stack.pop().expect("요소");
                    stack.last_mut().expect("부모").kids.push(node);
                }
                Event::Text(t) => {
                    let t = t.xml10_content();
                    stack.last_mut().expect("요소").text.push_str(&t);
                }
                Event::GeneralRef(r) => {
                    let name: &str = r.as_ref();
                    let ch = quick_xml::escape::resolve_predefined_entity(name).expect("엔티티");
                    stack.last_mut().expect("요소").text.push_str(ch);
                }
                Event::Eof => return stack.pop().expect("뿌리"),
                Event::CData(_)
                | Event::Comment(_)
                | Event::Decl(_)
                | Event::PI(_)
                | Event::DocType(_) => {}
            }
        }
    }

    fn all<'a>(&'a self, name: &str, out: &mut Vec<&'a Node>) {
        for k in &self.kids {
            if k.name == name {
                out.push(k);
            }
            k.all(name, out);
        }
    }

    fn find(&self, name: &str) -> Vec<&Node> {
        let mut out = Vec::new();
        self.all(name, &mut out);
        out
    }

    fn attr(&self, key: &str) -> &str {
        self.attrs.get(key).map_or("", String::as_str)
    }
}

/// 조건부 서식 요약: (범위, 우선순위, 멈춤, 수식, 굵게, 글자색, 채우기색)
fn conditional_formats(path: &Path, sheet: &str) -> Vec<String> {
    let mut zip = zip::ZipArchive::new(File::open(path).expect("열기")).expect("zip");
    let styles = Node::parse(&zip_text(&mut zip, "xl/styles.xml").expect("styles.xml"));
    let dxfs = styles.find("dxf");
    let rgb = |n: Option<&&Node>| n.map(|n| n.attr("rgb")[2..].to_owned());
    let ws = Node::parse(&sheet_xml(path, sheet).expect("시트"));
    let mut out = Vec::new();
    for cf in ws.find("conditionalFormatting") {
        for rule in cf.find("cfRule") {
            let dxf = dxfs[rule.attr("dxfId").parse::<usize>().expect("dxfId")];
            let bold = dxf.find("b").first().is_some_and(|b| b.attr("val") != "0");
            let font_color = dxf
                .find("font")
                .first()
                .and_then(|f| rgb(f.find("color").first()));
            out.push(format!(
                "{} p={} stop={} f={} bold={bold} font={font_color:?} fill={:?}",
                cf.attr("sqref"),
                rule.attr("priority"),
                matches!(rule.attr("stopIfTrue"), "1" | "true"),
                rule.find("formula").first().map_or("", |f| f.text.as_str()),
                rgb(dxf.find("bgColor").first()),
            ));
        }
    }
    out
}

#[test]
#[ignore = "대진 v2.4 기준 파일 — busr 서울 v1.0 기준으로 바꿈 (계획 1 작업 6·7)"]
fn analyze_format_matches_v24_golden() {
    let dir = temp_dir("analyze-format");
    for (day, illegal) in [("20261202", 1), ("20261205", 30), ("20261206", 2)] {
        // 기록 프로그램처럼 원자료 탭 뒤에 분석 탭을 쓴다 (열 폭은 원자료 탭에서)
        let (records, _) =
            read_done(&fixture(&format!("대진여객운행기록_{day}_완료.xlsx"))).unwrap();
        let analysis = analyze(records.clone(), &[], &default_rules()).unwrap();
        assert_eq!(analysis.illegal, illegal, "{day} 불법 횟수");
        let out = dir.join(format!("대진여객운행기록_{day}_완료.xlsx"));
        let data = vec![(
            format!("{day} 전체데이터(시간순)"),
            records.iter().collect(),
        )];
        write_live(&data, &[], Some(&analysis), None, &out).unwrap();
        let want = fixture(&format!("대진여객운행기록_{day}_분석완료.xlsx"));

        let (got_cells, want_cells) = (golden(&out), golden(&want));
        assert_eq!(got_cells.len(), want_cells.len() + 1, "{day} 시트 수");
        for ((name, g), (want_name, w)) in got_cells[1..].iter().zip(&want_cells) {
            assert_eq!(name, want_name, "{day} 시트 순서");
            assert_eq!(g, w, "{day} {name} 칸 값·수식");

            let (gs, ws) = (styles(&out, name), styles(&want, name));
            let default = style_key(None);
            let mut keys: Vec<_> = gs.keys().chain(ws.keys()).copied().collect();
            keys.sort_unstable();
            keys.dedup();
            for p in keys {
                assert_eq!(
                    gs.get(&p).unwrap_or(&default),
                    ws.get(&p).unwrap_or(&default),
                    "{day} {name} 서식 (행 {}, 열 {})",
                    p.0 + 1,
                    p.1 + 1
                );
            }
            // C(정류소 순번)·H(판정 불가)는 넓혔다 (D093)
            let other = |w: Vec<(u16, f64)>| {
                w.into_iter()
                    .filter(|(c, _)| ![2, 7].contains(c))
                    .collect::<Vec<_>>()
            };
            assert_eq!(
                other(column_widths(&out, name).unwrap()),
                other(column_widths(&want, name).unwrap()),
                "{day} {name} 열 폭"
            );
            assert_eq!(
                conditional_formats(&out, name),
                conditional_formats(&want, name),
                "{day} {name} 조건부 서식"
            );
        }
    }
    fs::remove_dir_all(&dir).unwrap();
}

// ── 누락 행 (D093) ──

fn rec(time: &str, kind: &str, stop: &str) -> busr_core::xlsx::Record {
    busr_core::xlsx::Record {
        time: time.into(),
        kind: kind.into(),
        stop: stop.into(),
        route: "R".into(),
        car: "C1".into(),
    }
}

fn rules(trips: usize) -> RouteRules {
    [("R".to_owned(), (trips, 0))].into()
}

/// (A, B, C) 열, G·H 칸, 불법 횟수
type View = (Vec<(String, String, String)>, Vec<Vec<Cell>>, usize);

/// 차량 C1의 (A, B, C) 열과 G·H 칸
fn view(
    records: Vec<busr_core::xlsx::Record>,
    observed: &[busr_core::xlsx::Record],
    trips: usize,
) -> View {
    let got = analyze(records, observed, &rules(trips)).expect("분석");
    let sheet = &got.sheets[0];
    let rows = sheet
        .rows
        .iter()
        .map(|r| (r.time.clone(), r.kind.clone(), r.stop.clone()))
        .collect();
    let gh = sheet
        .cells()
        .into_iter()
        .skip(1)
        .map(|row| row[6..].to_vec())
        .collect();
    (rows, gh, got.illegal)
}

fn t(s: &str) -> String {
    format!("2026-12-09 {s}:00")
}

fn row3(a: &str, b: &str, c: &str) -> (String, String, String) {
    (a.into(), b.into(), c.into())
}

#[test]
fn missing_arrival_without_observation_cannot_be_judged() {
    let records = vec![
        rec(&t("08:00"), "운행시작", "A (01001)"),
        rec(&t("10:00"), "운행시작", "A (01001)"),
        rec(&t("12:00"), "운행종료", "F (01006)"),
    ];
    let (rows, gh, illegal) = view(records, &[], 2);
    assert_eq!(
        rows,
        [
            row3(&t("08:00"), "운행시작", "A (01001)"),
            row3("도착 API 누락", "운행종료", ""),
            row3(&t("10:00"), "운행시작", "A (01001)"),
            row3(&t("12:00"), "운행종료", "F (01006)"),
        ],
        "바퀴 수 미달·차량 빠짐 없이 4행"
    );
    assert_eq!(
        gh[0][0],
        Cell::Formula(r#"IF(E3<>E2, "운행 끝", "확인 불가")"#.into())
    );
    assert_eq!(
        gh[1][0],
        Cell::Formula(r#"IF(E4<>E3, "운행 끝", "확인 불가")"#.into())
    );
    let Cell::Formula(h) = &gh[1][1] else {
        panic!()
    };
    assert!(h.contains(r#"IF(G3="확인 불가", "판정 불가""#), "{h}");
    assert_eq!(
        gh[2][0],
        Cell::Formula(r#"IF(E5<>E4, "운행 끝", INT((A5-A4)*1440))"#.into())
    );
    assert_eq!(illegal, 0);
}

#[test]
fn missing_arrival_filled_from_observation_is_judged() {
    // 08:00 출발 → 09:55 마지막 본 3번째 정류소 → 10:00 다음 출발: 운행 115분 뒤 5분 휴식이라 불법
    let records = vec![
        rec(&t("08:00"), "운행시작", "A (01001)"),
        rec(&t("10:00"), "운행시작", "A (01001)"),
        rec(&t("12:00"), "운행종료", "F (01006)"),
    ];
    let observed = [
        rec(&t("07:00"), "도착 누락", "E (01005) · 5번째"),
        rec(&t("09:30"), "도착 누락", "B (01002) · 2번째"),
        rec(&t("09:55"), "도착 누락", "C (01003) · 3번째"),
    ];
    let (rows, gh, illegal) = view(records, &observed, 2);
    assert_eq!(rows[1], row3(&t("09:55"), "운행종료", "C (01003) · 3번째"));
    assert_eq!(
        gh[1][0],
        Cell::Formula(r#"IF(E4<>E3, "운행 끝", INT((A4-A3)*1440))"#.into())
    );
    let Cell::Formula(h) = &gh[1][1] else {
        panic!()
    };
    assert!(!h.contains("판정 불가"), "정식 판정: {h}");
    assert_eq!(illegal, 1);
}

#[test]
fn missing_departure_row_and_certain_illegal() {
    // 도착→도착: 출발 행을 넣는다. 그 뒤 11:00 도착은 앞 운행시간을 몰라도 5분 휴식이면 불법 확정
    let records = vec![
        rec(&t("08:00"), "운행시작", "A (01001)"),
        rec(&t("09:00"), "운행종료", "F (01006)"),
        rec(&t("11:00"), "운행종료", "F (01006)"),
        rec(&t("11:05"), "운행시작", "A (01001)"),
        rec(&t("12:00"), "운행종료", "F (01006)"),
    ];
    let (rows, gh, illegal) = view(records, &[], 3);
    assert_eq!(rows[2], row3("출발 API 누락", "운행시작", ""));
    assert_eq!(rows.len(), 6);
    let Cell::Formula(h) = &gh[3][1] else {
        panic!()
    };
    assert!(
        h.contains(r#"IF(G4="확인 불가", IF(G5 < 10, "불법", "판정 불가")"#),
        "{h}"
    );
    assert_eq!(illegal, 1);
}

#[test]
#[ignore = "대진 v2.4 기준 파일 — busr 서울 v1.0 기준으로 바꿈 (계획 1 작업 6·7)"]
fn missing_rows_in_real_days_keep_cars() {
    // 실제 기록(누락 포함 원본)의 출발→출발 6곳: 차량이 빠지지 않고 도착 API 누락 행이 들어간다
    let mut total = 0;
    for (day, want) in [("20261202", 3), ("20261205", 2), ("20261206", 1)] {
        let path = fixture(&format!("missing/대진여객운행기록_{day}_완료.xlsx"));
        let (records, _) = read_done(&path).unwrap();
        let got = analyze(records, &[], &default_rules()).unwrap();
        let missing: Vec<_> = got
            .sheets
            .iter()
            .flat_map(|s| s.rows.iter().filter(|r| busr_core::analyze::is_missing(r)))
            .collect();
        assert_eq!(missing.len(), want, "{day}");
        assert!(missing.iter().all(|r| r.time == "도착 API 누락"));
        total += want;
    }
    assert_eq!(total, 6);
}
