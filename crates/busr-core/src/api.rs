//! 서울시 버스 API 호출 (원본 【2-4】 URL, 【6-23】 `fetch_api`).
//!
//! 메인 → 보조 키 순서로 부르고, 한도 초과·미등록 키·HTTP 오류·깨진 응답·네트워크 오류는 다음 키로 넘어간다.
//! 인증키는 이 모듈 밖으로 나가지 않는다: 결과와 오류에 URL·키·라이브러리 오류 문구를 싣지 않는다 (DBR D014).
//! 서버가 https(443)를 열어 두지 않아 http로 부른다 (DBR D033, 2026-12-09 확인).

use std::collections::HashMap;
use std::thread;
use std::time::Duration;

use quick_xml::events::Event;
use ureq::Agent;

/// 원본 【2-4】의 http 주소 앞부분.
pub const BASE_URL: &str = "http://ws.bus.go.kr/api/rest";
/// 원본 `requests.get(..., timeout=10)`.
pub const TIMEOUT: Duration = Duration::from_secs(10);

/// 부르는 API 5종.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Endpoint {
    /// getBusPosByRtid: 노선의 버스 위치 (출발 판정)
    Pos1,
    /// getBusPosByRouteSt: 구간의 버스 위치 (도착 판정)
    Pos2,
    /// getStaionByRoute: 노선 정류소 목록
    Slst,
    /// getRouteInfo: 노선 정보 (첫차·막차)
    Rinf,
    /// getBusRouteList: 노선 번호 검색
    Srch,
}

impl Endpoint {
    pub const ALL: [Self; 5] = [Self::Pos1, Self::Pos2, Self::Slst, Self::Rinf, Self::Srch];

    /// `BASE_URL` 뒤의 경로 (API 현황 표의 URL)
    #[must_use]
    pub fn path(self) -> &'static str {
        match self {
            Self::Pos1 => "/buspos/getBusPosByRtid",
            Self::Pos2 => "/buspos/getBusPosByRouteSt",
            Self::Slst => "/busRouteInfo/getStaionByRoute",
            Self::Rinf => "/busRouteInfo/getRouteInfo",
            Self::Srch => "/busRouteInfo/getBusRouteList",
        }
    }

    /// API 호출 현황 표의 이름 (원본 `api_stats_today` 키).
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Pos1 => "POS1",
            Self::Pos2 => "POS2",
            Self::Slst => "SLST",
            Self::Rinf => "RINF",
            Self::Srch => "SRCH",
        }
    }
}

/// 응답의 `itemList` 하나: 자식 요소 이름 → 글자 (원본 `findtext(이름)`).
pub type Item = HashMap<String, String>;

/// 호출 결과 (원본 `fetch_api` 반환값).
#[derive(Debug, PartialEq, Eq)]
pub enum Reply {
    /// headerCd 0: `itemList`들
    Items(Vec<Item>),
    /// "결과가 없습니다"·NODATA (원본 `('NO_BUS', …)`)
    NoData,
    /// 모든 키가 실패 (원본 `None`). `warn_limit`: 모든 키가 한도 초과라 경고를 띄울 차례 (하루 1회)
    Failed { warn_limit: bool },
}

/// 인증키 확인 결과 (원본 【6-19】 `_test_key`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyCheck {
    /// headerCd 0·3·4
    Valid,
    /// 한도 초과 — 유효로 본다
    Limit,
    /// 등록되지 않은 인증키
    Rejected,
    /// 그 밖의 headerCd (원본 "오류코드: {code}")
    Code(String),
    /// 응답을 못 받았거나 XML이 아님. 원본은 예외 문구를 보이지만 키가 든 URL이 섞여 내용은 버린다 (DBR D014)
    Error,
}

/// 미등록 키로 보는 응답 문구 (원본 【6-19】 `_test_key`, 대문자로 비교).
const REJECT_PATTERNS: [&str; 3] = ["NOT REGISTERED", "UNREGISTERED", "SERVICE KEY IS NOT"];

