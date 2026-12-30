//! 설정 파일 `Seoul_Bus_Config.ini` 읽기·쓰기 (원본 【6-17】【6-18】, 파이썬 v1.24).
//!
//! 형식은 파이썬 `configparser`와 같게 읽고 쓴다. 파이썬판이 쓰는 [keys]는 읽지도 쓰지도 않고,
//! 저장할 때 모르는 섹션·키와 함께 그대로 남긴다 (D008). [favorites] `data`는 파이썬판과 같은 JSON (원본 【6-50】【6-51】).

use std::fmt;
use std::fs;
use std::io;
use std::path::Path;

use serde_json::{Map, Value};

/// 갱신 주기 기본값(초). ini 값이 없거나 10 미만이거나 숫자가 아니면 이 값 (D007)
pub const DEFAULT_INTERVAL: u64 = 25;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

impl Theme {
    fn ini(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "ini의 서로 무관한 켜고 끄는 값"
)]
pub struct Config {
    /// `[options] autostart` — 실행 시 자동 기록 시작
    pub autostart: bool,
    /// `[options] source_sheet` — 엑셀 출처 시트
    pub source_sheet: bool,
    /// `[options] log_file` — 로그를 파일로도 저장 (DBR D114)
    pub log_file: bool,
    /// `[options] refresh_interval` — 갱신 주기(초)
    pub refresh_interval: u64,
    /// `[routes] list` — 노선 목록에 있는 노선 (노선ID, 노선명), 더한 순서대로 (D023)
    pub list: Vec<(String, String)>,
    /// `[routes] selected` — 그중 체크한(기록할) 노선, 목록 순서대로 (D014, 첫 노선이 파일 이름 태그 D012)
    pub selected: Vec<(String, String)>,
    /// `[route_rules]` — 노선명별 (하루 운행 횟수, 교대 회차), 0은 없음. 목록에서 뺀 노선 것도 남긴다 (D023)
    pub rules: Vec<(String, (usize, usize))>,
    /// 이번 실행에서 횟수·교대를 고친 노선명. 다른 창이 넣은 값을 옛것으로 덮지 않게 이 노선만 쓴다 (D005)
    pub rules_changed: Vec<String>,
    /// `[options] theme` (DBR D061)
    pub theme: Theme,
    /// `[favorites] data` — 즐겨찾기 항목(`route_id`·`name`·`type` 등 원본 검색 결과 칸, 모르는 칸도 그대로)
    pub favorites: Vec<Map<String, Value>>,
    /// 이번 실행에서 즐겨찾기를 고쳤다. 고치지 않은 창이 다른 창의 즐겨찾기를 옛것으로 덮지 않게, 고쳤을 때만 쓴다 (D005)
    pub favorites_changed: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            autostart: false,
            source_sheet: true,
            log_file: false,
            refresh_interval: DEFAULT_INTERVAL,
            list: Vec::new(),
            selected: Vec::new(),
            rules: Vec::new(),
            rules_changed: Vec::new(),
            theme: Theme::System,
            favorites: Vec::new(),
            favorites_changed: false,
        }
    }
}

#[derive(Debug)]
pub enum ConfigError {
    Io(io::Error),
    /// 기존 파일을 ini로 읽지 못해 덮어쓰지 않음 ([keys] 등 다른 값을 지우지 않으려고)
    Syntax,
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "설정 파일 저장 실패: {e}"),
            Self::Syntax => f.write_str("설정 파일 형식이 잘못되어 저장하지 않았습니다"),
        }
    }
}

impl std::error::Error for ConfigError {}

impl From<io::Error> for ConfigError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

