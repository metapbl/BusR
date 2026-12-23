//! 영업일과 기록 파일 이름 규칙 (원본 【6-32】 `_route_file_tag`, 【6-33】 `_start_monitoring`, 【6-42】 `_rotate_live_file`).

use std::fs::OpenOptions;
use std::io;
use std::path::{Path, PathBuf};

use chrono::{Duration, NaiveDate, NaiveDateTime, Timelike};

use crate::judge::type_label;

const PREFIX: &str = "운행기록_";

/// 파일 이름의 노선 태그 `{유형}_{번호}`: 첫 노선(고른 순서) 기준, 노선이 여럿이면 `_외n`(n = 나머지 수, D012).
/// 노선이 없으면 원본처럼 "노선". `routes`는 (노선 종류 코드, 노선 이름).
#[must_use]
pub fn file_tag(routes: &[(&str, &str)]) -> String {
    let Some(&(rtype, name)) = routes.first() else {
        return "노선".to_owned();
    };
    let name = if name.is_empty() { "노선" } else { name };
    let tag = format!("{}_{name}", type_label(rtype));
    match routes.len() - 1 {
        0 => tag,
        others => format!("{tag}_외{others}"),
    }
}

/// 새벽 3시 전은 전날 영업일이다.
#[must_use]
pub fn business_day_of(t: NaiveDateTime) -> NaiveDate {
    let shifted = if t.hour() < 3 {
        t - Duration::days(1)
    } else {
        t
    };
    shifted.date()
}

/// 기록의 데이터시각("YYYY-MM-DD HH:MM:SS") → 영업일. 형식이 틀리면 `None`(원본의 "Unknown").
#[must_use]
pub fn business_day(timestamp: &str) -> Option<NaiveDate> {
    NaiveDateTime::parse_from_str(timestamp, "%Y-%m-%d %H:%M:%S")
        .ok()
        .map(business_day_of)
}

/// 실시간 기록 파일 이름(확장자 없이): `운행기록_{태그}_YYYYMMDD_HHMMSS` (만든 시각, 태그는 [`file_tag`]).
#[must_use]
pub fn live_stem(tag: &str, now: NaiveDateTime) -> String {
    format!("{PREFIX}{tag}_{}", now.format("%Y%m%d_%H%M%S"))
}

/// 로그 파일 이름: `운행기록_YYYYMMDD_로그.txt` (영업일, DBR D114). 노선에 상관없이 하루 한 파일이고 여러 창이 함께 쓴다 (D023).
#[must_use]
pub fn log_name(now: NaiveDateTime) -> String {
    format!("{PREFIX}{}_로그.txt", business_day_of(now).format("%Y%m%d"))
}

/// 완료 파일 이름(확장자 없이): `운행기록_{태그}_YYYYMMDD_완료`.
#[must_use]
pub fn done_stem(tag: &str, day: NaiveDate) -> String {
    format!("{PREFIX}{tag}_{}_완료", day.format("%Y%m%d"))
}

/// 다시 분석한 완료 파일 이름(확장자 없이): `운행기록_{태그}_YYYYMMDD_완료_v2` (DBR D105).
#[must_use]
pub fn v2_stem(tag: &str, day: NaiveDate) -> String {
    format!("{}_v2", done_stem(tag, day))
}

/// 기록 파일 이름을 (노선 태그, 날짜부터 끝까지)로 나눈다: `운행기록_간선_650_외2_20261209_완료` → (`간선_650_외2`, `20261209_완료`).
/// 이름을 바꾼 파일이면 `None`.
fn split_stem(path: &Path) -> Option<(&str, &str)> {
    let rest = path.file_stem()?.to_str()?.strip_prefix(PREFIX)?;
    let (at, _) = rest.match_indices('_').find(|(i, _)| {
        let day = rest[i + 1..].split('_').next().unwrap_or_default();
        day.len() == 8 && day.bytes().all(|b| b.is_ascii_digit())
    })?;
    Some((&rest[..at], &rest[at + 1..]))
}

/// 기록 파일 이름의 노선 태그. 이름을 바꿔 알 수 없으면 "노선" ([`file_tag`]의 노선 없음과 같다).
#[must_use]
pub fn tag_of(path: &Path) -> &str {
    split_stem(path).map_or("노선", |(tag, _)| tag)
}

/// `dir`의 기록 파일(`운행기록_….xlsx`, 임시 이름 빼고), 노선에 상관없이 날짜가 새 것부터 (DBR D105).
/// 날짜를 모르는 이름은 맨 뒤. 폴더를 못 읽으면 빈 목록.
#[must_use]
pub fn record_files(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("xlsx"))
                && p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with(PREFIX))
        })
        .collect();
    files.sort_by(|a, b| {
        let day = |p| split_stem(p).map(|(_, day)| day);
        day(b).cmp(&day(a)).then_with(|| a.cmp(b))
    });
    files
}

