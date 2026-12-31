//! 노선 분석이 원본 분석기와 같은지 (D020, D021): 바퀴별 운행·휴식은 서울버스운행분석기 v1.0(`*_분석완료.xlsx`)과,
//! 불법 판정·교대·바퀴 수 미달은 시험용 운행 횟수·교대를 준 대진여객운행분석기 v2.4(`*_판정완료.xlsx`)와.
//! 기준 파일은 파이썬 분석기로 만들어 둔 것이다(차량번호가 있어 커밋하지 않음, 이 PC에서만. 만든 도구는 `096e18e`의 `tools/make_analysis_golden.py`).

use std::collections::HashMap;
use std::fs::{self, File};
use std::path::{Path, PathBuf};

use busr_core::analyze::{Cell, Form, Part, RouteRules, Shift, Span, Verdict, Work, analyze};
use busr_core::xlsx::{
    CRITERIA_SHEET, Record, RouteInfo, column_widths, read_done, sheet_xml, write_live, zip_text,
};
use calamine::{BorderStyle, Data, FillPattern, Reader, Style, Xlsx, open_workbook};
use quick_xml::XmlVersion;
use quick_xml::events::Event;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/analysis")
        .join(name)
}

/// 기준 파일 이름 앞부분: 650 평일·토·일, 9401 평일, 두 노선을 합친 다중 노선. v2.4가 센 불법 횟수
const DAYS: [(&str, usize); 5] = [
    ("운행기록_간선_650_20261125", 0),
    ("운행기록_간선_650_20261205", 1),
    ("운행기록_간선_650_20261129", 0),
    ("운행기록_광역_9401_20260924", 0),
    ("운행기록_간선_650_외1_20261125", 0),
];

/// v2.4 기준 파일을 만들 때 준 시험용 (하루 운행 횟수, 교대 회차)
fn default_rules() -> RouteRules {
    [("650", (5, 3)), ("9401", (5, 2))]
        .map(|(r, v)| (r.to_owned(), v))
        .into()
}

