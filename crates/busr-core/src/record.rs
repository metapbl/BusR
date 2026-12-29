//! 실시간 기록 파일 저장과 완료 전환 (원본 【6-42】 `_rotate_live_file`, 【6-43】 `_core_excel_save`).
//!
//! 자동 저장 한 번 = [`Recorder::rollover`] 뒤 [`Recorder::save`]. 기록 중지·창 닫기 때의 마지막 저장은 `save`만 (원본 【6-41】).
//! 완료 전환은 지난 영업일 기록을 분석해 원자료·도착 누락·노선 분석 탭을 `_완료` 한 파일에 쓴다 (DBR D092, 원본은 `_분석완료`를 따로).
//! 실시간·완료 파일 이름은 빈 파일로 먼저 차지한다([`claim`]): 같은 폴더에서 여러 창이 같은 노선을 같은 초에 기록해도
//! 서로의 파일을 덮어쓰지 않는다 (D005).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use chrono::{NaiveDate, NaiveDateTime};

use crate::analyze::{Analysis, AnalyzeError, Form, RouteRules, analyze};
use crate::day::{business_day, business_day_of, claim, done_stem, live_stem, tag_of, v2_stem};
use crate::xlsx::{ReadError, Record, RouteInfo, read_done, read_observed, write_live};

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
    /// 노선 분석 탭의 불법 횟수 ([`Analysis::counts`]). 분석이 실패하면 원자료 탭만 썼다
    pub analysis: Result<Option<(usize, usize)>, AnalyzeError>,
}

/// 기록 파일 다시 분석이 실패한 까닭 (DBR D105)
#[derive(Debug)]
pub enum ReanalyzeError {
    Read(ReadError),
    Analyze(AnalyzeError),
    Save(SaveError),
}

