//! 실시간 기록 파일 저장과 완료 전환 (원본 【6-35】~【6-39】).
//!
//! 자동 저장 한 번 = [`Recorder::rollover`] 뒤 [`Recorder::save`]. 기록 중지·창 닫기 때의 마지막 저장은 `save`만 (원본 【6-37】).
//! 완료 전환은 지난 영업일 기록을 분석해 원자료·도착 누락·노선 분석 탭을 `_완료` 한 파일에 쓴다 (D092, 원본은 `_분석완료`를 따로).

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use chrono::{NaiveDate, NaiveDateTime};

use crate::analyze::{Analysis, AnalyzeError, RouteRules, analyze};
use crate::day::{business_day, business_day_of, done_path, live_name};
use crate::xlsx::{Record, Source, write_live};

#[derive(Debug)]
pub enum SaveError {
    /// 임시 파일 쓰기 실패
    Write(rust_xlsxwriter::XlsxError),
    /// 실시간 파일로 바꾸지 못함 — 보통 엑셀로 열려 있음 (원본 `PermissionError`)
    Locked(io::Error),
}

impl fmt::Display for SaveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Write(e) => write!(f, "저장 오류: {e}"),
            Self::Locked(_) => write!(f, "엑셀 파일이 열려 있어 저장을 건너뜁니다."),
        }
    }
}

impl std::error::Error for SaveError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Write(e) => Some(e),
            Self::Locked(e) => Some(e),
        }
    }
}

/// 완료 전환 결과.
#[derive(Debug)]
pub struct Done {
    pub path: PathBuf,
    /// 노선 분석 탭의 불법 횟수. 분석이 실패하면 원자료 탭만 썼다
    pub analysis: Result<usize, AnalyzeError>,
}

/// 기록과 실시간 파일. 기록은 저장에 실패해도 메모리에 남아 다음 저장 때 함께 쓴다 (D047).
#[derive(Debug)]
pub struct Recorder {
    dir: PathBuf,
    /// 파일 이름의 노선 태그 (`day::file_tag`, 한 번 실행 동안 같음, D012)
    tag: String,
    live: PathBuf,
    records: Vec<Record>,
    /// 도착 누락 관찰 (D093), 기록과 같은 영업일 규칙
    observed: Vec<Record>,
    /// 완료 파일로 넘긴 영업일
    completed: HashSet<NaiveDate>,
    saved: usize,
    /// 출처 시트 (옵션을 끄면 `None`, 다음 저장부터 반영)
    pub source: Option<Source>,
}

impl Recorder {
    /// `dir`에 노선 태그 `tag`·`now` 시각 이름의 실시간 파일로 기록을 시작한다. 파일은 첫 저장 때 생긴다.
    #[must_use]
    pub fn new(dir: &Path, tag: &str, now: NaiveDateTime, source: Option<Source>) -> Self {
        Self {
            dir: dir.to_owned(),
            tag: tag.to_owned(),
            live: dir.join(live_name(tag, now)),
            records: Vec::new(),
            observed: Vec::new(),
            completed: HashSet::new(),
            saved: 0,
            source,
        }
    }

    #[must_use]
    pub fn live_path(&self) -> &Path {
        &self.live
    }

    #[must_use]
    pub fn records(&self) -> &[Record] {
        &self.records
    }

    pub fn push(&mut self, record: Record) {
        self.records.push(record);
    }

    pub fn push_observed(&mut self, record: Record) {
        self.observed.push(record);
    }

    fn count(&self) -> usize {
        self.records.len() + self.observed.len()
    }

    /// 아직 파일에 쓰지 않은 기록이 있다 (원본 `_saved_record_count` 비교).
    #[must_use]
    pub fn unsaved(&self) -> bool {
        self.saved != self.count()
    }