impl Config {
    /// 원본처럼 파일이 없거나 형식이 틀리면 기본값, 값 하나가 틀리면 그 값만 기본값.
    /// `[route_rules]`는 틀린 줄만 버린다.
    #[must_use]
    pub fn load(path: &Path) -> Self {
        let mut c = Self::default();
        let Some(doc) = fs::read_to_string(path).ok().and_then(|t| Doc::parse(&t)) else {
            return c;
        };
        if let Some(v) = doc.get("options", "autostart") {
            c.autostart = ini_bool(v);
        }
        if let Some(v) = doc.get("options", "source_sheet") {
            c.source_sheet = ini_bool(v);
        }
        if let Some(v) = doc.get("options", "log_file") {
            c.log_file = ini_bool(v);
        }
        if let Some(v) = doc.get("options", "refresh_interval")
            && let Ok(v) = v.trim().parse::<u64>()
            && v >= 10
        {
            c.refresh_interval = v;
        }
        c.theme = match doc.get("options", "theme").map(str::trim) {
            Some("light") => Theme::Light,
            Some("dark") => Theme::Dark,
            _ => Theme::System,
        };
        c.list = routes(&doc, "list");
        c.selected = routes(&doc, "selected");
        // `list`가 없거나(D023 전 파일) 빠진 노선이 있으면 체크한 노선을 목록에 더한다
        for route in &c.selected {
            if !c.list.iter().any(|(i, _)| *i == route.0) {
                c.list.push(route.clone());
            }
        }
        let checked = std::mem::take(&mut c.selected);
        c.selected.clone_from(&c.list);
        c.selected
            .retain(|(i, _)| checked.iter().any(|(s, _)| s == i));
        for (name, v) in doc.section("route_rules").into_iter().flatten() {
            let (trips, shift) = v.split_once(',').unwrap_or((v, "0"));
            if let (Ok(trips), Ok(shift)) = (trips.trim().parse(), shift.trim().parse()) {
                c.rules.push((name.clone(), (trips, shift)));
            }
        }
        c.favorites = favorites(&doc).unwrap_or_default();
        c
    }

    /// 원본처럼 기존 파일을 다시 읽어 이 값들만 바꾸고 전체를 다시 쓴다(주석은 사라짐). 임시 파일에 쓴 뒤 이름 바꾸기.
    ///
    /// # Errors
    /// 파일을 읽거나 쓰지 못하면 `Io`, 기존 파일 형식이 틀리면 `Syntax`(원본은 이때 [keys]까지 지우고 새로 씀).
    pub fn save(&self, path: &Path) -> Result<(), ConfigError> {
        let text = match fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(e.into()),
        };
        let mut doc = Doc::parse(&text).ok_or(ConfigError::Syntax)?;
        let on = |b: bool| if b { "on" } else { "off" }.to_owned();
        doc.set("options", "autostart", on(self.autostart));
        doc.set("options", "source_sheet", on(self.source_sheet));
        doc.set("options", "log_file", on(self.log_file));
        doc.set(
            "options",
            "refresh_interval",
            self.refresh_interval.to_string(),
        );
        doc.set("options", "theme", self.theme.ini().to_owned());
        for (key, list) in [("list", &self.list), ("selected", &self.selected)] {
            let items: Vec<String> = list.iter().map(|(i, n)| format!("{i}:{n}")).collect();
            doc.set("routes", key, items.join(","));
        }
        for name in &self.rules_changed {
            match self.rules.iter().find(|(n, _)| n == name) {
                Some((_, (t, s))) => doc.set("route_rules", name, format!("{t},{s}")),
                None => doc.section_mut("route_rules").retain(|(n, _)| n != name),
            }
        }
        // 바뀌었을 때만 쓴다: 그대로면 파이썬판이 쓴 글자를 두고, 없거나 깨졌는데 비어 있으면 원래 글자를 지우지 않는다(원본은 빈 목록으로 덮음)
        let old = favorites(&doc);
        if self.favorites_changed
            && old.as_ref() != Some(&self.favorites)
            && !(old.is_none() && self.favorites.is_empty())
        {
            let json = serde_json::to_string(&self.favorites).map_err(io::Error::other)?;
            doc.set("favorites", "data", json);
        }

        let tmp = path.with_file_name(format!(
            "{}.tmp",
            path.file_name()
                .map_or_else(Default::default, |n| n.to_string_lossy())
        ));
        fs::write(&tmp, doc.to_text())?;
        fs::rename(&tmp, path).inspect_err(|_| {
            let _ = fs::remove_file(&tmp);
        })?;
        Ok(())
    }

    /// 목록에 있는 노선을 체크하거나 푼다. 체크한 노선은 목록 순서를 지킨다 (D023)
    pub fn check_route(&mut self, id: &str, on: bool) {
        let checked = std::mem::take(&mut self.selected);
        self.selected = self.list.clone();
        self.selected.retain(|(i, _)| {
            if i == id {
                on
            } else {
                checked.iter().any(|(s, _)| s == i)
            }
        });
    }

    /// 목록에서 삭제한다. 운행 횟수·교대는 남긴다 (D023)
    pub fn remove_route(&mut self, id: &str) {
        self.list.retain(|(i, _)| i != id);
        self.selected.retain(|(i, _)| i != id);
    }
}