/// `{stem}.xlsx`, 있으면 `{stem}_1.xlsx`, `{stem}_2.xlsx` … 중 처음 비어 있는 이름을 빈 파일로 만들어 차지한다.
/// 만들기(`create_new`)는 한 번에 되므로, 같은 폴더에서 여러 창이 같은 이름을 골라도 한 이름은 한 창만 갖는다
/// (기존 파일을 덮어쓰지 않는다, DBR D014, D005).
///
/// # Errors
/// 폴더가 없거나 쓸 수 없음.
pub fn claim(dir: &Path, stem: &str) -> io::Result<PathBuf> {
    let mut n = 0;
    loop {
        let path = if n == 0 {
            dir.join(format!("{stem}.xlsx"))
        } else {
            dir.join(format!("{stem}_{n}.xlsx"))
        };
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(_) => return Ok(path),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => n += 1,
            Err(e) => return Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dt(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S").unwrap()
    }
    fn d(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    #[test]
    fn day_0259_is_previous_business_day_0300_is_same_day() {
        assert_eq!(business_day("2026-12-03 02:59:59"), Some(d("2026-12-02")));
        assert_eq!(business_day("2026-12-03 03:00:00"), Some(d("2026-12-03")));
        assert_eq!(business_day("2026-01-01 00:10:00"), Some(d("2025-12-31")));
    }

    #[test]
    fn day_malformed_timestamp_is_none() {
        assert_eq!(business_day(""), None);
        assert_eq!(business_day("2026-12-03 3:00"), None);
    }

    #[test]
    fn day_file_tag_one_route_is_v123_name_more_routes_add_count() {
        assert_eq!(file_tag(&[("3", "650")]), "간선_650");
        assert_eq!(file_tag(&[("6", "9401")]), "광역_9401");
        assert_eq!(
            file_tag(&[("3", "650"), ("6", "9401"), ("4", "6630")]),
            "간선_650_외2"
        );
        assert_eq!(file_tag(&[("x", "N61"), ("3", "650")]), "기타_N61_외1");
        assert_eq!(file_tag(&[("3", "")]), "간선_노선");
        assert_eq!(file_tag(&[]), "노선");
    }

    #[test]
    fn day_live_name_uses_creation_time() {
        assert_eq!(
            live_stem("간선_650", dt("2026-12-09 07:05:09")),
            "운행기록_간선_650_20261209_070509"
        );
        assert_eq!(
            live_stem("간선_650_외2", dt("2026-12-09 07:05:09")),
            "운행기록_간선_650_외2_20261209_070509"
        );
    }

    #[test]
    fn day_tag_is_read_back_from_file_name() {
        let day = d("2026-12-09");
        for tag in ["간선_650", "간선_650_외2", "지선_6630", "노선"] {
            for stem in [
                live_stem(tag, dt("2026-12-09 07:05:09")),
                done_stem(tag, day),
                v2_stem(tag, day),
                format!("{}_1", v2_stem(tag, day)),
            ] {
                assert_eq!(tag_of(Path::new(&format!("x/{stem}.xlsx"))), tag, "{stem}");
            }
        }
        for name in [
            "운행기록_내 파일.xlsx",
            "20261209.xlsx",
            "운행기록_20261209.xlsx",
        ] {
            assert_eq!(tag_of(Path::new(name)), "노선", "{name}");
        }
    }

    #[test]
    fn day_record_files_are_newest_day_first() {
        let dir = std::env::temp_dir().join(format!("busr-day-files-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let want = [
            "운행기록_지선_6630_20261210_090000.xlsx",
            "운행기록_간선_650_20261209_완료_v2.xlsx",
            "운행기록_간선_650_20261209_완료.XLSX",
            "운행기록_광역_9401_20261209_완료.xlsx",
            "운행기록_광역_9401_20261208_완료.xlsx",
            "운행기록_내 파일.xlsx",
        ];
        let other = [
            "~저장중_운행기록_간선_650_20261209_완료.xlsx",
            "운행기록_20261209_로그.txt",
            "메모.xlsx",
        ];
        for name in want.iter().chain(&other) {
            std::fs::write(dir.join(name), b"").unwrap();
        }
        let names: Vec<_> = record_files(&dir)
            .iter()
            .map(|p| p.file_name().unwrap().to_str().unwrap().to_owned())
            .collect();
        assert_eq!(names, want);
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(record_files(&dir).is_empty(), "없는 폴더");
    }

    #[test]
    fn day_claim_never_reuses_existing_name() {
        let dir = std::env::temp_dir().join(format!("busr-day-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let stem = done_stem("간선_650", d("2026-12-02"));
        assert_eq!(stem, "운행기록_간선_650_20261202_완료");
        std::fs::write(dir.join(format!("{stem}.xlsx")), b"old").unwrap();
        let first = claim(&dir, &stem).unwrap();
        assert!(first.ends_with("운행기록_간선_650_20261202_완료_1.xlsx"));
        assert!(
            claim(&dir, &stem)
                .unwrap()
                .ends_with("운행기록_간선_650_20261202_완료_2.xlsx")
        );
        assert_eq!(
            std::fs::read(dir.join(format!("{stem}.xlsx"))).unwrap(),
            b"old"
        );
        assert!(
            claim(&dir, &done_stem("간선_650_외1", d("2026-12-02")))
                .unwrap()
                .ends_with("운행기록_간선_650_외1_20261202_완료.xlsx")
        );
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(claim(&dir, &stem).is_err(), "없는 폴더");
    }

    #[test]
    fn day_claim_from_many_threads_gives_distinct_names() {
        // 여러 창이 같은 순간 같은 이름을 고르는 경우
        let dir = std::env::temp_dir().join(format!("busr-day-race-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let stem = live_stem("간선_650", dt("2026-12-09 07:05:09"));
        let barrier = std::sync::Barrier::new(8);
        let mut got: Vec<PathBuf> = std::thread::scope(|s| {
            let handles: Vec<_> = (0..8)
                .map(|_| {
                    s.spawn(|| {
                        barrier.wait();
                        claim(&dir, &stem).unwrap()
                    })
                })
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });
        got.sort();
        got.dedup();
        assert_eq!(got.len(), 8);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
