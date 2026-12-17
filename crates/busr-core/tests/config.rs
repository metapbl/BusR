//! ini 설정: 기준 파일은 `tools/make_config_golden.py`가 파이썬판 v1.24의 `_load_config`·`_save_config`로 만든다.
//! 파이썬판이 아는 값은 갱신 주기·[keys]·[favorites]뿐이라, [routes]·theme는 Rust판 결정(D014)으로 따로 본다.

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
    let c = Config {
        autostart: false,
        source_sheet: true,
        refresh_interval: 40,
        selected: vec![
            ("100100100".into(), "650".into()),
            ("100100389".into(), "9401".into()),
        ],
        theme: Theme::Dark,
    };
    c.save(&path).unwrap();
    assert_eq!(Config::load(&path), c);
    let text = fs::read_to_string(&path).unwrap();
    assert!(!text.contains("[keys]"), "[keys]를 새로 만들지 않음");
    assert!(!text.contains("route_rules"), "운행 횟수 설정 없음");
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