fn records(day: &str) -> Vec<Record> {
    read_done(&fixture(&format!("{day}_완료.xlsx")))
        .expect("기록 읽기")
        .0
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
fn trips_match_v10_golden() {
    // 운행 횟수·교대를 넣지 않은 노선: v1.0처럼 모든 차량이 남고 바퀴별 운행·휴식이 같다. 불법·교대는 없다
    for (day, _) in DAYS {
        let got = analyze(records(day), &[], &RouteRules::new()).unwrap();
        assert_eq!(got.counts(), None, "{day}");
        let want = golden(&fixture(&format!("{day}_분석완료.xlsx")));
        assert_eq!(got.sheets.len(), want.len(), "{day}");
        for (sheet, (name, grid)) in got.sheets.iter().zip(&want) {
            assert_eq!(&sheet.name, name, "{day} 시트 순서");
            assert!(!sheet.judge && sheet.shifts().is_empty() && sheet.short_cars.is_empty());
            let spans: Vec<_> = sheet
                .trips()
                .iter()
                .flat_map(|t| {
                    assert_eq!(t.verdict, None);
                    [(t.start.clone(), t.run), (t.end.clone(), t.rest)]
                })
                .collect();
            assert_eq!(spans, v10_spans(&grid[1..]), "{day} {name}");
        }
    }
}

/// v1.0 노선 탭의 행마다 (기록, G칸 값). 수식이 정한 모양인지 보고 그 뜻대로 셈한다 (기준 파일에는 셈한 값이 없다)
fn v10_spans(rows: &[Vec<Cell>]) -> Vec<(Record, Span)> {
    let text = |c: &Cell| match c {
        Cell::Text(s) => s.clone(),
        Cell::Empty | Cell::Formula(_) => panic!("글자가 아님: {c:?}"),
    };
    let record = |r: &[Cell]| Record {
        time: text(&r[0]),
        kind: text(&r[1]),
        stop: text(&r[2]),
        route: text(&r[3]),
        car: text(&r[4]),
    };
    let at = |r: &Record| {
        chrono::NaiveDateTime::parse_from_str(&r.time, "%Y-%m-%d %H:%M:%S").expect("시각")
    };
    let mut out = Vec::new();
    for (k, row) in rows.iter().enumerate() {
        let (rec, i, n) = (record(row), k + 2, k + 3);
        let span = if let Some(next) = rows.get(k + 1).map(|r| record(r)) {
            let formula = format!(r#"IF(E{n}<>E{i}, "운행 끝", INT((A{n}-A{i})*1440))"#);
            assert_eq!(row[6], Cell::Formula(formula));
            if next.car == rec.car {
                Span::Minutes((at(&next) - at(&rec)).num_seconds() / 60)
            } else {
                Span::End
            }
        } else {
            assert_eq!(row[6], Cell::Text("운행 끝".into()));
            Span::End
        };
        out.push((rec, span));
    }
    out
}

#[test]
fn analyze_values_match_v24_golden() {
    for (day, illegal) in DAYS {
        let got = analyze(records(day), &[], &default_rules()).unwrap();
        let want = golden(&fixture(&format!("{day}_판정완료.xlsx")));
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
fn only_routes_with_trips_and_shift_are_judged() {
    // 둘 중 하나라도 없거나 교대가 횟수보다 뒤면 판정하지 않고 차량도 빼지 않는다 (D021)
    let day = "운행기록_간선_650_외1_20261125";
    let count = |route: &str| records(day).iter().filter(|r| r.route == route).count();
    for rule in [
        None,
        Some((5, 0)),
        Some((0, 3)),
        Some((0, 0)),
        Some((5, 5)),
        Some((2, 3)),
    ] {
        let mut rules = default_rules();
        rules.remove("650");
        rules.extend(rule.map(|v| ("650".to_owned(), v)));
        let got = analyze(records(day), &[], &rules).unwrap();
        let [a, b] = &got.sheets[..] else {
            panic!("{rule:?}");
        };
        assert!(!a.judge && a.limit.is_none() && a.short_cars.is_empty());
        assert!(a.shifts().is_empty() && a.trips().iter().all(|t| t.verdict.is_none()));
        assert_eq!(a.rows.len(), count("650"), "{rule:?}");
        assert!(b.judge && !b.shifts().is_empty(), "입력한 노선은 판정");
    }
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("busr-{name}-{}", std::process::id()));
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
fn analyze_format_matches_v24_golden() {
    let dir = temp_dir("analyze-format");
    for (day, illegal) in DAYS {
        // 기록 프로그램처럼 원자료 탭 뒤에 분석 탭을 쓴다 (열 폭은 원자료 탭에서)
        let records = records(day);
        let analysis = analyze(records.clone(), &[], &default_rules()).unwrap();
        assert_eq!(analysis.illegal, illegal, "{day} 불법 횟수");
        let out = dir.join(format!("{day}_완료.xlsx"));
        let data = vec![("전체데이터(시간순)".to_owned(), records.iter().collect())];
        write_live(&data, &[], Some(&analysis), false, &out).unwrap();
        let want = fixture(&format!("{day}_판정완료.xlsx"));

        let (got_cells, want_cells) = (golden(&out), golden(&want));
        // 분석 탭이 앞, 원자료 탭이 뒤 (DBR D101)
        assert_eq!(got_cells.len(), want_cells.len() + 1, "{day} 시트 수");
        for ((name, g), (want_name, w)) in got_cells.iter().zip(&want_cells) {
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
            // C(정류소 순번)·H(판정 불가)는 넓혔다 (DBR D093)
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

/// 바퀴 판정에서 센 불법 수
fn trip_illegal(a: &busr_core::analyze::Analysis) -> usize {
    a.sheets
        .iter()
        .flat_map(busr_core::analyze::RouteSheet::trips)
        .filter(|t| t.verdict == Some(Verdict::Illegal))
        .count()
}

#[test]
fn trips_agree_with_v24_on_golden_days() {
    // 바퀴당 한 행(DBR D103)의 판정이 v2.4 두 행 판정과 같은 불법 수를 낸다
    for (day, illegal) in DAYS {
        let got = analyze(records(day), &[], &default_rules()).unwrap();
        assert_eq!(got.illegal, illegal, "{day}");
        assert_eq!(trip_illegal(&got), illegal, "{day}");
        for sheet in &got.sheets {
            let trips = sheet.trips();
            assert_eq!(trips.len() * 2, sheet.rows.len(), "{day} {}", sheet.name);
            assert!(
                trips
                    .iter()
                    .all(|t| t.start.kind == "운행시작" && t.end.kind == "운행종료")
            );
        }
    }
}

#[test]
fn trips_have_shift_end_and_short_values() {
    let at = |car: &str, time: &str, kind: &str| Record {
        car: car.into(),
        ..rec(&t(time), kind, "A (01001)")
    };
    let records = vec![
        at("C1", "08:00", "운행시작"),
        at("C1", "09:00", "운행종료"),
        at("C1", "09:05", "운행시작"),
        at("C1", "11:30", "운행종료"),
        at("C1", "12:00", "운행시작"),
        at("C1", "16:10", "운행종료"),
        at("C2", "08:30", "운행시작"),
        at("C2", "09:30", "운행종료"),
    ];
    let rules: RouteRules = [("R".to_owned(), (3, 2))].into();
    let got = analyze(records, &[], &rules).unwrap();
    let values: Vec<_> = got.sheets[0]
        .trips()
        .iter()
        .map(|t| (t.start.car.clone(), t.run, t.rest, t.verdict))
        .collect();
    assert_eq!(
        values,
        [
            // 1시간 운행 뒤 5분 휴식: 불법
            (
                "C1".into(),
                Span::Minutes(60),
                Span::Minutes(5),
                Some(Verdict::Illegal)
            ),
            // 2바퀴째가 교대 회차
            ("C1".into(), Span::Minutes(145), Span::Shift, None),
            ("C1".into(), Span::Minutes(250), Span::End, None),
            // 1바퀴뿐인 차: 바퀴 수 미달, 판정 없음
            ("C2".into(), Span::Minutes(60), Span::Short, None),
        ]
    );
    assert_eq!(got.illegal, 1);
}

#[test]
fn rest_limits_change_at_two_and_four_hours() {
    // 운행 2시간 미만 10분, 2시간 이상 15분, 4시간 이상 30분: 1분 모자라면 불법, 딱 맞으면 정상
    for (run, need) in [(119, 10), (120, 15), (239, 15), (240, 30)] {
        for (rest, want) in [(need - 1, Verdict::Illegal), (need, Verdict::Legal)] {
            let hm = |m: i64| t(&format!("{:02}:{:02}", 5 + m / 60, m % 60));
            let records = vec![
                rec(&hm(0), "운행시작", "A (01001)"),
                rec(&hm(run), "운행종료", "F (01006)"),
                rec(&hm(run + rest), "운행시작", "A (01001)"),
                rec(&hm(run + rest + 60), "운행종료", "F (01006)"),
                rec(&t("20:00"), "운행시작", "A (01001)"),
                rec(&t("21:00"), "운행종료", "F (01006)"),
            ];
            let got = analyze(records, &[], &rules(2)).unwrap();
            let trips = got.sheets[0].trips();
            assert_eq!(trips[0].verdict, Some(want), "{run}·{rest}");
            assert_eq!(got.illegal, usize::from(want == Verdict::Illegal));
        }
    }
}

#[test]
#[expect(clippy::too_many_lines, reason = "탭 하나의 칸을 위에서부터 본다")]
fn trip_tab_has_date_route_info_and_one_row_per_trip() {
    let dir = temp_dir("analyze-trips");
    let records = records("운행기록_간선_650_20261125");
    let mut analysis = analyze(records.clone(), &[], &default_rules()).unwrap();
    analysis.form = Form::Trips;
    let i = analysis
        .sheets
        .iter()
        .position(|s| s.name == "650")
        .unwrap();
    analysis.sheets[i].info = Some(RouteInfo {
        kind: "간선".into(),
        length: "62.2".into(),
        stops: 113,
        first: "기점 (01001)".into(),
        last: "종점 (01002)".into(),
        hours: "첫차 04:00  ·  막차 22:10  ·  배차간격 6분".into(),
    });
    let first = analysis.sheets[i].trips()[0].clone();
    let out = dir.join("done.xlsx");
    let data = vec![(
        "2026-11-25 전체데이터(시간순)".to_owned(),
        records.iter().collect(),
    )];
    write_live(&data, &[], Some(&analysis), false, &out).unwrap();
    let sheets = golden(&out);
    let (_, grid) = sheets.iter().find(|(n, _)| n == "650").unwrap();
    let txt = |s: &str| Cell::Text(s.into());
    assert_eq!(grid[0][0], txt("2026-11-25 (수)"));
    assert_eq!(
        grid[1],
        [
            txt("650"),
            txt("간선"),
            txt("정류소"),
            txt("기점"),
            txt("노선 길이"),
            txt("종점"),
            txt("1회 평균 운행시간"),
            txt("여객자동차운수사업법 상 불법"),
            Cell::Empty,
            txt("1일 평균 운행시간"),
            txt("근로기준법 상 불법"),
            Cell::Empty,
        ]
    );
    assert_eq!(
        grid[2][2..6],
        [
            txt("113개"),
            txt("기점 (01001)"),
            txt("62.2 km"),
            txt("종점 (01002)"),
        ]
    );
    let last = 5 + analysis.sheets[i].trips().len();
    let average = |c| Cell::Formula(format!("IFERROR(ROUND(AVERAGE({c}6:{c}{last}), 0), \"\")"));
    assert_eq!((&grid[2][6], &grid[2][9]), (&average("G"), &average("J")));
    assert!(matches!(&grid[3][3], Cell::Text(t) if t.contains("8시간 이상 60분")));
    assert_eq!(
        grid[3][0],
        txt("첫차 04:00  ·  막차 22:10  ·  배차간격 6분")
    );
    assert_eq!(grid[3][6], txt("여객자동차운수사업법 (바퀴마다)"));
    assert_eq!(grid[3][9], txt("근로기준법 (근무마다)"));
    assert_eq!(
        grid[4],
        [
            "차량번호",
            "근무",
            "출발시각",
            "첫 정류소",
            "도착시각",
            "마지막 정류소",
            "운행(분)",
            "휴식(분)",
            "정상/불법",
            "총 운행(분)",
            "총 휴식(분)",
            "정상/불법"
        ]
        .map(txt)
    );
    // 650은 시험용으로 3바퀴 뒤 교대: 오전 6~8행 합계 (DBR D124)
    let f = |s: &str| Cell::Formula(s.into());
    assert_eq!(
        grid[5][9..],
        [
            f("INT(ROUND((SUM(E6:E8)-SUM(C6:C8))*86400,0)/60)"),
            f("INT(ROUND((SUM(C7:C8)-SUM(E6:E7))*86400,0)/60)"),
            f(r#"IF(OR(AND(J6>=480, K6<60), AND(J6>=240, K6<30)), "불법", "정상")"#),
        ]
    );
    assert_eq!(grid[5][1], txt("오전"));
    // 첫 차는 오전 3바퀴만 돈 미달 차, 둘째 차는 9행부터 오전 3바퀴·오후 2바퀴
    assert_eq!(grid[8][1], txt("오전"));
    assert_eq!(grid[11][1], txt("오후"));
    // 6행 = 첫 바퀴: 정류소 글자, 운행 수식은 같은 행 도착−출발
    assert_eq!(grid[5][3], txt(&first.start.stop));
    assert_eq!(grid[5][5], txt(&first.end.stop));
    assert_eq!(
        grid[5][6],
        Cell::Formula("INT(ROUND((E6-C6)*86400,0)/60)".into())
    );
    assert_eq!(grid.len(), 5 + analysis.sheets[i].trips().len());
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn trip_tab_without_rules_has_no_judgement_columns() {
    let dir = temp_dir("analyze-no-rules");
    let records = records("운행기록_간선_650_20261125");
    let mut analysis = analyze(records.clone(), &[], &RouteRules::new()).unwrap();
    analysis.form = Form::Trips;
    let out = dir.join("done.xlsx");
    let data = vec![("원자료".to_owned(), records.iter().collect())];
    write_live(&data, &[], Some(&analysis), false, &out).unwrap();
    let sheets = golden(&out);
    let grid = &sheets[0].1;
    assert!(grid.iter().all(|r| r.len() == 8), "휴식(분) 칸까지만");
    let txt = |s: &str| Cell::Text(s.into());
    // 출처를 끈 파일: 왼쪽 유의사항, 오른쪽 판정 기준 (DBR D135)
    let (_, basis) = sheets.iter().find(|(n, _)| n == CRITERIA_SHEET).unwrap();
    assert_eq!(basis[0][0], txt(CRITERIA_SHEET));
    assert_eq!(basis[2][0], txt("■ 유의사항"));
    assert_eq!(basis[2][3], txt("■ 운행 시작ㆍ운행 종료 판정 방법 및 한계"));
    let words = ["불법", "교대", "오전", "오후", "미달"];
    for cell in grid.iter().flatten() {
        if let Cell::Text(t) | Cell::Formula(t) = cell {
            assert!(!words.iter().any(|w| t.contains(w)), "{t}");
        }
    }
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn trip_times_count_hours_from_business_day_midnight() {
    // 자정 넘은 도착은 24시 넘김 (DBR D104): 23:25:51 출발 → 다음 날 00:09:44 도착
    let records = vec![
        rec("2026-12-17 23:25:51", "운행시작", "A (01001)"),
        rec("2026-12-18 00:09:44", "운행종료", "F (01006)"),
    ];
    let mut analysis = analyze(records.clone(), &[], &RouteRules::new()).unwrap();
    analysis.form = Form::Trips;
    let dir = temp_dir("analyze-midnight");
    let out = dir.join("done.xlsx");
    let data = vec![(
        "2026-12-17 전체데이터(시간순)".to_owned(),
        records.iter().collect(),
    )];
    write_live(&data, &[], Some(&analysis), false, &out).unwrap();
    let mut wb: Xlsx<_> = open_workbook(&out).unwrap();
    let range = wb.worksheet_range("R").unwrap();
    let secs = |c| match range.get_value((5, c)) {
        // `[h]:mm:ss` 칸은 시간 길이로 읽힌다
        Some(Data::DateTime(d)) => (d.as_f64() * 86_400.0).round(),
        other => panic!("{other:?}"),
    };
    assert!((secs(2) - f64::from(23 * 3600 + 25 * 60 + 51)).abs() < 0.5);
    assert!((secs(4) - f64::from(24 * 3600 + 9 * 60 + 44)).abs() < 0.5);
    assert_eq!(analysis.sheets[0].trips()[0].run, Span::Minutes(43));
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn shifts_judge_working_time_by_driving_only() {
    // 근로시간은 운행시간만 (DBR D124): 운행 7시간 59분 + 휴식 40분은 8시간 근로가 아니라 30분이면 된다
    let run = |run, rest| Work { run, rest }.illegal();
    assert!(!run(479, 40));
    assert!(run(480, 59));
    assert!(!run(480, 60));
    assert!(run(240, 29));
    assert!(!run(240, 30));
    assert!(!run(239, 0));

    let trip = |from: &str, to: &str| {
        [
            rec(&format!("2026-12-17 {from}"), "운행시작", "A (01001)"),
            rec(&format!("2026-12-17 {to}"), "운행종료", "F (01006)"),
        ]
    };
    // 오전 휴식 30:40 + 29:40 = 60:20 → 60분 (바퀴마다 내리면 59분이 되어 불법으로 잘못 나온다)
    let records = [
        trip("04:00:00", "06:45:00"),
        trip("07:15:40", "10:00:40"),
        trip("10:30:20", "13:15:20"),
        trip("15:00:00", "17:45:00"),
        trip("18:00:00", "20:45:00"),
        trip("21:00:00", "23:45:00"),
    ]
    .concat();
    let split = |shift| RouteRules::from([("R".to_owned(), (6, shift))]);
    let a = analyze(records.clone(), &[], &split(3)).unwrap();
    let shift = |part, rest| Shift {
        trips: 3,
        part: Some(part),
        work: Some(Work { run: 495, rest }),
    };
    assert_eq!(
        a.sheets[0].shifts(),
        [shift(Part::Am, 60), shift(Part::Pm, 30)]
    );
    assert_eq!(a.counts(), Some((0, 1)));
    // 교대 회차가 없으면 판정하지 않는다 (D021)
    let a = analyze(records.clone(), &[], &split(0)).unwrap();
    assert_eq!(a.sheets[0].shifts(), [] as [Shift; 0]);
    assert_eq!(a.counts(), None);
    // 시각이 빠진 근무는 빈칸
    let mut lost = records;
    lost.remove(1);
    let a = analyze(lost, &[], &split(3)).unwrap();
    assert_eq!(a.sheets[0].shifts()[0].part, Some(Part::Am));
    assert_eq!(a.sheets[0].shifts()[0].work, None);
}

#[test]
fn shifts_of_short_cars_are_found_only_when_certain() {
    // 하루 4바퀴, 교대 2회차. 다 찬 차: 오전 마지막 출발 08:00, 오후 첫 출발 12:00 (DBR D125)
    let car = |name: &str, laps: &[(&str, &str)]| {
        let mut out = Vec::new();
        for (from, to) in laps {
            for (t, kind) in [(from, "운행시작"), (to, "운행종료")] {
                let mut r = rec(&format!("2026-12-17 {t}:00"), kind, "A (01001)");
                name.clone_into(&mut r.car);
                out.push(r);
            }
        }
        out
    };
    let (a1, a2) = (("04:00", "07:20"), ("08:00", "11:20"));
    let (p1, p2) = (("12:00", "16:10"), ("16:50", "21:00"));
    let find = |laps: &[(&str, &str)], full: bool| {
        let mut records = car("미달", laps);
        if full {
            records.extend(car("다참", &[a1, a2, p1, p2]));
        }
        let a = analyze(records, &[], &RouteRules::from([("R".into(), (4, 2))])).unwrap();
        let sheet = &a.sheets[0];
        // 미달 차의 근무만: 다 찬 차와 첫 출발이 같거나 늦을 수 있어 바퀴 순서로 찾는다
        let trips = sheet.trips();
        let mut at = 0;
        let mut out = Vec::new();
        for s in sheet.shifts() {
            if trips[at].start.car == "미달" {
                out.push((s.trips, s.part, s.work.map(Work::illegal)));
            }
            at += s.trips;
        }
        out
    };
    let blank = |n| (n, None, None);
    let am = (2, Some(Part::Am), Some(false));
    let pm = (2, Some(Part::Pm), Some(true));
    // 한 근무만 온전함
    assert_eq!(find(&[a1, a2], true), [am]);
    assert_eq!(find(&[p1, p2], true), [pm]);
    // 오전 한 바퀴 뒤 다른 차로 바뀌고 오후에 다시 나옴: 오전은 빈칸, 오후만 판정
    assert_eq!(find(&[a1, p1, p2], true), [blank(1), pm]);
    // 쉼 없이 이어진 3바퀴는 교대가 어디인지 알 수 없다
    assert_eq!(find(&[a2, p1, p2], true), [blank(3)]);
    // 경계 사이(08:00~12:00)에 나선 바퀴
    assert_eq!(find(&[("10:00", "13:20")], true), [blank(1)]);
    // 두 바퀴 사이가 한 바퀴 넘게 비면 다른 사람일 수 있다
    let early = ("03:00", "04:30");

    assert_eq!(find(&[early, a2], true), [blank(2)]);
    // 기준이 될 다 찬 차가 없음
    assert_eq!(find(&[a1, a2], false), [blank(2)]);
}

// ── 누락 행 (DBR D093) ──

fn rec(time: &str, kind: &str, stop: &str) -> Record {
    Record {
        time: time.into(),
        kind: kind.into(),
        stop: stop.into(),
        route: "R".into(),
        car: "C1".into(),
    }
}

/// 마지막 바퀴 앞에서 교대: 그 앞 바퀴들의 판정을 본다
fn rules(trips: usize) -> RouteRules {
    [("R".to_owned(), (trips + 1, trips))].into()
}

/// 수식 칸에 이 글자가 있는가
fn has(cell: &Cell, part: &str) -> bool {
    matches!(cell, Cell::Formula(f) if f.contains(part))
}

/// (A, B, C) 열, G·H 칸, 불법 횟수
type View = (Vec<(String, String, String)>, Vec<Vec<Cell>>, usize);

/// 차량 C1의 (A, B, C) 열과 G·H 칸. `trips`바퀴 뒤 교대해 한 바퀴를 더 돈다(그 두 행은 뺀다)
fn view(mut records: Vec<Record>, observed: &[Record], trips: usize) -> View {
    records.push(rec(&t("20:00"), "운행시작", "A (01001)"));
    records.push(rec(&t("21:00"), "운행종료", "F (01006)"));
    let got = analyze(records, observed, &rules(trips)).expect("분석");
    let sheet = &got.sheets[0];
    let n = sheet.rows.len() - 2;
    let rows = sheet.rows[..n]
        .iter()
        .map(|r| (r.time.clone(), r.kind.clone(), r.stop.clone()))
        .collect();
    let gh = sheet
        .cells()
        .into_iter()
        .skip(1)
        .take(n)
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
    assert!(
        has(&gh[0][0], r#"IF(E3<>E2, "운행 끝", "확인 불가")"#),
        "{:?}",
        gh[0][0]
    );
    assert!(
        has(&gh[1][0], r#"IF(E4<>E3, "운행 끝", "확인 불가")"#),
        "{:?}",
        gh[1][0]
    );
    let Cell::Formula(h) = &gh[1][1] else {
        panic!()
    };
    assert!(h.contains(r#"IF(G3="확인 불가", "판정 불가""#), "{h}");
    assert!(
        has(&gh[2][0], r#"IF(E5<>E4, "운행 끝", INT((A5-A4)*1440))"#),
        "{:?}",
        gh[2][0]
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
        rec(&t("07:00"), "종점도착 누락", "E (01005) · 5번째 정류소"),
        rec(&t("09:30"), "종점도착 누락", "B (01002) · 2번째 정류소"),
        rec(&t("09:55"), "종점도착 누락", "C (01003) · 3번째 정류소"),
    ];
    let (rows, gh, illegal) = view(records, &observed, 2);
    assert_eq!(
        rows[1],
        row3(&t("09:55"), "운행종료", "C (01003) · 3번째 정류소")
    );
    assert!(
        has(&gh[1][0], r#"IF(E4<>E3, "운행 끝", INT((A4-A3)*1440))"#),
        "{:?}",
        gh[1][0]
    );
    let Cell::Formula(h) = &gh[1][1] else {
        panic!()
    };
    assert!(!h.contains("판정 불가"), "정식 판정: {h}");
    assert_eq!(illegal, 1);
}

#[test]
fn stopped_observation_does_not_fill_arrival() {
    // 예전 파일의 기록 중지 때 위치는 도착이 아니다: 분석 탭은 시각 없는 누락 행·판정 불가 (DBR D102)
    let records = vec![
        rec(&t("08:00"), "운행시작", "A (01001)"),
        rec(&t("10:00"), "운행시작", "A (01001)"),
        rec(&t("12:00"), "운행종료", "F (01006)"),
    ];
    let observed = [rec(
        &t("09:55"),
        "종점도착 누락",
        "C (01003) · 3번째 정류소 · 기록 중지",
    )];
    let (rows, gh, illegal) = view(records, &observed, 2);
    assert_eq!(rows[1], row3("도착 API 누락", "운행종료", ""));
    let Cell::Formula(h) = &gh[1][1] else {
        panic!()
    };
    assert!(h.contains(r#"IF(G3="확인 불가", "판정 불가""#), "{h}");
    assert_eq!(illegal, 0);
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