/// 한도 초과로 보는 응답 문구 (대문자로 비교).
/// 원본 목록의 `<headerCd>22</headerCd>`는 대문자로 바꾼 응답과 비교해 맞은 적이 없어 넣지 않는다.
const LIMIT_PATTERNS: [&str; 4] = ["TOO MANY", "LIMITED NUMBER", "LIMITED_NUMBER", "RATE LIMIT"];

/// 키를 차례로 써 본 결과. `reply`가 없으면 모든 키가 실패.
#[derive(Default)]
struct Outcome {
    reply: Option<Reply>,
    /// 읽은 응답 수 (호출 현황)
    read: u32,
    limited: usize,
    tried: usize,
}

/// 서울시 API 호출기. 인증키를 들고 있으므로 `Debug`를 두지 않는다.
pub struct Client {
    agent: Agent,
    base: String,
    keys: [String; 2],
    limit_warned: bool,
    /// 오늘 성공적으로 읽은 응답 수 (`Endpoint::ALL` 순서)
    pub stats_today: [u32; 5],
    pub stats_yesterday: [u32; 5],
}

impl Client {
    /// `base`: [`BASE_URL`] (시험 때는 가짜 서버). 키는 메인·보조 순, 빈 문자열이면 건너뛴다.
    #[must_use]
    pub fn new(base: &str, main_key: &str, back_key: &str, timeout: Duration) -> Self {
        let agent: Agent = Agent::config_builder()
            .timeout_global(Some(timeout))
            .http_status_as_error(false)
            .build()
            .into();
        Self {
            agent,
            base: base.to_owned(),
            keys: [main_key.to_owned(), back_key.to_owned()],
            limit_warned: false,
            stats_today: [0; 5],
            stats_yesterday: [0; 5],
        }
    }

    /// 인증키가 하나라도 있는지
    #[must_use]
    pub fn has_key(&self) -> bool {
        self.keys.iter().any(|k| !k.is_empty())
    }

    /// 인증키를 바꾼다. 호출 현황은 그대로 둔다.
    pub fn set_keys(&mut self, main_key: &str, back_key: &str) {
        self.keys = [main_key.to_owned(), back_key.to_owned()];
    }

    /// 날짜가 바뀌면 부른다: 오늘 현황을 어제로 옮기고, 한도 경고를 다시 띄울 수 있게 한다 (원본 【6-38】 ①).
    pub fn new_day(&mut self) {
        self.stats_yesterday = std::mem::take(&mut self.stats_today);
        self.limit_warned = false;
    }

    /// API를 부른다 (원본 【6-23】). `params`에 인증키는 넣지 않는다.
    pub fn fetch(&mut self, endpoint: Endpoint, params: &[(&str, &str)]) -> Reply {
        let outcome = self.call(endpoint, params);
        self.settle(endpoint, outcome)
    }

    /// 같은 API를 인자만 바꿔 동시에 부른다 (시작 때 노선 검색 10회, DBR D025). 결과·호출 현황·한도 경고는
    /// `queries` 순서로 [`fetch`](Self::fetch)를 차례로 부른 것과 같다.
    pub fn fetch_all(&mut self, endpoint: Endpoint, queries: &[Vec<(&str, &str)>]) -> Vec<Reply> {
        let outcomes: Vec<Outcome> = thread::scope(|s| {
            let handles: Vec<_> = queries
                .iter()
                .map(|q| s.spawn(|| self.call(endpoint, q)))
                .collect();
            handles
                .into_iter()
                .map(|h| h.join().unwrap_or_else(|e| std::panic::resume_unwind(e)))
                .collect()
        });
        outcomes
            .into_iter()
            .map(|o| self.settle(endpoint, o))
            .collect()
    }

