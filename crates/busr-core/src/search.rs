//! 노선 검색 (원본 【6-20】, D024): 검색어 칸 하나로 노선번호와 버스회사·노선 이름을 찾는다.

use serde_json::{Map, Value};

use crate::analyze::route_sort_key;
use crate::api::{Client, Endpoint, Item, Reply};
use crate::corp::Corps;
use crate::judge::type_label;

/// 검색 결과 한 줄: 원본과 같은 10칸(`route_id`·`name`·`type`·`route_type_raw`·`st`·`ed`·`first`·`last`·`term`·`length`).
/// 즐겨찾기([`crate::config::Config::favorites`])에 그대로 들어간다
pub type RouteRow = Map<String, Value>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchError {
    /// 인증키가 없어 부르지 않았다 (원본 "인증키를 먼저 입력하세요.")
    NoKey,
    /// 응답을 받지 못했다. 원본은 결과 없음과 구별하지 않는다. `warn_limit`: [`Reply::Failed`]와 같음
    Failed { warn_limit: bool },
}

/// 전체 노선: API가 알려 준 회사와 결과 줄, 노선 번호 순
pub type AllRoutes = Vec<(String, RouteRow)>;

/// 검색어에 숫자가 있으면 노선번호 검색("마포09"도), 없으면 회사·노선 이름 검색.
#[must_use]
pub fn is_number(query: &str) -> bool {
    query.contains(|c: char| c.is_ascii_digit())
}

fn row(it: &Item) -> RouteRow {
    let text = |k: &str| it.get(k).map_or("", |s| s.trim());
    let code = text("routeType");
    [
        ("route_id", text("busRouteId")),
        ("name", text("busRouteNm")),
        ("type", type_label(code)),
        ("route_type_raw", code),
        ("st", text("stStationNm")),
        ("ed", text("edStationNm")),
        ("first", text("firstBusTm")),
        ("last", text("lastBusTm")),
        ("term", text("term")),
        ("length", text("length")),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v.into()))
    .collect()
}

/// 결과 줄의 칸 글자. 없으면 빈 글자
#[must_use]
pub fn field<'a>(row: &'a RouteRow, key: &str) -> &'a str {
    row.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// 노선번호 검색: API 1번, 결과는 API가 준 순서 (원본 `_search_run`).
///
/// # Errors
/// 인증키가 없거나 응답을 받지 못하면.
pub fn by_number(api: &mut Client, query: &str) -> Result<Vec<RouteRow>, SearchError> {
    if !api.has_key() {
        return Err(SearchError::NoKey);
    }
    match api.fetch(Endpoint::Srch, &[("strSrch", query)]) {
        Reply::Items(items) => Ok(items.iter().map(row).collect()),
        Reply::NoData => Ok(Vec::new()),
        Reply::Failed { warn_limit } => Err(SearchError::Failed { warn_limit }),
    }
}

/// 전체 노선: 번호 0~9를 동시에 검색해 모은다 (DBR 【6-19】와 같은 방법). 하나라도 실패하면 빠진 노선이 생겨 실패로 본다.
///
/// # Errors
/// 인증키가 없거나 응답을 하나라도 받지 못하면.
pub fn all_routes(api: &mut Client) -> Result<AllRoutes, SearchError> {
    if !api.has_key() {
        return Err(SearchError::NoKey);
    }
    let digits: Vec<String> = ('0'..='9').map(String::from).collect();
    let queries: Vec<_> = digits
        .iter()
        .map(|q| vec![("strSrch", q.as_str())])
        .collect();
    let replies = api.fetch_all(Endpoint::Srch, &queries);
    let (mut failed, mut warn) = (false, false);
    let mut all = AllRoutes::new();
    let mut seen = std::collections::HashSet::new();
    for reply in replies {
        match reply {
            Reply::Items(items) => {
                for it in &items {
                    let row = row(it);
                    if seen.insert(field(&row, "route_id").to_owned()) {
                        let corp = it.get("corpNm").map_or("", |s| s.trim());
                        all.push((corp.to_owned(), row));
                    }
                }
            }
            Reply::NoData => {}
            Reply::Failed { warn_limit } => {
                failed = true;
                warn |= warn_limit;
            }
        }
    }
    if failed {
        return Err(SearchError::Failed { warn_limit: warn });
    }
    all.sort_by_cached_key(|(_, r)| route_sort_key(field(r, "name")));
    Ok(all)
}

/// 회사 이름(API와 회사 표 어느 쪽이든)이나 노선 이름에 검색어가 든 노선. 영문 대소문자는 가리지 않는다.
#[must_use]
pub fn by_name(all: &AllRoutes, corps: &Corps, query: &str) -> Vec<RouteRow> {
    let query = query.to_uppercase();
    let has = |s: &str| s.to_uppercase().contains(&query);
    all.iter()
        .filter(|(corp, row)| {
            let name = field(row, "name");
            has(corp) || has(name) || corps.get(name).is_some_and(|c| c.iter().any(|c| has(c)))
        })
        .map(|(_, row)| row.clone())
        .collect()
}
