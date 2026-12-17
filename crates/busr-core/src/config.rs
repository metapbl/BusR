//! 설정 파일 `DJ_Bus_Config.ini` 읽기·쓰기 (원본 【6-16】【6-17】).
//!
//! 형식은 파이썬 `configparser`(`optionxform = str`, 키 대소문자 유지)와 같게 읽고 쓴다.
//! [keys]는 읽지도 쓰지도 않고, 저장할 때 모르는 섹션·키와 함께 그대로 남긴다 (D042, D061).

use std::fmt;
use std::fs;
use std::io;
use std::path::Path;

/// ini `[route_rules]`가 없을 때 쓰는 노선별 (하루 운행 횟수, 교대 회차) (원본 `DEFAULT_ROUTE_RULES`)
pub const DEFAULT_RULES: [(&str, (usize, usize)); 6] = [
    ("110A고려대", (6, 3)),
    ("110B국민대", (6, 3)),
    ("143", (4, 2)),
    ("162", (6, 3)),
    ("1020", (10, 5)),
    ("1113", (14, 7)),
];
/// 갱신 주기 기본값(초). ini 값이 없거나 10 미만이거나 숫자가 아니면 이 값 (D021)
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
pub struct Config {
    /// `[options] autostart` — 실행 시 자동 기록 시작
    pub autostart: bool,
    /// `[options] source_sheet` — 엑셀 출처 시트
    pub source_sheet: bool,
    /// `[options] refresh_interval` — 갱신 주기(초)
    pub refresh_interval: u64,
    /// `[routes] selected` — 체크한 노선 (노선ID, 노선명), 저장 순서대로
    pub selected: Vec<(String, String)>,
    /// `[route_rules]` — 노선명별 (하루 운행 횟수, 교대 회차)
    pub rules: Vec<(String, (usize, usize))>,
    /// `[options] theme` (D061)
    pub theme: Theme,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            autostart: false,
            source_sheet: true,
            refresh_interval: DEFAULT_INTERVAL,
            selected: Vec::new(),
            rules: DEFAULT_RULES
                .iter()
                .map(|&(n, r)| (n.to_owned(), r))
                .collect(),
            theme: Theme::System,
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
    /// `[route_rules]` 값이 틀리면 그 앞 노선까지만 남는다 (원본은 한 `try`라 거기서 읽기를 멈춤).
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
        for item in doc.get("routes", "selected").unwrap_or("").split(',') {
            if let Some((rid, rnm)) = item.trim().split_once(':')
                && !rid.is_empty()
                && !rnm.is_empty()
            {
                upsert(&mut c.selected, rid, rnm.to_owned());
            }
        }
        if let Some(entries) = doc.section("route_rules") {
            c.rules.clear();
            for (name, v) in entries {
                let (trips, shift) = v.split_once(',').unwrap_or((v, ""));
                let trips = trips.trim().parse();
                let shift = if shift.is_empty() {
                    Ok(0)
                } else {
                    shift.trim().parse()
                };
                let (Ok(trips), Ok(shift)) = (trips, shift) else {
                    break;
                };
                c.rules.push((name.clone(), (trips, shift)));
            }
        }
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
        doc.set(
            "options",
            "refresh_interval",
            self.refresh_interval.to_string(),
        );
        doc.set("options", "theme", self.theme.ini().to_owned());
        let selected: Vec<String> = self
            .selected
            .iter()
            .map(|(rid, rnm)| format!("{rid}:{rnm}"))
            .collect();
        doc.set("routes", "selected", selected.join(","));
        *doc.section_mut("route_rules") = self
            .rules
            .iter()
            .map(|(name, (t, s))| (name.clone(), format!("{t},{s}")))
            .collect();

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
}

/// 원본 `_ini_str_to_bool`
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