    fn settle(&mut self, endpoint: Endpoint, o: Outcome) -> Reply {
        self.stats_today[endpoint as usize] += o.read;
        if let Some(reply) = o.reply {
            return reply;
        }
        let warn_limit = o.limited > 0 && o.limited >= o.tried && !self.limit_warned;
        self.limit_warned |= warn_limit;
        Reply::Failed { warn_limit }
    }

    /// 키를 차례로 써 본다. 상태는 바꾸지 않는다 (동시 호출용).
    fn call(&self, endpoint: Endpoint, params: &[(&str, &str)]) -> Outcome {
        let url = format!("{}{}", self.base, endpoint.path());
        let mut o = Outcome::default();
        for key in &self.keys {
            if key.is_empty() {
                continue;
            }
            o.tried += 1;
            let request = params
                .iter()
                .fold(self.agent.get(&url), |r, (k, v)| r.query(*k, *v))
                .query("ServiceKey", percent_decode(key));
            // 네트워크·읽기 오류는 다음 키로 (원본 `except: continue`). 오류 내용에는 키가 든 URL이 있어 버린다.
            let Ok(mut response) = request.call() else {
                continue;
            };
            let status = response.status().as_u16();
            let Ok(text) = response.body_mut().read_to_string() else {
                continue;
            };
            let upper = text.to_uppercase();
            if LIMIT_PATTERNS.iter().any(|p| upper.contains(p)) {
                o.limited += 1;
                continue;
            }
            if text.contains("SERVICE KEY IS NOT REGISTERED") || text.contains("UNREGISTERED_KEY") {
                continue;
            }
            if status != 200 {
                continue;
            }
            let Some(doc) = parse(&text) else {
                continue;
            };
            o.read += 1;
            if doc.header_cd == "0" {
                o.reply = Some(Reply::Items(doc.items));
                break;
            }
            if doc.header_msg.contains("결과가 없습니다") || doc.header_msg.contains("NODATA")
            {
                o.reply = Some(Reply::NoData);
                break;
            }
        }
        o
    }

    /// 인증키 하나를 노선 검색("143")으로 확인한다 (원본 【6-19】 `_test_key`). 들고 있는 키는 쓰지 않는다.
    /// 원본처럼 키를 풀지 않고 그대로 보낸다(`fetch`만 `%XX`를 푼다). 시간 제한은 원본 8초 대신 이 호출기의 값.
    pub fn check_key(&mut self, key: &str) -> KeyCheck {
        let url = format!("{}{}", self.base, Endpoint::Srch.path());
        let request = self
            .agent
            .get(&url)
            .query("ServiceKey", key)
            .query("strSrch", "143");
        let Ok(mut response) = request.call() else {
            return KeyCheck::Error;
        };
        let status = response.status().as_u16();
        let Ok(text) = response.body_mut().read_to_string() else {
            return KeyCheck::Error;
        };
        self.stats_today[Endpoint::Srch as usize] += 1;
        let upper = text.to_uppercase();
        if LIMIT_PATTERNS.iter().any(|p| upper.contains(p)) {
            return KeyCheck::Limit;
        }
        // 2026-12 서버는 등록되지 않은 키에 HTTP 401 JSON("유효하지 않은 서비스키입니다")을 준다.
        // 원본은 이를 "오류: …"로 보였지만 F6 수용 기준대로 미등록으로 본다
        if status == 401 || REJECT_PATTERNS.iter().any(|p| upper.contains(p)) {
            return KeyCheck::Rejected;
        }
        match parse(&text).map(|doc| doc.header_cd.trim().to_owned()) {
            None => KeyCheck::Error,
            Some(cd) if matches!(cd.as_str(), "0" | "3" | "4") => KeyCheck::Valid,
            Some(cd) => KeyCheck::Code(cd),
        }
    }
}