/// [routes]의 `노선ID:노선명,…`. 틀린 항목은 버린다
fn routes(doc: &Doc, key: &str) -> Vec<(String, String)> {
    let mut list = Vec::new();
    for item in doc.get("routes", key).unwrap_or("").split(',') {
        if let Some((rid, rnm)) = item.trim().split_once(':')
            && !rid.is_empty()
            && !rnm.is_empty()
        {
            upsert(&mut list, rid, rnm.to_owned());
        }
    }
    list
}

/// [favorites] `data`를 항목 목록으로. 없거나 JSON 목록이 아니면 `None` (원본 `_load_favorites`는 빈 목록)
fn favorites(doc: &Doc) -> Option<Vec<Map<String, Value>>> {
    serde_json::from_str(doc.get("favorites", "data")?).ok()
}

/// DBR 원본 `_ini_str_to_bool`
fn ini_bool(v: &str) -> bool {
    matches!(
        v.trim().to_lowercase().as_str(),
        "on" | "true" | "1" | "yes" | "y"
    )
}

/// 파이썬 dict처럼: 있는 키는 자리 그대로 값만 바꾸고, 없으면 끝에 더한다
fn upsert(list: &mut Vec<(String, String)>, key: &str, value: String) {
    match list.iter_mut().find(|(k, _)| k == key) {
        Some(e) => e.1 = value,
        None => list.push((key.to_owned(), value)),
    }
}

/// configparser가 읽고 쓰는 만큼의 ini: 섹션·키 순서 유지, 같은 섹션·같은 키가 두 번이면 오류
struct Doc {
    sections: Vec<(String, Vec<(String, String)>)>,
}

impl Doc {
    /// 형식 오류(섹션 없는 키, 구분자 없는 줄, 중복 섹션·키)면 `None` — configparser가 예외를 내는 경우.
    /// shortcut: 빈 줄 뒤 들여 쓴 이어지는 줄, [DEFAULT] 상속, `%` 보간은 configparser와 다르게 읽는다(이 프로그램은 그런 ini를 쓰지 않음), 손으로 그렇게 쓴 ini가 나오면 고친다.
    fn parse(text: &str) -> Option<Self> {
        let mut doc = Self {
            sections: Vec::new(),
        };
        let mut in_value = false;
        for line in text.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                in_value = false;
                continue;
            }
            if trimmed.starts_with('#') || trimmed.starts_with(';') {
                continue;
            }
            if in_value && line.starts_with(char::is_whitespace) {
                let (_, entries) = doc.sections.last_mut()?;
                let (_, value) = entries.last_mut()?;
                value.push('\n');
                value.push_str(trimmed);
                continue;
            }
            if let Some(rest) = trimmed.strip_prefix('[')
                && let Some(end) = rest.rfind(']')
                && end > 0
            {
                let name = &rest[..end];
                if doc.section(name).is_some() {
                    return None;
                }
                doc.sections.push((name.to_owned(), Vec::new()));
                in_value = false;
                continue;
            }
            let (_, entries) = doc.sections.last_mut()?;
            let at = trimmed.find(['=', ':'])?;
            let key = trimmed[..at].trim();
            if key.is_empty() || entries.iter().any(|(k, _)| k == key) {
                return None;
            }
            entries.push((key.to_owned(), trimmed[at + 1..].trim().to_owned()));
            in_value = true;
        }
        Some(doc)
    }

    fn section(&self, name: &str) -> Option<&Vec<(String, String)>> {
        self.sections
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, e)| e)
    }

    fn section_mut(&mut self, name: &str) -> &mut Vec<(String, String)> {
        let i = if let Some(i) = self.sections.iter().position(|(n, _)| n == name) {
            i
        } else {
            self.sections.push((name.to_owned(), Vec::new()));
            self.sections.len() - 1
        };
        &mut self.sections[i].1
    }

    fn get(&self, section: &str, key: &str) -> Option<&str> {
        self.section(section)?
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    fn set(&mut self, section: &str, key: &str, value: String) {
        upsert(self.section_mut(section), key, value);
    }

    /// `configparser.write`와 같은 모양. 줄 끝은 파이썬 텍스트 쓰기처럼 OS 기본
    fn to_text(&self) -> String {
        let nl = if cfg!(windows) { "\r\n" } else { "\n" };
        let mut out = String::new();
        for (name, entries) in &self.sections {
            for part in ["[", name, "]", nl] {
                out.push_str(part);
            }
            for (k, v) in entries {
                for part in [k, " = ", &v.replace('\n', &format!("{nl}\t")), nl] {
                    out.push_str(part);
                }
            }
            out.push_str(nl);
        }
        out
    }
}
