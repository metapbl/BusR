//! 노선번호 → 버스회사 표 (D024). API는 공동배차 노선에도 회사 하나만 알려 줘서, 서울 열린데이터광장의
//! 버스노선 기본정보 엑셀(OA-15066, 이용허락범위 제한 없음)로 나머지 회사를 채운다.
//!
//! 실행 파일에 든 엑셀로 시작하고, 받은 새 판은 같은 엑셀 그대로 실행 파일 폴더에 둔다. 파일 시각이 받은 날이다.

use std::collections::HashMap;
use std::fs;
use std::io::{self, Cursor, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

use calamine::{Data, Reader, Xlsx};
use chrono::{DateTime, Local, NaiveDateTime};

/// 받은 엑셀의 파일 이름 (실행 파일 폴더)
pub const FILE: &str = "서울시버스노선기본정보.xlsx";
const BUILT_IN: &[u8] = include_bytes!("../data/서울시버스노선기본정보.xlsx");
/// 게시 페이지. 주소는 늘 같고 파일 번호만 바뀐다
const PAGE: &str = "https://data.seoul.go.kr/dataList/OA-15066/F/1/datasetView.do";
const DOWNLOAD: &str = "https://datafile.seoul.go.kr/bigfile/iot/inf/nio_download.do?useCache=false&infId=OA-15066&infSeq=1&seq=";
/// 사이트가 잠깐 이상한 응답을 줄 때 다시 받기까지 쉬는 시간
const RETRY: Duration = Duration::from_secs(10);
/// 받을 크기 상한 (2026-11월판 약 0.2MB)
const MAX_BYTES: u64 = 5_000_000;
/// 이보다 노선이 적으면 형식이 바뀐 것으로 본다 (2026-11월판 720개)
const MIN_ROUTES: usize = 500;

/// 노선번호 → 회사 이름들
pub type Corps = HashMap<String, Vec<String>>;

/// 새 표를 받지 못한 까닭 (로그 문구)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CorpError {
    /// 접속하지 못했거나 응답이 오류
    Network,
    /// 게시 페이지나 엑셀의 모양이 바뀌었다
    Format,
    /// 받은 표를 폴더에 쓰지 못했다
    Write,
}

/// 엑셀 첫 시트(평일)의 업체명·노선번호 칸. 머리글이나 노선 수가 이상하면 `None`.
#[must_use]
pub fn read(bytes: &[u8]) -> Option<Corps> {
    let mut book = Xlsx::new(Cursor::new(bytes)).ok()?;
    let range = book.worksheet_range_at(0)?.ok()?;
    let mut rows = range.rows();
    let head = rows.next()?;
    if head.first()? != &Data::String("업체명".into())
        || head.get(1)? != &Data::String("노선번호".into())
    {
        return None;
    }
    let mut corps = Corps::new();
    for row in rows {
        let [corp, route] =
            [0, 1].map(|i| row.get(i).map_or_else(String::new, ToString::to_string));
        let (corp, route) = (corp.trim(), route.trim());
        if corp.is_empty() || route.is_empty() {
            continue;
        }
        let list = corps.entry(route.to_owned()).or_default();
        if !list.iter().any(|c| c == corp) {
            list.push(corp.to_owned());
        }
    }
    (corps.len() >= MIN_ROUTES).then_some(corps)
}

/// 받아 둔 표, 없거나 깨졌으면 실행 파일에 든 표.
#[must_use]
pub fn load(dir: &Path) -> Corps {
    fs::read(dir.join(FILE))
        .ok()
        .and_then(|b| read(&b))
        .or_else(|| read(BUILT_IN))
        .unwrap_or_default()
}

/// 새 판을 받을 때가 됐는지: 받아 둔 표가 없거나 오늘 받은 것이 아니다 (D031).
#[must_use]
pub fn due(dir: &Path, now: NaiveDateTime) -> bool {
    fs::metadata(dir.join(FILE))
        .and_then(|m| m.modified())
        .map_or(true, |t| {
            DateTime::<Local>::from(t).date_naive() != now.date()
        })
}

/// 받은 엑셀을 임시 이름에 쓴 뒤 바꾼다. 여러 창이 함께 받아도 섞이지 않게 임시 이름에 프로세스 번호를 넣는다.
///
/// # Errors
/// 폴더에 쓰지 못하면.
pub fn store(dir: &Path, bytes: &[u8]) -> io::Result<()> {
    let tmp = dir.join(format!("{FILE}.{}.tmp", std::process::id()));
    fs::write(&tmp, bytes)
        .and_then(|()| fs::rename(&tmp, dir.join(FILE)))
        .inspect_err(|_| {
            let _ = fs::remove_file(&tmp);
        })
}

/// 새 표를 받는다. 안 되면 잠시 뒤 한 번 더. 최대 90초쯤 걸려 따로 도는 스레드에서 부른다.
///
/// # Errors
/// 두 번 모두 접속 실패, 페이지에서 파일 번호를 찾지 못함, 받은 것이 회사 표가 아님.
pub fn download() -> Result<Vec<u8>, CorpError> {
    twice(RETRY, fetch)
}

/// 실패하면 `wait`만큼 쉬고 한 번 더 한다.
fn twice<T>(wait: Duration, f: impl Fn() -> Result<T, CorpError>) -> Result<T, CorpError> {
    f().or_else(|_| {
        thread::sleep(wait);
        f()
    })
}

