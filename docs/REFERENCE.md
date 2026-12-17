# REFERENCE — busr
<!-- 필요할 때 검색한다. 절은 R§n, 코드는 파일 > 함수로 가리킨다. DBR 것은 ../Daejin/docs/REFERENCE.md. -->

## R§1 구조
- 흐름: 화면 스레드(egui) ↔ 채널 ↔ 작업 스레드(API 조회·판정·저장·분석). 화면 스레드는 그리기와 입력만 한다 (DBR D024·D025)
- `crates/busr-core` — 판정, 영업일, 파일 이름, 엑셀 쓰기·읽기, 분석(서울 v1.0 규칙). DBR `dbr-core` c8dda78을 복사해 시작 (D002, D016)
- `crates/busr` — egui 화면, 메뉴, 지도, 대화상자, keyring, 절전 방지. DBR `dbr` c8dda78 복사
- 원본 대응: 파이썬 주석의 【번호】. busr과 DBR은 【4】【5】가 같고 【6】 번호가 다르다(예: 판정 busr 【6-38】 = DBR 【6-34】, 저장 【6-39】~【6-44】 = DBR 【6-35】~【6-39】). DBR 코드 주석의 【번호】는 DBR 원본 번호다

## R§2 외부 사양과 제약
- 서울시 버스 API: DBR R§2와 같음(docs/의 활용가이드 docx·xlsx도 같은 파일). 원본 URL 상수는 【2-4】
  - POS1 getBusPosByRtid, POS2 getBusPosByRouteSt, SLST getStaionByRoute, RINF getRouteInfo, SRCH getBusRouteList(노선 번호 검색, F1 검색 창)
  - 하루 한도: 호출명당 1,000건(활용사례 등록 시 10,000건). 노선 수만큼 늘어난다 (D015)
- 분석 기준: `../서울버스운행분석기v1.0.py > format_route_sheet` — F 운행/휴식·G 시간(분), `@" (n회)"`, 차량 뭉치 첫 행 채움(A~E), 굵은 테두리, B=18·G=13, H열·불법 판정 없음. 원본 기록 프로그램 【5-A】 `DayFileAnalyzer`가 같은 로직
- 원본 노선 종류: `ROUTE_TYPE_LABEL` 1 공항·2 마을·3 간선·4 지선·5 순환·6 광역·7 인천·8 경기·9 폐지·0 공용 (【2-5】). 파일 이름 태그 `{유형}_{번호}`는 【6-32】 `_route_file_tag`. 색은 DBR D080~D082 값을 쓴다
- macOS 제약: DBR R§2와 같음

## R§3 설계 근거
<!-- 결정 본문은 docs/discovery/DECISIONS.md. 여기는 목록만. -->
- D002 — DBR 코드를 복사해 busr-core·busr로 따로 유지
- D004 — 분석 탭은 서울버스운행분석기 v1.0과 셀 단위로 같다
- D005 — 노선 검색에서 다중 선택, 기록 중 검색·추가 잠금, 여러 창 허용
- D006 — DBR 판정·하루 파일(DBR D092~D095)을 따른다
- D008 — keyring은 DBR과 다른 항목
- D012 — 한 실행 한 파일, 이름 `운행기록_{유형}_{번호}[_외n]_…`
- D013 — 고른 노선 목록 패널(DBR D085 재사용)
- D014 — 고른 노선 ini [routes] 저장
- D016 — DBR c8dda78까지 따라가 지금 시작, 뒤 DBR 커밋은 골라 따라감

## R§4 함정 기록
- DBR R§4(T1~T9)를 먼저 본다: CRLF(T1·T8), heredoc 백슬래시(T6), 측정 출력 파이프(T7), egui 메뉴(T9), 인증키 입력(T3·T4)
| ID | 증상 | 원인 | 처방 | 출처 |
|---|---|---|---|---|

## R§5 환경과 도구
- Windows 11, pwsh 7, Rust 1.100(rust-toolchain.toml), 파이썬 .venv(PySide6 6.12.1, PyInstaller 6.22.3)
- 파이썬판 빌드: `.venv\Scripts\python.exe -m PyInstaller --noconfirm Python_Build.spec` → `dist/Seoul_Bus_Drive_Recorder_v1_24.exe` (소스 파일 이름은 v1_23 그대로)

## R§6 원본과 다른 점
- DBR R§6의 "원본과 다른 점"을 그대로 물려받는다(D006·D010)
- busr만: 다중 노선(D005·D012~D014), keyring 항목(D008), 갱신 주기 저장(D007, 파이썬 v1.24부터 같음)
- busr만, 노선 준비: ini의 노선 ID로 바로 불러와 노선 검색을 하지 않는다. 노선 정보(RINF)에 `routeType`이 없으면 v1.24는 검색 결과의 종류를, Rust판은 "3"(간선)을 쓴다(ini에는 ID·이름만, 계획 1 작업 9)
- busr만, 파일 이름: 실시간·`_완료` 이름이 이미 있으면 `_1`, `_2`…를 붙인다(여러 창이 같은 노선을 같은 초에 시작해도 안 덮어씀, D005). v1.24는 실시간 이름을 그대로 쓰고 `_완료`만 번호를 붙인다. 첫 저장이 실패하면 차지한 빈 실시간 파일은 지운다. 이름을 차지한 직후 프로그램이 죽으면 0바이트 `_완료`가 남을 수 있다(다음 전환은 `_완료_1`)
- busr만, 노선 분석 탭: C열(정류소) 폭은 최소 42. 누락 행의 정류소 칸에 `· n번째`가 붙어 길어지기 때문(DBR D093). v1.0은 데이터 탭 폭을 그대로 쓴다
- busr만, 즐겨찾기 ini: [favorites] `data`가 깨졌으면 빈 목록으로 읽고, 즐겨찾기가 비어 있는 채 저장하면 원래 글자를 지우지 않는다(원본은 `[]`로 덮음). 바뀌지 않았으면 다시 쓰지 않는다. 다시 쓸 때 항목 안 칸 순서는 이름 순(serde_json, 파이썬은 순서와 상관없이 같은 목록으로 읽음). ini 형식이 틀리면 원본 `_load_favorites`는 예외로 멈추고 Rust판은 빈 목록
