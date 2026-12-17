//! 영업일과 기록 파일 이름 규칙 (원본 【6-36】 `_rotate_live_file`, 【6-37】 `_core_excel_save`, 【5-A】 `_start_day_analysis`).

use std::path::{Path, PathBuf};

use chrono::{Duration, NaiveDate, NaiveDateTime, Timelike};

const PREFIX: &str = "대진여객운행기록_";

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

/// 실시간 기록 파일 이름: `대진여객운행기록_YYYYMMDD_HHMMSS.xlsx` (만든 시각).
#[must_use]
pub fn live_name(now: NaiveDateTime) -> String {
    format!("{PREFIX}{}.xlsx", now.format("%Y%m%d_%H%M%S"))
}

/// 완료 파일 경로. 같은 이름이 있으면 `_완료_1`, `_완료_2` … 처음 비어 있는 이름 (기존 파일을 덮어쓰지 않는다, D014).
#[must_use]
pub fn done_path(dir: &Path, day: NaiveDate) -> PathBuf {
    let stem = format!("{PREFIX}{}_완료", day.format("%Y%m%d"));
    let mut path = dir.join(format!("{stem}.xlsx"));
    let mut n = 1;
    while path.exists() {
        path = dir.join(format!("{stem}_{n}.xlsx"));
        n += 1;
    }
    path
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
    fn day_live_name_uses_creation_time() {
        assert_eq!(
            live_name(dt("2026-12-09 07:05:09")),
            "대진여객운행기록_20261209_070509.xlsx"
        );
    }

    #[test]
    fn day_done_path_never_reuses_existing_name() {
        let dir = std::env::temp_dir().join(format!("dbr-day-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let day = d("2026-12-02");
        let first = done_path(&dir, day);
        assert!(first.ends_with("대진여객운행기록_20261202_완료.xlsx"));
        std::fs::write(&first, b"").unwrap();
        let second = done_path(&dir, day);
        assert!(second.ends_with("대진여객운행기록_20261202_완료_1.xlsx"));
        std::fs::write(&second, b"").unwrap();
        assert!(done_path(&dir, day).ends_with("대진여객운행기록_20261202_완료_2.xlsx"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