/// 게시 페이지에서 가장 새 파일을 찾아 받는다.
fn fetch() -> Result<Vec<u8>, CorpError> {
    let page = get(PAGE).ok_or(CorpError::Network)?;
    let seq = newest(&String::from_utf8_lossy(&page)).ok_or(CorpError::Format)?;
    let bytes = get(&format!("{DOWNLOAD}{seq}")).ok_or(CorpError::Network)?;
    read(&bytes).ok_or(CorpError::Format)?;
    Ok(bytes)
}

/// 페이지의 `downloadFile('75')` 가운데 가장 큰 번호.
fn newest(page: &str) -> Option<u32> {
    page.split("downloadFile('")
        .skip(1)
        .filter_map(|s| s.split('\'').next()?.parse().ok())
        .max()
}

/// https로 받는다. TLS 의존성을 더하지 않으려고 OS에 든 curl(Windows 10 1803부터, macOS)을 쓴다.
/// 다른 폴더의 같은 이름 프로그램을 부르지 않게 전체 경로로 부른다.
fn get(url: &str) -> Option<Vec<u8>> {
    let curl = if cfg!(windows) {
        PathBuf::from(std::env::var_os("SystemRoot")?).join(r"System32\curl.exe")
    } else {
        PathBuf::from("/usr/bin/curl")
    };
    let mut cmd = Command::new(curl);
    // -q: 사용자 curl 설정 파일을 읽지 않는다. 다른 주소로 넘겨도 따라가지 않는다
    cmd.args(["-q", "-sf", "--proto", "=https", "--max-time", "20", url])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = cmd.spawn().ok()?;
    let mut body = Vec::new();
    // 상한을 넘으면 읽기를 그만두고, 닫힌 출력에 쓰던 curl이 실패로 끝난다
    let read = child
        .stdout
        .take()?
        .take(MAX_BYTES + 1)
        .read_to_end(&mut body);
    let done = child.wait().ok()?.success();
    (read.is_ok() && done && body.len() as u64 <= MAX_BYTES).then_some(body)
}

#[cfg(test)]
mod tests {
    use chrono::TimeDelta;

    use super::*;

    #[test]
    fn corp_built_in_table_has_joint_routes() {
        let corps = read(BUILT_IN).expect("실행 파일에 든 표");
        assert_eq!(corps.len(), 720);
        let mut joint = corps["8221"].clone();
        joint.sort();
        assert_eq!(joint, ["북부운수", "상진운수", "태릉교통", "한성운수"]);
        assert_eq!(corps["0017"], ["보광교통"]);
    }

    #[test]
    fn corp_newest_file_on_page() {
        let page = "function downloadFile(seqNo) {}\
            <span onclick=\"javascript:downloadFile('9');\">a(20261015).xlsx</span>\
            <a href=\"javascript:downloadFile('75');\">b(20261102).xlsx</a>\
            <a href=\"javascript:downloadFile('74');\">";
        assert_eq!(newest(page), Some(75));
        assert_eq!(newest("<html>점검 중</html>"), None);
        // 번호가 아닌 글자는 주소에 넣지 않는다
        assert_eq!(newest("downloadFile('75&x=1')"), None);
    }

    #[test]
    fn corp_odd_files_are_refused() {
        assert_eq!(read(b"<html>"), None);
        for (head, rows) in [("업체명", 499), ("회사", 600)] {
            let mut book = rust_xlsxwriter::Workbook::new();
            let ws = book.add_worksheet();
            ws.write_row(0, 0, [head, "노선번호"]).expect("시험 엑셀");
            for i in 1..=rows {
                ws.write_row(i, 0, ["가나운수".to_owned(), i.to_string()])
                    .expect("시험 엑셀");
            }
            let bytes = book.save_to_buffer().expect("시험 엑셀");
            assert_eq!(read(&bytes), None, "{head} {rows}");
        }
    }

    #[test]
    fn corp_stored_table_is_used_for_the_day() {
        let dir = std::env::temp_dir().join(format!("busr_corp_{}", std::process::id()));
        fs::create_dir_all(&dir).expect("시험 폴더");
        let now = Local::now().naive_local();
        assert!(due(&dir, now), "받아 둔 표 없음");
        store(&dir, BUILT_IN).expect("쓰기");
        let got = fs::metadata(dir.join(FILE)).and_then(|m| m.modified());
        let got = DateTime::<Local>::from(got.expect("파일 시각")).naive_local();
        assert!(!due(&dir, got), "받은 날에는 다시 받지 않는다");
        assert!(due(&dir, got + TimeDelta::days(1)));
        assert_eq!(
            fs::read_dir(&dir).expect("시험 폴더").count(),
            1,
            "임시 파일"
        );
        fs::write(dir.join(FILE), b"broken").expect("쓰기");
        assert_eq!(load(&dir).len(), 720, "깨지면 든 표로");
        fs::remove_dir_all(&dir).expect("시험 폴더");
    }

    #[test]
    fn corp_download_is_tried_twice() {
        for (good_at, want, calls) in [(1, Ok(1), 1), (2, Ok(2), 2), (3, Err(CorpError::Format), 2)]
        {
            let n = std::cell::Cell::new(0);
            let got = twice(Duration::ZERO, || {
                n.set(n.get() + 1);
                if n.get() >= good_at {
                    Ok(n.get())
                } else {
                    Err(CorpError::Format)
                }
            });
            assert_eq!((got, n.get()), (want, calls));
        }
    }

    /// 실제 사이트에 접속한다: `cargo test -p busr-core corp_real -- --ignored`
    #[test]
    #[ignore = "인터넷 접속"]
    fn corp_real_site() {
        let bytes = download().expect("받기");
        assert!(read(&bytes).is_some());
    }
}