/// 원본 `urllib.parse.unquote`: `%XX`를 바이트로 바꾼다 (공공데이터포털 "인코딩" 키도 받는다).
fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = bytes
            .get(i + 1..i + 3)
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match (bytes[i], hex) {
            (b'%', Some(b)) => {
                out.push(b);
                i += 3;
            }
            (b, _) => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

struct Doc {
    header_cd: String,
    header_msg: String,
    items: Vec<Item>,
}

/// 응답 XML: 처음 나오는 headerCd·headerMsg (원본 `findtext(".//…")`)와 `itemList`들의 자식 글자.
/// 원본 `ET.fromstring`처럼 요소가 없거나 닫히지 않은 문서는 `None`.
fn parse(xml: &str) -> Option<Doc> {
    let mut reader = quick_xml::Reader::from_str(xml);
    let mut doc = Doc {
        header_cd: String::new(),
        header_msg: String::new(),
        items: Vec::new(),
    };
    let (mut seen_cd, mut seen_msg) = (false, false);
    let mut path: Vec<String> = Vec::new();
    let mut text = String::new();
    let mut item: Option<Item> = None;
    let mut seen_root = false;
    loop {
        match reader.read_event().ok()? {
            Event::Start(e) => {
                seen_root = true;
                let name = e.local_name().as_ref().to_owned();
                if name == "itemList" {
                    item = Some(Item::new());
                }
                path.push(name);
                text.clear();
            }
            Event::Empty(e) => {
                seen_root = true;
                // 빈 자식 요소는 빈 글자로 (원본 findtext → "")
                if let Some(it) = item.as_mut()
                    && path.last().is_some_and(|p| p == "itemList")
                {
                    it.entry(e.local_name().as_ref().to_owned()).or_default();
                }
            }
            Event::Text(t) => text.push_str(&t.xml10_content()),
            Event::CData(t) => text.push_str(&t.xml10_content()),
            Event::GeneralRef(r) => {
                if let Some(c) = r.resolve_char_ref().ok()? {
                    text.push(c);
                } else if let Some(s) = quick_xml::escape::resolve_predefined_entity(&r) {
                    text.push_str(s);
                }
            }
            Event::End(_) => {
                let name = path.pop().unwrap_or_default();
                if name == "itemList" {
                    doc.items.extend(item.take());
                } else if let Some(it) = item.as_mut()
                    && path.last().is_some_and(|p| p == "itemList")
                {
                    // 같은 이름이 둘이면 원본 findtext처럼 첫 것
                    it.entry(name).or_insert_with(|| text.clone());
                } else if name == "headerCd" && !seen_cd {
                    seen_cd = true;
                    doc.header_cd.clone_from(&text);
                } else if name == "headerMsg" && !seen_msg {
                    seen_msg = true;
                    doc.header_msg.clone_from(&text);
                }
                text.clear();
            }
            Event::Eof => return (seen_root && path.is_empty()).then_some(doc),
            Event::Comment(_) | Event::Decl(_) | Event::PI(_) | Event::DocType(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};
    use std::thread;

    use super::*;

    const MAIN: &str = "MAIN%2BKEY%2F%3D%3D"; // 공공데이터포털 "인코딩" 키 모양
    const BACK: &str = "BACK+KEY/=="; // "디코딩" 키 모양

    /// 가짜 응답: (상태, 본문), 또는 응답하지 않고 붙잡고 있기(타임아웃)
    enum Answer {
        Http(u16, String),
        Hang,
    }

    fn ok(items: &str) -> Answer {
        Answer::Http(
            200,
            format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?><ServiceResult><comMsgHeader/><msgHeader><headerCd>0</headerCd><headerMsg>정상적으로 처리되었습니다.</headerMsg><itemCount>0</itemCount></msgHeader><msgBody>{items}</msgBody></ServiceResult>"
            ),
        )
    }

    fn header(cd: &str, msg: &str) -> Answer {
        Answer::Http(
            200,
            format!(
                "<ServiceResult><msgHeader><headerCd>{cd}</headerCd><headerMsg>{msg}</headerMsg></msgHeader><msgBody/></ServiceResult>"
            ),
        )
    }

    /// 답을 차례로 하나씩 돌려주는 서버. 반환: (주소, 받은 요청 경로들)
    fn serve(answers: Vec<Answer>) -> (String, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}/api/rest", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&seen);
        thread::spawn(move || {
            for answer in answers {
                let (mut stream, _) = listener.accept().unwrap();
                let mut buf = Vec::new();
                let mut byte = [0; 1];
                while !buf.ends_with(b"\r\n\r\n") && stream.read(&mut byte).unwrap() == 1 {
                    buf.push(byte[0]);
                }
                let line = String::from_utf8_lossy(&buf);
                let target = line.split(' ').nth(1).unwrap_or_default().to_owned();
                log.lock().unwrap().push(target);
                match answer {
                    Answer::Http(status, body) => {
                        let head = format!(
                            "HTTP/1.1 {status} X\r\nContent-Type: text/xml;charset=UTF-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        stream.write_all(head.as_bytes()).unwrap();
                        stream.write_all(body.as_bytes()).unwrap();
                    }
                    // 다음 연결을 막지 않도록 따로 붙잡는다
                    Answer::Hang => drop(thread::spawn(move || {
                        thread::sleep(Duration::from_secs(2));
                        drop(stream);
                    })),
                }
            }
        });
        (base, seen)
    }

    fn client(base: &str, main: &str, back: &str) -> Client {
        Client::new(base, main, back, Duration::from_millis(500))
    }

    /// 요청 경로에서 `ServiceKey` 값 (디코딩한 것)
    fn sent_keys(seen: &Mutex<Vec<String>>) -> Vec<String> {
        seen.lock()
            .unwrap()
            .iter()
            .map(|t| {
                let v = t.split("ServiceKey=").nth(1).unwrap_or_default();
                percent_decode(v.split('&').next().unwrap_or_default())
            })
            .collect()
    }

    const BUS: &str = "<itemList><plainNo>서울74사0001</plainNo><lastStnId>S2</lastStnId><dataTm>20261209100025</dataTm></itemList>";

    #[test]
    fn api_main_key_over_limit_retries_with_back_key() {
        let (base, seen) = serve(vec![
            header("22", "LIMITED NUMBER OF SERVICE REQUESTS EXCEEDS"),
            ok(BUS),
        ]);
        let mut c = client(&base, MAIN, BACK);
        let Reply::Items(items) = c.fetch(Endpoint::Pos1, &[("busRouteId", "100100001")]) else {
            panic!("목록이 와야 한다");
        };
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["plainNo"], "서울74사0001");
        assert_eq!(sent_keys(&seen), ["MAIN+KEY/==", "BACK+KEY/=="]);
        let first = seen.lock().unwrap()[0].clone();
        assert!(
            first.starts_with("/api/rest/buspos/getBusPosByRtid?busRouteId=100100001&"),
            "{first}"
        );
        assert!(first.contains("ServiceKey=MAIN%2BKEY%2F%3D%3D"), "{first}");
        assert_eq!(c.stats_today, [1, 0, 0, 0, 0]);
    }

    #[test]
    fn api_all_keys_over_limit_warns_once_per_day() {
        let limit = || {
            Answer::Http(200, "<OpenAPI_ServiceResponse><returnAuthMsg>LIMITED_NUMBER_OF_SERVICE_REQUESTS_EXCEEDS_ERROR</returnAuthMsg></OpenAPI_ServiceResponse>".into())
        };
        let (base, _) = serve(vec![
            limit(),
            limit(),
            limit(),
            limit(),
            ok(""),
            limit(),
            limit(),
        ]);
        let mut c = client(&base, MAIN, BACK);
        assert_eq!(
            c.fetch(Endpoint::Srch, &[("strSrch", "1")]),
            Reply::Failed { warn_limit: true }
        );
        assert_eq!(
            c.fetch(Endpoint::Srch, &[("strSrch", "1")]),
            Reply::Failed { warn_limit: false }
        );
        assert_eq!(
            c.fetch(Endpoint::Srch, &[("strSrch", "1")]),
            Reply::Items(vec![])
        );
        c.new_day();
        assert_eq!(
            (c.stats_today, c.stats_yesterday),
            ([0; 5], [0, 0, 0, 0, 1])
        );
        assert_eq!(
            c.fetch(Endpoint::Srch, &[("strSrch", "1")]),
            Reply::Failed { warn_limit: true }
        );
    }

    /// 연결마다 따로, 요청 경로를 보고 300ms 뒤에 답하는 서버
    fn serve_each(answer: fn(&str) -> Answer) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}/api/rest", listener.local_addr().unwrap());
        thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                thread::spawn(move || {
                    let mut buf = Vec::new();
                    let mut byte = [0; 1];
                    while !buf.ends_with(b"\r\n\r\n") && stream.read(&mut byte).unwrap() == 1 {
                        buf.push(byte[0]);
                    }
                    let line = String::from_utf8_lossy(&buf).into_owned();
                    thread::sleep(Duration::from_millis(300));
                    let Answer::Http(status, body) = answer(&line) else {
                        return;
                    };
                    let head = format!(
                        "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    stream.write_all(head.as_bytes()).unwrap();
                    stream.write_all(body.as_bytes()).unwrap();
                });
            }
        });
        base
    }

    #[test]
    fn api_fetch_all_is_concurrent_and_settles_in_order() {
        // 0·1: 두 키 모두 한도 초과, 2: 결과 없음, 나머지: 검색어를 이름으로 한 항목 하나
        let base = serve_each(|req| {
            let q = req
                .split("strSrch=")
                .nth(1)
                .and_then(|s| s.get(..1))
                .unwrap();
            match q {
                "0" | "1" => Answer::Http(200, "LIMITED_NUMBER_OF_SERVICE_REQUESTS".into()),
                "2" => header("4", "결과가 없습니다."),
                _ => ok(&format!(
                    "<itemList><busRouteNm>{q}</busRouteNm></itemList>"
                )),
            }
        });
        let mut c = client(&base, MAIN, BACK);
        let queries: Vec<String> = ('0'..='9').map(String::from).collect();
        let queries: Vec<Vec<(&str, &str)>> = queries
            .iter()
            .map(|q| vec![("strSrch", q.as_str())])
            .collect();
        let started = std::time::Instant::now();
        let replies = c.fetch_all(Endpoint::Srch, &queries);
        // 12회(한도 초과는 키 두 개) × 300ms를 차례로 부르면 3.6초
        assert!(
            started.elapsed() < Duration::from_millis(1500),
            "{:?}",
            started.elapsed()
        );
        assert_eq!(replies[0], Reply::Failed { warn_limit: true });
        assert_eq!(replies[1], Reply::Failed { warn_limit: false });
        assert_eq!(replies[2], Reply::NoData);
        for (i, r) in replies.iter().enumerate().skip(3) {
            let name = i.to_string();
            assert_eq!(
                *r,
                Reply::Items(vec![HashMap::from([("busRouteNm".to_owned(), name)])])
            );
        }
        assert_eq!(c.stats_today, [0, 0, 0, 0, 8]);
    }

    #[test]
    fn api_one_key_over_limit_and_other_failing_does_not_warn() {
        let (base, _) = serve(vec![
            header("22", "LIMITED NUMBER OF SERVICE REQUESTS EXCEEDS ERROR."),
            Answer::Http(500, String::new()),
        ]);
        let mut c = client(&base, MAIN, BACK);
        assert_eq!(
            c.fetch(Endpoint::Pos1, &[]),
            Reply::Failed { warn_limit: false }
        );
    }

    #[test]
    fn api_header_code_22_alone_is_not_limit() {
        let (base, _) = serve(vec![header("22", "x"), header("22", "x")]);
        let mut c = client(&base, MAIN, BACK);
        assert_eq!(
            c.fetch(Endpoint::Pos1, &[]),
            Reply::Failed { warn_limit: false }
        );
    }

    #[test]
    fn api_failures_fall_through_to_back_key() {
        let failures = [
            Answer::Hang,
            Answer::Http(500, String::new()),
            Answer::Http(401, r#"{"error":"Unauthorized","message":"유효하지 않은 서비스키입니다","status":401}"#.into()),
            Answer::Http(200, "<OpenAPI_ServiceResponse><returnReasonCode>30</returnReasonCode><returnAuthMsg>SERVICE KEY IS NOT REGISTERED ERROR.</returnAuthMsg></OpenAPI_ServiceResponse>".into()),
            Answer::Http(200, "<ServiceResult><msgHeader><headerCd>0</headerCd>".into()),
            Answer::Http(200, r#"{"ok":true}"#.into()),
            header("8", "요청 제한 시간 내 응답 없음"),
            // 원본처럼 headerCd 22만으로는 한도 초과로 보지 않는다
            header("22", "x"),
        ];
        for failure in failures {
            let (base, seen) = serve(vec![failure, ok(BUS)]);
            let mut c = client(&base, MAIN, BACK);
            let reply = c.fetch(
                Endpoint::Pos2,
                &[("busRouteId", "1"), ("startOrd", "1"), ("endOrd", "60")],
            );
            assert!(
                matches!(&reply, Reply::Items(i) if i.len() == 1),
                "{reply:?}"
            );
            assert_eq!(sent_keys(&seen).len(), 2);
        }
    }

    #[test]
    fn api_no_data_and_missing_keys() {
        let (base, seen) = serve(vec![header("4", "결과가 없습니다.")]);
        let mut c = client(&base, "", BACK);
        assert_eq!(c.fetch(Endpoint::Pos2, &[]), Reply::NoData);
        assert_eq!(sent_keys(&seen), ["BACK+KEY/=="]);
        assert_eq!(c.stats_today, [0, 1, 0, 0, 0]);
        let mut none = client(&base, "", "");
        assert_eq!(
            none.fetch(Endpoint::Pos1, &[]),
            Reply::Failed { warn_limit: false }
        );
    }

    /// 노선 검색 창(원본 【6-20】 `_search_run`): 번호 글자로 SRCH를 불러 노선 ID·이름·종류를 읽는다
    #[test]
    fn api_route_search_by_number() {
        let (base, seen) = serve(vec![ok(
            "<itemList><busRouteId>100100100</busRouteId><busRouteNm>650</busRouteNm><routeType>3</routeType></itemList>\
             <itemList><busRouteId>113900001</busRouteId><busRouteNm>마포09</busRouteNm><routeType>2</routeType></itemList>",
        )]);
        let mut c = client(&base, MAIN, BACK);
        let Reply::Items(items) = c.fetch(Endpoint::Srch, &[("strSrch", "마포 09")]) else {
            panic!("검색 결과");
        };
        let rows: Vec<[&str; 3]> = items
            .iter()
            .map(|it| ["busRouteId", "busRouteNm", "routeType"].map(|k| it[k].as_str()))
            .collect();
        assert_eq!(
            rows,
            [["100100100", "650", "3"], ["113900001", "마포09", "2"]]
        );
        let path = seen.lock().unwrap()[0].clone();
        let query = path
            .split("strSrch=")
            .nth(1)
            .unwrap_or_default()
            .split('&')
            .next()
            .unwrap_or_default();
        assert_eq!(percent_decode(query), "마포 09", "{path}");
        assert_eq!(c.stats_today, [0, 0, 0, 0, 1]);
    }

    #[test]
    fn api_results_never_carry_the_key() {
        // 연결 거부(서버 없음)·타임아웃 모두 결과에 키·URL이 없다
        let closed = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}/api/rest", closed.local_addr().unwrap());
        drop(closed);
        let mut c = client(&base, MAIN, BACK);
        let reply = format!("{:?}", c.fetch(Endpoint::Rinf, &[("busRouteId", "1")]));
        assert_eq!(reply, "Failed { warn_limit: false }");
    }

    #[test]
    fn api_parse_reads_items_like_findtext() {
        let doc = parse("<r><msgHeader><headerCd>0</headerCd><headerMsg>a &amp; b</headerMsg></msgHeader><msgBody><itemList><stationNm>LG&amp;GS &#50640;</stationNm><arsId/><seq> 3 </seq></itemList><itemList><seq>4</seq></itemList></msgBody></r>").unwrap();
        assert_eq!(
            (doc.header_cd.as_str(), doc.header_msg.as_str()),
            ("0", "a & b")
        );
        assert_eq!(doc.items.len(), 2);
        assert_eq!(doc.items[0]["stationNm"], "LG&GS 에");
        assert_eq!(doc.items[0]["arsId"], "");
        assert_eq!(doc.items[0]["seq"], " 3 ");
        assert!(parse("<r><a></r>").is_none());
        assert!(parse("<r>").is_none());
        assert!(parse("plain").is_none());
    }

    #[test]
    fn api_check_key_like_original() {
        let (base, seen) = serve(vec![
            header("0", "정상적으로 처리되었습니다."),
            header("4", "결과가 없습니다."),
            header("8", "요청 제한"),
            Answer::Http(200, "<OpenAPI_ServiceResponse><returnAuthMsg>SERVICE_KEY_IS_NOT_REGISTERED_ERROR</returnAuthMsg></OpenAPI_ServiceResponse>".into()),
            Answer::Http(500, "SERVICE KEY IS NOT REGISTERED ERROR.".into()),
            Answer::Http(200, "<r><headerCd>22</headerCd><headerMsg>LIMITED NUMBER OF SERVICE REQUESTS EXCEEDS ERROR.</headerMsg></r>".into()),
            Answer::Http(200, "plain".into()),
            Answer::Http(401, r#"{"error":"Unauthorized","message":"유효하지 않은 서비스키입니다: 등록되지 않은 서비스키","status":401}"#.into()),
            Answer::Hang,
        ]);
        let mut c = client(&base, "", "");
        let got: Vec<KeyCheck> = (0..9).map(|_| c.check_key(MAIN)).collect();
        assert_eq!(
            got,
            [
                KeyCheck::Valid,
                KeyCheck::Valid,
                KeyCheck::Code("8".into()),
                // 원본 문구는 띄어 쓴 "NOT REGISTERED"라 밑줄 형식은 headerCd 없는 오류코드가 된다
                KeyCheck::Code(String::new()),
                KeyCheck::Rejected,
                KeyCheck::Limit,
                KeyCheck::Error,
                KeyCheck::Rejected,
                KeyCheck::Error,
            ]
        );
        // 응답을 받은 8번만 센다
        assert_eq!(c.stats_today, [0, 0, 0, 0, 8]);
        let first = seen.lock().unwrap()[0].clone();
        assert!(
            first.starts_with("/api/rest/busRouteInfo/getBusRouteList?ServiceKey="),
            "{first}"
        );
        assert!(first.ends_with("&strSrch=143"), "{first}");
        // 원본 _test_key는 키를 풀지 않는다
        assert_eq!(sent_keys(&seen)[0], MAIN);
    }

    #[test]
    fn api_percent_decode_like_unquote() {
        assert_eq!(percent_decode("A%2Bb%2f%3D"), "A+b/=");
        assert_eq!(percent_decode("100%"), "100%");
        assert_eq!(percent_decode("%zz+"), "%zz+");
    }
}