impl fmt::Display for ReanalyzeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Read(e) => write!(f, "기록 파일을 읽지 못했습니다: {e}"),
            Self::Analyze(e) => write!(f, "{e}"),
            Self::Save(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for ReanalyzeError {}

/// 기록 파일(`_완료`·실시간)을 지금 모양(바퀴당 한 행, DBR D103·DBR D104)으로 다시 분석해 같은 폴더에 새 `_완료_v2`를 쓴다 (DBR D105).
/// 이름의 노선 태그는 `src`의 것을 따른다.
/// 원래 파일은 읽기만 한다. `info`: 노선 정보 줄 값, `source`: 출처를 넣는지.
///
/// # Errors
/// 읽기·분석·쓰기 실패. 실패하면 새 파일을 남기지 않는다.
pub fn reanalyze<S: std::hash::BuildHasher>(
    src: &Path,
    rules: &RouteRules,
    info: &HashMap<String, RouteInfo, S>,
    source: bool,
) -> Result<Done, ReanalyzeError> {
    let (records, _) = read_done(src).map_err(ReanalyzeError::Read)?;
    let observed = read_observed(src).map_err(ReanalyzeError::Read)?;
    let mut analysis =
        analyze(records.clone(), &observed, rules).map_err(ReanalyzeError::Analyze)?;
    analysis.form = Form::Trips;
    for s in &mut analysis.sheets {
        s.info = info.get(&s.name).cloned();
    }
    let dir = src.parent().unwrap_or(Path::new("."));
    let tag = tag_of(src);
    let path = claim(dir, &v2_stem(tag, analysis.days.1)).map_err(|e| {
        ReanalyzeError::Save(SaveError::Write(rust_xlsxwriter::XlsxError::IoError(e)))
    })?;
    let now = analysis.days.1.and_time(chrono::NaiveTime::MIN);
    let rec = Recorder::new(dir, tag, now, source);
    let refs: Vec<&Record> = records.iter().collect();
    let obs: Vec<&Record> = observed.iter().collect();
    rec.write(
        &refs,
        &obs,
        Some(&analysis),
        " 전체데이터(시간순)",
        now,
        &path,
    )
    .map_err(|e| {
        // 차지만 하고 못 쓴 빈 파일
        let _ = fs::remove_file(&path);
        ReanalyzeError::Save(e)
    })?;
    Ok(Done {
        path,
        analysis: Ok(analysis.counts()),
    })
}

/// 기록과 실시간 파일. 기록은 저장에 실패해도 메모리에 남아 다음 저장 때 함께 쓴다 (DBR D047).
#[derive(Debug)]
pub struct Recorder {
    dir: PathBuf,
    /// 파일 이름의 노선 태그 (`day::file_tag`, 한 번 실행 동안 같음, D012)
    tag: String,
    /// 실시간 파일 이름(확장자 없이). 첫 저장 때 이 이름(있으면 `_n`)을 차지한다
    live_stem: String,
    /// 실시간 파일. `claimed`가 거짓이면 아직 차지하기 전의 예정 이름이다 (다른 창의 파일일 수 있음)
    live: PathBuf,
    claimed: bool,
    records: Vec<Record>,
    /// 도착 누락 관찰 (DBR D093), 기록과 같은 영업일 규칙
    observed: Vec<Record>,
    /// 파일에 쓴 기록 수. 다시 써야 하면 `usize::MAX`
    saved: usize,
    /// 출처 시트 (옵션을 끄면 `None`, 다음 저장부터 반영)
    pub source: bool,
    /// 노선 탭 이름(노선 이름 앞 31자) → `_완료` 노선 탭 맨 위 노선 정보 (DBR D101)
    pub info: HashMap<String, RouteInfo>,
    /// 오늘 영업일의 운행이 모두 끝났다: 오늘 기록도 `_완료`로 넘긴다 (DBR D109)
    pub day_over: bool,
}

impl Recorder {
    /// `dir`에 노선 태그 `tag`·`now` 시각 이름의 실시간 파일로 기록을 시작한다. 파일은 첫 저장 때 생긴다.
    #[must_use]
    pub fn new(dir: &Path, tag: &str, now: NaiveDateTime, source: bool) -> Self {
        let live_stem = live_stem(tag, now);
        Self {
            dir: dir.to_owned(),
            tag: tag.to_owned(),
            live: dir.join(format!("{live_stem}.xlsx")),
            live_stem,
            claimed: false,
            records: Vec::new(),
            observed: Vec::new(),
            saved: 0,
            source,
            info: HashMap::new(),
            day_over: false,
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

    /// 이미 넣은 기록 `old`를 더 늦은 `new`로 바꾸고 시각 순서에 맞는 자리로 옮긴다 (DBR D145). 다음 저장 때 파일에도 쓴다.
    pub fn replace(&mut self, old: &Record, new: Record) {
        let Some(from) = self.records.iter().rposition(|r| r == old) else {
            return;
        };
        self.records.remove(from);
        let later = self.records[from..].iter().position(|r| r.time > new.time);
        let to = later.map_or(self.records.len(), |n| from + n);
        self.records.insert(to, new);
        self.saved = usize::MAX;
    }

    /// 이미 넣은 기록 `old`를 지운다 (DBR D147). 다음 저장 때 파일에도 쓴다.
    pub fn remove(&mut self, old: &Record) {
        if let Some(i) = self.records.iter().rposition(|r| r == old) {
            self.records.remove(i);
            self.saved = usize::MAX;
        }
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

    /// `_완료`로 넘길 영업일: 지난 영업일, 운행이 모두 끝났으면 오늘도 (DBR D109)
    fn past_days(&self, now: NaiveDateTime) -> BTreeSet<NaiveDate> {
        let today = business_day_of(now);
        self.records
            .iter()
            .chain(&self.observed)
            .filter_map(|r| business_day(&r.time))
            .filter(|d| *d != today || self.day_over)
            .collect()
    }

    /// `_완료`로 넘길 기록이 있다.
    #[must_use]
    pub fn completable(&self, now: NaiveDateTime) -> bool {
        !self.past_days(now).is_empty()
    }

    /// 지난 영업일([`day_over`](Self::day_over)면 오늘도) 기록이 있으면 `_완료` 한 파일을 만들고 새 실시간 파일로 넘어간다 (원본 【6-42】, DBR D092).
    /// `_완료`: 노선 분석 탭(`rules`), `YYYY-MM-DD 전체데이터(시간순)`, 누락 관찰, 수집 출처 및 판정 기준. 분석이 실패하면 원자료 탭만.
    /// 다 쓴 뒤 실시간 파일을 지운다. 이어서 [`save`](Self::save)를 불러 새 실시간 파일을 만든다.
    ///
    /// # Errors
    /// 실시간 파일이 열려 있어 옮기지 못함, 쓰기·이름 바꾸기 실패. 아무것도 바꾸지 않으므로 다음 저장 때 다시 시도한다 (DBR D047).
    pub fn rollover(&mut self, now: NaiveDateTime, rules: &RouteRules) -> io::Result<Option<Done>> {
        let new = self.past_days(now);
        let Some(&last) = new.last() else {
            return Ok(None);
        };
        // 메모리의 지난 영업일 것을 쓴다: 이번 갱신에서 닫힌 도착 누락(03:00 전 시각)은 아직 파일에 없을 수 있다 (DBR D093)
        let past = |r: &&Record| business_day(&r.time).is_some_and(|d| new.contains(&d));
        let records: Vec<&Record> = self.records.iter().filter(past).collect();
        let observed: Vec<&Record> = self.observed.iter().filter(past).collect();
        let analysis = analyze(
            records.iter().map(|&r| r.clone()).collect(),
            &observed.iter().map(|&r| r.clone()).collect::<Vec<_>>(),
            rules,
        )
        .map(|mut a| {
            // 바퀴당 한 행과 노선 정보 (DBR D103)
            a.form = Form::Trips;
            for s in &mut a.sheets {
                s.info = self.info.get(&s.name).cloned();
            }
            a
        });
        // 실시간 파일을 먼저 옆으로 옮긴다: 엑셀이 열고 있으면 여기서 실패해 아무것도 바꾸지 않는다
        let name = self.live.file_name().unwrap_or_default().to_string_lossy();
        let aside = self.dir.join(format!("~완료전환_{name}"));
        let moved = self.claimed && self.live.exists();
        if moved {
            fs::rename(&self.live, &aside)?;
        }
        let put_back = || {
            if moved {
                let _ = fs::rename(&aside, &self.live);
            }
        };
        // 원본처럼 마지막 날짜 이름 하나로 봉인 (같은 이름이 있으면 _완료_n, 덮어쓰지 않음)
        let done = claim(&self.dir, &done_stem(&self.tag, last)).inspect_err(|_| put_back())?;
        let tab = " 전체데이터(시간순)";
        if let Err(e) = self.write(&records, &observed, analysis.as_ref().ok(), tab, now, &done) {
            // 차지만 하고 못 쓴 빈 _완료
            let _ = fs::remove_file(&done);
            put_back();
            return Err(match e {
                SaveError::Write(x) => io::Error::other(x),
                SaveError::Locked(e) => e,
            });
        }
        if moved {
            // shortcut: 지우기 실패는 무시한다(내용은 모두 _완료에 있음). 남은 ~완료전환_ 파일은 사람이 지운다.
            let _ = fs::remove_file(&aside);
        }
        let keep = |r: &Record| business_day(&r.time).is_none_or(|d| !new.contains(&d));
        self.records.retain(keep);
        self.observed.retain(keep);
        self.live_stem = live_stem(&self.tag, now);
        self.live = self.dir.join(format!("{}.xlsx", self.live_stem));
        self.claimed = false;
        self.saved = usize::MAX; // 새 실시간 파일은 기록이 없어도 만든다 (원본: 빈 오늘 시트)
        Ok(Some(Done {
            path: done,
            analysis: analysis.map(|a| a.counts()),
        }))
    }

    /// 기록을 영업일별 시트로 실시간 파일에 쓴다 (원본 【6-43】). 임시 이름에 쓴 뒤 바꾼다 (DBR D014).
    /// 기록이 없으면 오늘 영업일 이름의 빈 시트를 쓴다.
    ///
    /// # Errors
    /// 쓰기 실패, 또는 실시간 파일이 열려 있어 바꾸지 못함. 기록은 남아 다음 저장 때 함께 쓴다.
    pub fn save(&mut self, now: NaiveDateTime) -> Result<(), SaveError> {
        let fresh = !self.claimed;
        if fresh {
            self.live = claim(&self.dir, &self.live_stem)
                .map_err(|e| SaveError::Write(rust_xlsxwriter::XlsxError::IoError(e)))?;
            self.claimed = true;
        }
        let records: Vec<&Record> = self.records.iter().collect();
        let observed: Vec<&Record> = self.observed.iter().collect();
        if let Err(e) = self.write(&records, &observed, None, "", now, &self.live) {
            if fresh {
                // 방금 차지한 빈 파일을 남기지 않는다 (다음 저장 때 다시 차지)
                let _ = fs::remove_file(&self.live);
                self.claimed = false;
            }
            return Err(e);
        }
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
        let result = write_live(&sheets, observed, analysis, self.source, &tmp)
            .map_err(SaveError::Write)
            .and_then(|()| fs::rename(&tmp, dest).map_err(SaveError::Locked));
        if result.is_err() {
            // 임시 파일이 안 생겼을 수도 있다
            let _ = fs::remove_file(&tmp);
        }
        result
    }
}
