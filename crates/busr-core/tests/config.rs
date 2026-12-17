//! ini 설정: 기준 파일은 `tools/make_config_golden.py`가 원본 `_load_config`·`_save_config`로 만든다.

use std::fs;
use std::path::{Path, PathBuf};

use busr_core::config::{Config, ConfigError, Theme};
use serde_json::Value;

const CASES: &str = "tests/fixtures/config";

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("dbr-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("임시 폴더");
    dir
}

fn golden() -> Value {
    let text = fs::read_to_string(Path::new(CASES).join("loaded.json")).expect("loaded.json");
    serde_json::from_str(&text).expect("loaded.json 형식")
}

fn as_json(c: &Config) -> Value {
    serde_json::json!({
        "autostart": c.autostart,
        "source_sheet": c.source_sheet,
        "refresh_interval": c.refresh_interval,
        "selected": c.selected.iter().map(|(a, b)| [a, b]).collect::<Vec<_>>(),
        "rules": c.rules.iter().map(|(n, (t, s))| serde_json::json!([n, t, s])).collect::<Vec<_>>(),
    })
}

#[test]
fn config_load_matches_python() {
    let golden = golden();
    for (name, want) in golden["loaded"].as_object().unwrap() {
        let c = Config::load(&Path::new(CASES).join(format!("{name}.ini")));
        assert_eq!(&as_json(&c), want, "{name}");
    }
}

#[test]
fn config_load_new_keys() {
    let load = |name: &str| Config::load(&Path::new(CASES).join(format!("{name}.ini")));
    assert_eq!(load("values").theme, Theme::Dark);
    assert_eq!(load("syntax").theme, Theme::Light);
    assert_eq!(load("example").theme, Theme::System);
}

#[test]
fn config_save_matches_python() {
    let golden = golden();
    let changes = &golden["changes"];
    let dir = temp_dir("config-save");
    for name in ["values", "syntax"] {
        let path = dir.join("DJ_Bus_Config.ini");
        fs::copy(Path::new(CASES).join(format!("{name}.ini")), &path).unwrap();
        let mut c = Config::load(&path);
        c.refresh_interval = changes["refresh_interval"].as_u64().unwrap();
        c.autostart = changes["autostart"].as_bool().unwrap();
        let route = &changes["add_route"];
        c.selected.push((
            route[0].as_str().unwrap().into(),
            route[1].as_str().unwrap().into(),
        ));
        let rule = &changes["rule"];
        let n = |v: &Value| usize::try_from(v.as_u64().unwrap()).unwrap();
        let value = (n(&rule[1][0]), n(&rule[1][1]));
        match c
            .rules
            .iter_mut()
            .find(|(n, _)| n == rule[0].as_str().unwrap())
        {
            Some(r) => r.1 = value,
            None => c.rules.push((rule[0].as_str().unwrap().into(), value)),
        }
        c.save(&path).unwrap();

        // 기준 파일은 Windows에서 만들어 CRLF
        let want = fs::read_to_string(Path::new(CASES).join(format!("{name}.saved.ini"))).unwrap();
        let want = if cfg!(windows) {
            want
        } else {
            want.replace("\r\n", "\n")
        };
        assert_eq!(fs::read_to_string(&path).unwrap(), want, "{name}");
        let names: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, ["DJ_Bus_Config.ini"], "임시 파일이 남지 않음");
    }
}

#[test]
fn config_save_new_file_round_trip() {
    let path = temp_dir("config-new").join("DJ_Bus_Config.ini");
    let c = Config {
        autostart: true,
        source_sheet: false,
        refresh_interval: 40,
        selected: vec![("100100001".into(), "110A고려대".into())],
        rules: vec![("143".into(), (4, 2))],
        theme: Theme::Dark,
    };
    c.save(&path).unwrap();
    assert_eq!(Config::load(&path), c);
    assert!(
        !fs::read_to_string(&path).unwrap().contains("[keys]"),
        "[keys]를 새로 만들지 않음"
    );
}

#[test]
fn config_save_keeps_unreadable_file() {
    let dir = temp_dir("config-bad");
    let path = dir.join("DJ_Bus_Config.ini");
    let before = fs::read(Path::new(CASES).join("dup_key.ini")).unwrap();
    fs::write(&path, &before).unwrap();
    assert!(matches!(
        Config::default().save(&path),
        Err(ConfigError::Syntax)
    ));
    assert_eq!(fs::read(&path).unwrap(), before);
}
