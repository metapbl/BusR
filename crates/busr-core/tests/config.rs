//! ini 설정: 기준 파일은 `tools/make_config_golden.py`가 파이썬판 v1.24의 `_load_config`·`_save_config`로 만든다.
//! 파이썬판이 아는 값은 갱신 주기·[keys]·[favorites]뿐이라, [routes]·theme는 Rust판 결정(D014)으로 따로 본다.
//! 즐겨찾기는 `_load_favorites`·`_save_favorites`가 읽고 쓴 것과 같은 목록인지 본다.

use std::fs;
use std::path::{Path, PathBuf};

use busr_core::config::{Config, ConfigError, Theme};
use serde_json::Value;

const CASES: &str = "tests/fixtures/config";

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("busr-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("임시 폴더");
    dir
}

fn golden() -> Value {
    let text = fs::read_to_string(Path::new(CASES).join("loaded.json")).expect("loaded.json");
    serde_json::from_str(&text).expect("loaded.json 형식")
}

fn load(name: &str) -> Config {
    Config::load(&Path::new(CASES).join(format!("{name}.ini")))
}

/// 섹션 이름별 줄 목록 (줄 끝 공백까지 그대로)
fn sections(text: &str) -> Vec<(String, Vec<String>)> {
    let mut out: Vec<(String, Vec<String>)> = Vec::new();
    for line in text.lines() {
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            out.push((name.to_owned(), Vec::new()));
        } else if !line.is_empty()
            && let Some((_, lines)) = out.last_mut()
        {
            lines.push(line.to_owned());
        }
    }
    out
}

#[test]
fn config_load_interval_matches_python() {
    for (name, want) in golden()["loaded"].as_object().unwrap() {
        assert_eq!(
            load(name).refresh_interval,
            want.as_u64().unwrap(),
            "{name}"
        );
    }
}

/// 원본이 읽은 즐겨찾기 (ini 형식 오류로 원본이 멈춘 경우는 빈 목록)
fn python_favorites(golden: &Value, name: &str) -> Value {
    let v = &golden["favorites"][name];
    if v.is_string() {
        Value::Array(Vec::new())
    } else {
        v.clone()
    }
}

fn as_json(c: &Config) -> Value {
    serde_json::to_value(&c.favorites).expect("즐겨찾기 JSON")
}

#[test]
fn config_load_favorites_matches_python() {
    let golden = golden();
    for name in golden["favorites"].as_object().unwrap().keys() {
        let c = if name == "missing" {
            Config::load(Path::new("없는_파일.ini"))
        } else {
            load(name)
        };
        assert_eq!(as_json(&c), python_favorites(&golden, name), "{name}");
    }
    assert_eq!(
        load("values").favorites[1]["memo"],
        golden["fav_save"][0]["memo"],
        "모르는 칸"
    );
}

#[test]
fn config_save_favorites_like_python() {
    let golden = golden();
    let dir = temp_dir("config-fav");
    let path = dir.join("Seoul_Bus_Config.ini");
    fs::copy(Path::new(CASES).join("values.ini"), &path).unwrap();
    let mut c = Config::load(&path);
    c.favorites = serde_json::from_value(golden["fav_save"].clone()).unwrap();
    c.favorites_changed = true;
    c.save(&path).unwrap();

    let ours = fs::read_to_string(&path).unwrap();
    let python = fs::read_to_string(Path::new(CASES).join("values.fav_saved.ini")).unwrap();
    let data = |text: &str| -> Value {
        let line = text
            .lines()
            .find_map(|l| l.strip_prefix("data = "))
            .unwrap();
        serde_json::from_str(line).unwrap()
    };
    assert_eq!(data(&ours), data(&python), "파이썬이 읽어도 같은 목록");
    assert_eq!(data(&ours), golden["fav_save"]);
    let keys = |text: &str| {
        sections(text)
            .into_iter()
            .find(|(s, _)| s == "keys")
            .unwrap()
            .1
    };
    assert_eq!(keys(&ours), keys(&python), "[keys] 줄은 그대로");
    c.favorites_changed = false;
    assert_eq!(Config::load(&path), c);
}