    /// 지난 영업일 기록이 있으면 `_완료` 한 파일을 만들고 새 실시간 파일로 넘어간다 (원본 【6-38】, D092).
    /// `_완료`: 출처, `YYYY-MM-DD 전체데이터(시간순)`, 누락 관찰, 노선 분석 탭(`rules`). 분석이 실패하면 원자료 탭만.
    /// 다 쓴 뒤 실시간 파일을 지운다. 이어서 [`save`](Self::save)를 불러 새 실시간 파일을 만든다.
    ///
    /// # Errors
    /// 실시간 파일이 열려 있어 옮기지 못함, 쓰기·이름 바꾸기 실패. 아무것도 바꾸지 않으므로 다음 저장 때 다시 시도한다 (D047).
    pub fn rollover(&mut self, now: NaiveDateTime, rules: &RouteRules) -> io::Result<Option<Done>> {
        let today = business_day_of(now);
        let new: BTreeSet<NaiveDate> = self
            .records
            .iter()
            .chain(&self.observed)
            .filter_map(|r| business_day(&r.time))
            .filter(|d| *d != today && !self.completed.contains(d))
            .collect();
        let Some(&last) = new.last() else {
            return Ok(None);
        };
        // 원본처럼 마지막 날짜 이름 하나로 봉인 (같은 이름이 있으면 _완료_n, 덮어쓰지 않음)
        let done = done_path(&self.dir, &self.tag, last);
        // 메모리의 지난 영업일 것을 쓴다: 이번 갱신에서 닫힌 도착 누락(03:00 전 시각)은 아직 파일에 없을 수 있다 (D093)
        let past = |r: &&Record| business_day(&r.time).is_some_and(|d| new.contains(&d));
        let records: Vec<&Record> = self.records.iter().filter(past).collect();
        let observed: Vec<&Record> = self.observed.iter().filter(past).collect();
        let analysis = analyze(
            records.iter().map(|&r| r.clone()).collect(),
            &observed.iter().map(|&r| r.clone()).collect::<Vec<_>>(),
            rules,
        );
        // 실시간 파일을 먼저 옆으로 옮긴다: 엑셀이 열고 있으면 여기서 실패해 아무것도 바꾸지 않는다
        let name = self.live.file_name().unwrap_or_default().to_string_lossy();
        let aside = self.dir.join(format!("~완료전환_{name}"));
        let moved = self.live.exists();
        if moved {
            fs::rename(&self.live, &aside)?;
        }
        let tab = " 전체데이터(시간순)";
        if let Err(e) = self.write(&records, &observed, analysis.as_ref().ok(), tab, now, &done) {
            if moved {
                let _ = fs::rename(&aside, &self.live);
            }
            return Err(match e {
                SaveError::Write(x) => io::Error::other(x),
                SaveError::Locked(e) => e,
            });
        }
        if moved {
            // shortcut: 지우기 실패는 무시한다(내용은 모두 _완료에 있음). 남은 ~완료전환_ 파일은 사람이 지운다.
            let _ = fs::remove_file(&aside);
        }
        self.completed.extend(new);
        let completed = &self.completed;
        let keep = |r: &Record| business_day(&r.time).is_none_or(|d| !completed.contains(&d));
        self.records.retain(keep);
        self.observed.retain(keep);
        self.live = self.dir.join(live_name(&self.tag, now));
        self.saved = usize::MAX; // 새 실시간 파일은 기록이 없어도 만든다 (원본: 빈 오늘 시트)
        Ok(Some(Done {
            path: done,
            analysis: analysis.map(|a| a.illegal),
        }))
    }

    /// 기록을 영업일별 시트로 실시간 파일에 쓴다 (원본 【6-39】). 임시 이름에 쓴 뒤 바꾼다 (D014).
    /// 기록이 없으면 오늘 영업일 이름의 빈 시트를 쓴다.
    ///
    /// # Errors
    /// 쓰기 실패, 또는 실시간 파일이 열려 있어 바꾸지 못함. 기록은 남아 다음 저장 때 함께 쓴다.
    pub fn save(&mut self, now: NaiveDateTime) -> Result<(), SaveError> {
        let records: Vec<&Record> = self.records.iter().collect();
        let observed: Vec<&Record> = self.observed.iter().collect();
        self.write(&records, &observed, None, "", now, &self.live)?;
        self.saved = self.count();
        Ok(())
    }

    /// 기록을 영업일별 시트(이름 = 영업일 + `tab`)로 `dest`에 쓴다: 임시 이름에 쓴 뒤 바꾼다.
    fn write(
        &self,
        records: &[&Record],
        observed: &[&Record],
        analysis: Option<&Analysis>,
        tab: &str,
        now: NaiveDateTime,
        dest: &Path,
    ) -> Result<(), SaveError> {
        let mut groups: BTreeMap<String, Vec<&Record>> = BTreeMap::new();
        for &r in records {
            // 시각 형식이 틀리면 원본처럼 "Unknown" 시트 (숫자로 시작하는 날짜 뒤에 온다)
            let name =
                business_day(&r.time).map_or_else(|| "Unknown".to_owned(), |d| format!("{d}{tab}"));
            groups.entry(name).or_default().push(r);
        }
        if groups.is_empty() {
            groups.insert(format!("{}{tab}", business_day_of(now)), Vec::new());
        }
        let sheets: Vec<_> = groups.into_iter().collect();
        let name = dest.file_name().unwrap_or_default().to_string_lossy();
        let tmp = self.dir.join(format!("~저장중_{name}"));
        let result = write_live(&sheets, observed, analysis, self.source.as_ref(), &tmp)
            .map_err(SaveError::Write)
            .and_then(|()| fs::rename(&tmp, dest).map_err(SaveError::Locked));
        if result.is_err() {
            // 임시 파일이 안 생겼을 수도 있다
            let _ = fs::remove_file(&tmp);
        }
        result
    }
}