/// 즐겨찾기를 고치지 않은 창의 저장은 다른 창이 더한 즐겨찾기를 지우지 않는다 (D005)
#[test]
fn config_save_keeps_favorites_of_other_window() {
    let path = temp_dir("config-fav-windows").join("Seoul_Bus_Config.ini");
    let mut other = Config::load(&path);
    let mut c = other.clone();
    c.favorites
        .push(serde_json::from_str(r#"{"route_id": "1", "name": "650"}"#).unwrap());
    c.favorites_changed = true;
    c.save(&path).unwrap();
    other.refresh_interval = 60;
    other.save(&path).unwrap();
    let now = Config::load(&path);
    assert_eq!((now.favorites, now.refresh_interval), (c.favorites, 60));
}

#[test]
fn config_save_keeps_broken_favorites() {
    let dir = temp_dir("config-fav-broken");
    let path = dir.join("Seoul_Bus_Config.ini");
    let broken = r#"data = [{"route_id": "100100097", "name": "650""#;
    for name in ["fav_broken", "fav_empty"] {
        fs::copy(Path::new(CASES).join(format!("{name}.ini")), &path).unwrap();
        let mut c = Config::load(&path);
        assert!(c.favorites.is_empty(), "{name}");
        c.favorites_changed = true;
        c.refresh_interval = 60;
        c.save(&path).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        let want = if name == "fav_broken" {
            broken
        } else {
            "data = []"
        };
        assert!(text.lines().any(|l| l == want), "{name}: 원래 글자 그대로");
    }
    // 고친 사람이 즐겨찾기를 더하면 그때는 새 목록으로 쓴다
    fs::copy(Path::new(CASES).join("fav_broken.ini"), &path).unwrap();
    let mut c = Config::load(&path);
    c.favorites
        .push(serde_json::from_str(r#"{"route_id": "1", "name": "650"}"#).unwrap());
    c.favorites_changed = true;
    c.save(&path).unwrap();
    assert_eq!(Config::load(&path).favorites, c.favorites);
}

#[test]
fn config_load_routes_and_theme() {
    let values = load("values");
    assert_eq!(
        values.selected,
        [
            ("100100100".to_owned(), "650새이름".to_owned()),
            ("100100389".to_owned(), "9401".to_owned()),
        ],
        "고른 순서 유지, 같은 ID는 자리 그대로 이름만 바뀜, 틀린 항목은 버림"
    );
    assert_eq!(values.theme, Theme::Dark);
    let syntax = load("syntax");
    assert_eq!(
        syntax.selected,
        [
            ("1".to_owned(), "a".to_owned()),
            ("2".to_owned(), "b".to_owned())
        ]
    );
    assert_eq!(syntax.theme, Theme::Light);
    assert_eq!(load("dup_key"), Config::default(), "형식 오류면 기본값");
    assert!(!values.log_file, "없으면 꺼짐");
}

#[test]
fn config_save_keeps_what_python_writes() {
    let golden = golden();
    let interval = golden["changes"]["refresh_interval"].as_u64().unwrap();
    let dir = temp_dir("config-save");
    for name in ["values", "syntax"] {
        let path = dir.join("Seoul_Bus_Config.ini");
        fs::copy(Path::new(CASES).join(format!("{name}.ini")), &path).unwrap();
        let mut c = Config::load(&path);
        c.refresh_interval = interval;
        c.selected.push(("100100099".into(), "6630".into()));
        c.save(&path).unwrap();

        // 파이썬판이 같은 파일에 쓴 줄([keys]·[favorites]·갱신 주기 등)은 Rust판 파일의 같은 섹션에도 있다. [routes]는 Rust판 몫(D014)
        let ours = sections(&fs::read_to_string(&path).unwrap());
        let python =
            fs::read_to_string(Path::new(CASES).join(format!("{name}.saved.ini"))).unwrap();
        for (section, lines) in sections(&python) {
            if section == "routes" {
                continue;
            }
            let (_, mine) = ours
                .iter()
                .find(|(s, _)| *s == section)
                .unwrap_or_else(|| panic!("{name}: [{section}] 없음"));
            for line in lines {
                assert!(mine.contains(&line), "{name}: [{section}] {line:?}");
            }
        }
        assert_eq!(Config::load(&path).selected.last().unwrap().1, "6630");
        let names: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, ["Seoul_Bus_Config.ini"], "임시 파일이 남지 않음");
    }
}

#[test]
fn config_save_new_file_round_trip() {
    let path = temp_dir("config-new").join("Seoul_Bus_Config.ini");
    let mut c = Config {
        autostart: false,
        source_sheet: true,
        log_file: false,
        refresh_interval: 40,
        list: vec![
            ("100100100".into(), "650".into()),
            ("100100099".into(), "6630".into()),
            ("100100389".into(), "9401".into()),
        ],
        selected: vec![
            ("100100100".into(), "650".into()),
            ("100100389".into(), "9401".into()),
        ],
        theme: Theme::Dark,
        favorites: vec![
            serde_json::from_str(r#"{"route_id": "100100100", "name": "650"}"#).unwrap(),
        ],
        favorites_changed: true,
        rules: vec![("N13상계".into(), (4, 2)), ("9401".into(), (5, 0))],
        rules_changed: vec!["N13상계".into(), "9401".into()],
    };
    c.save(&path).unwrap();
    c.favorites_changed = false;
    c.rules_changed.clear();
    assert_eq!(Config::load(&path), c);
    let text = fs::read_to_string(&path).unwrap();
    assert!(!text.contains("[keys]"), "[keys]를 새로 만들지 않음");
    assert!(text.contains("N13상계 = 4,2"));
}

#[test]
fn config_rules_keep_good_lines_and_removed_routes() {
    let path = temp_dir("config-rules").join("Seoul_Bus_Config.ini");
    let ini = "[routes]\nselected = 1:650\n\n[route_rules]\n650 = 5, 3\n9401 = x,2\n143 = 4\n6630 = 6,3\n";
    fs::write(&path, ini).unwrap();
    let mut c = Config::load(&path);
    let rule = |n: &str, v| (n.to_owned(), v);
    let want = [
        rule("650", (5, 3)),
        rule("143", (4, 0)),
        rule("6630", (6, 3)),
    ];
    assert_eq!(c.rules, want, "틀린 줄만 버린다");
    // 노선을 목록에서 빼도 값은 남는다 (D023)
    c.selected.clear();
    c.save(&path).unwrap();
    assert_eq!(Config::load(&path).rules, want);
    c.rules.clear();
    c.rules_changed = vec!["650".into(), "143".into(), "6630".into()];
    c.save(&path).unwrap();
    assert_eq!(Config::load(&path).rules, []);
    // 넣은 적이 없으면 섹션도 만들지 않는다
    fs::remove_file(&path).unwrap();
    Config::default().save(&path).unwrap();
    assert!(!fs::read_to_string(&path).unwrap().contains("route_rules"));
}

/// 창 둘이 한 ini를 쓸 때(D005): 저장은 그 창에서 고친 노선의 횟수·교대만 바꾼다
#[test]
fn config_save_keeps_rules_of_other_window() {
    let path = temp_dir("config-rules-two").join("Seoul_Bus_Config.ini");
    fs::write(&path, "[route_rules]\n650 = 5,3\n143 = 4,2\n").unwrap();
    let (mut a, mut b) = (Config::load(&path), Config::load(&path));
    b.rules[0].1 = (6, 3);
    b.rules.push(("9401".into(), (5, 2)));
    b.rules_changed = vec!["650".into(), "9401".into()];
    b.save(&path).unwrap();
    // 고친 것 없이 저장, 이어서 143을 지우고 저장
    a.theme = Theme::Dark;
    a.save(&path).unwrap();
    assert_eq!(Config::load(&path).rules, b.rules);
    a.rules.retain(|(n, _)| n != "143");
    a.rules_changed = vec!["143".into()];
    a.save(&path).unwrap();
    let want = [("650".to_owned(), (6, 3)), ("9401".to_owned(), (5, 2))];
    assert_eq!(Config::load(&path).rules, want);
}

#[test]
fn config_save_keeps_unreadable_file() {
    let dir = temp_dir("config-bad");
    let path = dir.join("Seoul_Bus_Config.ini");
    let before = fs::read(Path::new(CASES).join("dup_key.ini")).unwrap();
    fs::write(&path, &before).unwrap();
    assert!(matches!(
        Config::default().save(&path),
        Err(ConfigError::Syntax)
    ));
    assert_eq!(fs::read(&path).unwrap(), before);
}

/// 노선 목록과 체크 (D014·D023): 체크를 풀어도 목록에 남고, 다시 켜면 제자리, 지우면 둘 다에서 빠진다
#[test]
fn config_route_list_check_and_remove() {
    let path = temp_dir("config-list").join("Seoul_Bus_Config.ini");
    let names = |list: &[(String, String)]| {
        let names: Vec<&str> = list.iter().map(|(_, n)| n.as_str()).collect();
        names.join(" ")
    };
    // `list`가 없는 전 파일: 체크한 노선이 목록이 된다
    fs::write(&path, "[routes]\nselected = 1:650,2:9401,3:6630\n").unwrap();
    let mut c = Config::load(&path);
    assert_eq!(names(&c.list), "650 9401 6630");
    c.check_route("1", false);
    c.save(&path).unwrap();
    let mut c = Config::load(&path);
    assert_eq!(names(&c.list), "650 9401 6630");
    assert_eq!(names(&c.selected), "9401 6630");
    c.check_route("1", true);
    assert_eq!(names(&c.selected), "650 9401 6630");
    c.rules.push(("9401".into(), (5, 3)));
    c.rules_changed.push("9401".into());
    c.remove_route("2");
    c.save(&path).unwrap();
    let c = Config::load(&path);
    assert_eq!(names(&c.list), "650 6630");
    assert_eq!(names(&c.selected), "650 6630");
    assert_eq!(c.rules.len(), 1, "운행 횟수·교대는 남는다");
    // 손으로 고친 파일: 체크 순서는 목록을 따르고, 목록에 없는 체크 노선은 맨 뒤
    fs::write(
        &path,
        "[routes]\nlist = 1:650,2:9401\nselected = 3:6630,2:9401\n",
    )
    .unwrap();
    let c = Config::load(&path);
    assert_eq!(names(&c.list), "650 9401 6630");
    assert_eq!(names(&c.selected), "9401 6630");
}
