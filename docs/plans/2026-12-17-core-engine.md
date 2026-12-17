# 계획 1 — 기반과 핵심 엔진 (화면 없음)
Status: done | Started: 2026-12-17 | Done: 2026-12-17 | Source: PRD F2, F3, F6(API 부분), F1(ini 부분), §1 성공 기준 (D002~D008, D010, D012, D014, D016)

목표: 파이썬 마지막판 v1.24를 내고 속도 기준을 잰다. DBR Rust 코드를 복사해 `busr-core`·`busr` 작업 공간을 만들고, 화면 없는 `busr-core`가 (1) 같은 입력에서 파이썬 v1.24와 같은 기록(DBR D094 예외 말고)을, (2) 같은 기록에서 서울버스운행분석기 v1.0과 셀 단위로 같은 노선 분석 탭을, (3) 다중 노선 파일 이름(D012)과 ini 노선 저장(D014)을 만든다는 것을 자동 테스트로 보인다.

시작: 2026-12-17 PRD 승인·정할 것 확정(D016). DBR 복사 기준 c8dda78. 그 뒤 DBR 커밋을 따라가면 아래 `따라간 DBR 커밋`에 적는다.

구조:
- `Seoul_Bus_Drive_Recorder_v1_23.py` → v1.24 (갱신 주기 저장만, D007)
- `Cargo.toml`·`rust-toolchain.toml`·`clippy.toml`·`.metarche/hooks/` — DBR 것 복사
- `crates/busr-core/src/` — DBR `dbr-core` 복사 후 차이만: `day.rs`(파일 이름 D012), `config.rs`(ini [routes]·[favorites], route_rules 없음), `analyze.rs`·`xlsx.rs`(서울 v1.0 규칙), `judge.rs`(노선을 운수사 대신 노선 ID 목록으로), `record.rs`·`api.rs`·`session.rs`(거의 그대로)
- `crates/busr/src/` — DBR `dbr` 복사, 이름만 바꿔 빌드되게(화면 변경은 계획 2)
- `crates/busr-core/tests/fixtures/` — busr 기준 파일. `tools/` — DBR 도구를 busr용으로 고친 것
- `docs/SECURITY_POLICY.md`·`docs/REFERENCE.md` — DBR 것을 바탕으로

전체 제약: 원본 동작은 【번호】 그대로, 정한 예외(D005·D006·D012·D014)만 다르게. DBR(`../Daejin`)은 읽기만. 인증키는 로그·오류·테스트 출력·기준 파일에 안 나온다. 의존성은 DBR과 같은 판(Cargo.lock 복사, 새로 더하지 않음). 커밋은 작업당 1개, main.
테스트 경계: `busr-core` 공개 함수 — 분석(실시간 파일 → `_완료` 탭), `Judge::step`, `Recorder::save/rollover`, `Config::load/save`, 파일 이름 함수. 기준 값은 파이썬 v1.24·서울 v1.0이 만든 파일에서 온다(코드에서 계산하지 않는다).

## 정한 것 (D016)
1. DBR 복사 기준: c8dda78 (코드 마지막 커밋, 문서 67b4f88)
2. 화면 크레이트도 작업 4에서 복사, 이름만 바꿔 빌드만 되게
3. 판정 녹화: 간선 650·광역 9401·지선 하나, 운행 시간대 2시간, 사용자 키
4. 분석 기준: `../Data/임시`에서 650 평일·토·일 3일 + 9401 1일, 같은 날 650·9401을 합친 다중 노선 1개. 차량번호가 있으므로 커밋 전에 보여 드림

## 따라간 DBR 커밋
- (없음)

## 작업
- [x] 1. 파이썬 v1.24: 갱신 주기를 ini [options] refresh_interval에 저장·복원(없거나 10 미만·숫자 아님이면 25), APP_VERSION "1.24" — `Seoul_Bus_Drive_Recorder_v1_23.py > _ask_interval【6-46】, _load_config【6-17】, _save_config【6-18】` (D007)
  - 확인: `file` → CRLF 유지, diff는 해당 함수만 | 기기: 주기 40으로 바꾸고 재실행 → 40초, ini 값 abc·5 → 25초
  - 기기 확인 뒤 exe 빌드(먼저 물음)와 `v1.24` 태그
  - 결과: 2026-12-17 통과 — 기기 확인 4항목(.venv에서 .py 실행). `Python_Build.spec` 버전 1_24·소스 파일 이름 v1_23 지정(DBR ccf0afd와 같게), PyInstaller 6.22.3으로 `dist/Seoul_Bus_Drive_Recorder_v1_24.exe`(79MB) 빌드, 실행하면 창 제목 v1.24. `v1.24` 태그 — CRLF 유지, diff는 APP_VERSION·【6-17】【6-18】【6-46】만(+15 −3). 파일 이름은 DBR처럼 그대로(`_v1_23.py`). 자체 시험(.venv, 설정 함수만 떼어 임시 ini): 40 저장·복원, abc·5·빈값·[options] 없음→25, 즐겨찾기 저장·읽기와 서로 지우지 않음
- [x] 2. 파이썬판 속도 기준 측정 — DBR `tools/measure_window.py`·`measure_python.md`를 busr용으로 복사, PRD §1 숫자 확정 (OPEN Q012) (after: 1)
  - 확인: 기기: v1.24 exe 5회 실행해 창 표시 중앙값, 기록 중 2분 절차의 100ms 이상 멈춤 횟수 → PRD §1에 기록
  - 결과: 2026-12-17 통과 — `tools/measure_python.md` 결과 표: 창 표시 6675·8137·5979·5858·5797ms(중앙값 5979, 30초 관찰 멈춤 0회, 준비 조건은 안 지킴), 2분 절차(650 검색·기록 시작·창 크기·메뉴) 멈춤 0회. PRD §1 숫자는 DBR D054와 같게(D017). 부팅 뒤 첫 실행은 미측정
- [x] 3. 보안 정책·참고 문서 — `docs/SECURITY_POLICY.md`(DBR 것에서 이름·ini·파일 이름·다중 창 바꿈), `docs/REFERENCE.md`(R§1 구조, R§2 외부 사양, R§6 원본과 다른 점) (D008, D010)
  - 확인: 사용자 승인(PRD와 같은 절차)
  - 결과: 2026-12-17 두 문서 작성, 사용자 승인. 사고 대응 연락은 이름 대신 저장소 관리자(metapbl)로
- [x] 4. Rust 뼈대: DBR 작업 공간을 복사해 `busr-core`·`busr`로 이름 바꿈, Daejin 기준 파일이 필요한 테스트는 빼 두고(작업 6·9·10에서 busr 기준으로 되살림) 나머지는 그대로 (D002, 정할 것 1·2)
  - 확인: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --config 'build.warnings="deny"'`, `cargo test --workspace` 종료 코드 0 | 틀린 코드를 심으면 finish 훅이 오류(시험 뒤 되돌림) | 코드에 "대진"·`DJ_` 문자열이 남은 곳 목록을 만들어 작업별로 배정
  - 결과: 2026-12-17 통과 — DBR c8dda78을 `git archive`로 받아 `Cargo.toml`·`Cargo.lock`·`rust-toolchain.toml`·`clippy.toml`·`crates/`·`.metarche/`·`.claude/settings.json`(거부 규칙을 `Seoul_Bus_Config.ini`로)·`assets/` PNG 6개(bus·bus_32/64·bus_low_32/64·kogl)를 복사. 크레이트 `busr-core`·`busr`, `dbr_core`→`busr_core`. Cargo.lock은 이름만 바뀌고 판 그대로(`--locked` 통과). 대진 녹화(`fixtures/judge`)는 복사하지 않음, config·live 기준 파일은 합성 데이터라 복사. `.gitignore`에 `/target/`·`.metarche/.unchecked`, `.gitattributes`에 config 기준 파일 `-text`. 대진 기준 파일 시험 5개 `#[ignore]`(analyze 4개 → 작업 6·7, judge `replay_matches_python` → 작업 8·9), dialogs 원본 문구 시험은 busr 원본을 읽게 바꿔 그대로 통과. test 116개 통과·5개 무시, clippy 통과, fmt는 이름 바꿈으로 import 순서만 고침(fmt가 LF로 쓴 7개 파일을 CRLF로 되돌림, DBR T8). finish 훅: 쓰지 않는 함수를 심자 "end-of-turn check failed", 되돌리자 exit 0
  - 남은 대진 문자열 배정: `day.rs` 접두사·시험 → 작업 5 / `config.rs`·`tests/config.rs` → 작업 5 / `analyze.rs`·`tests/analyze.rs` → 작업 7 / `judge.rs > CORP_NAME`(운수사 필터)·`tests/judge.rs` → 작업 9 / `xlsx.rs` 출처 시트 "대진여객 선택 노선"·`tests/record.rs`·`tests/session.rs` → 작업 10 / `busr` 크레이트(프로그램 이름·창 제목, `DJ_Bus_Config.ini`·`DJ_Bus_Window.ron`, keyring `SERVICE`, "대진여객 노선이 없습니다", 로그 시험) → 계획 2. 그때까지 `busr` 실행 파일은 DBR과 같은 keyring 항목·ini 이름을 쓰므로 실행하지 않는다(D008)
- [x] 5. 파일 이름·ini — `day.rs`: `운행기록_{유형}_{번호}[_외n]_YYYYMMDD_HHMMSS`, `_완료(_n)`, 임시 이름(D012). `config.rs`: [routes](고른 노선 ID·순서, D014)·[favorites](v1.23 JSON 그대로 읽고 씀)·[options], [keys]는 안 건드림, route_rules 없음 (F1, F3) (after: 4)
  - 확인: `cargo test -p busr-core day config` — 노선 1개면 v1.23 이름과 같음, 3개면 `_외2`, 02:59→전날·03:00→그날, `_완료`가 있으면 `_완료_1` | v1.23이 쓴 ini(즐겨찾기 있음, 키 값은 가짜)를 읽고 다시 써도 [favorites]·[keys]가 그대로 (기준 파일은 `tools/make_config_golden.py`를 busr용으로)
  - 결과: 2026-12-17 통과 — `day.rs > file_tag`(첫 노선 `{유형}_{번호}`, 여럿이면 `_외n`, 없으면 "노선"), `live_name(tag, now)`·`done_path(dir, tag, day)`, 접두사 `운행기록_`. 노선 종류 이름은 `judge::type_label`로 옮기고 지도(`map.rs`)는 그것을 다시 씀. `Recorder::new(dir, tag, …)`, 세션이 기록 시작 때 `judge.routes()` 순서로 태그를 만든다. `config.rs`: `[route_rules]`·기본 6개 노선 규칙 삭제, [keys]·[favorites]는 모르는 섹션으로 그대로 남김(즐겨찾기 JSON 읽기는 계획 2 노선 검색 창과 함께, `serde_json`을 일반 의존성으로 올릴지 그때 묻기). 화면의 운행 횟수 설정은 ini 없이 실행 동안만(`App.rules`, 계획 2에서 메뉴와 함께 지움). `tools/make_config_golden.py`(v1.24 `_load_config`·`_save_config`·`_save_favorites`)로 기준 9개를 두 번 만들어 같음. `cargo test -p busr-core day config`: 갱신 주기가 파이썬과 같음(10개 경우), [routes]·theme, 파이썬이 쓴 줄([keys]·[favorites]·갱신 주기·모르는 섹션)이 Rust 저장 파일에도 그대로, 새 파일에 [keys]·route_rules 없음, 형식 오류 파일 안 덮어씀. `_외n` 계산·갱신 주기 저장을 일부러 틀리면 실패함을 확인. 기록 시험의 기대 파일 이름을 `운행기록_간선_650_…`으로. 전체 117개 통과·5개 무시, clippy·fmt 통과(fmt가 LF로 쓴 3개 CRLF로 되돌림)
- [x] 6. 분석 기준 파일 — 정할 것 4의 `_완료`를 fixtures로 복사하고 서울버스운행분석기 v1.0으로 결과를 만든다 — `tools/make_analysis_golden.py` (D004) (after: 4)
  - 확인: 스크립트를 두 번 돌려 결과의 셀 값·수식·서식이 같다 | 커밋 전 고른 날짜를 사용자에게 보임
  - 결과: 2026-12-17 통과 — `tools/make_analysis_golden.py`(DBR 것을 서울 v1.0용으로, 오류 메시지 창 대신 멈춤). 고른 날: 650 2026-11-25(수, 236행·24대)·12-05(토)·11-29(일, 176행·17대), 9401 2026-09-24(목, 31대 중 출발·도착 짝이 안 맞는 7대를 뺀 24대). 짝이 안 맞는 차량은 Rust판이 누락 행을 넣어(DBR D093) v1.0과 칸이 어긋나므로 기준에서 뺀다(650은 처음 고른 11-28에 1곳 있어 짝이 다 맞는 12-05로 바꿈, 9401은 녹화한 모든 날에 있음). 다중 노선 `운행기록_간선_650_외1_20261125_완료.xlsx`: 같은 날 두 노선 기록이 없어(650은 09-30부터, 9401은 09-27까지) 650 11-25 데이터 탭에 9401 09-24(뺀 뒤) 행을 이어 붙이고 데이터 탭 열 폭은 파이썬판 `_axs`로 다시 정함 → 탭 650·9401. 노선 탭 셀·조건부 서식은 노선별 결과와 같고 C·D 열 폭만 첫 파일 것(v1.0이 첫 데이터 탭 폭을 씀). 두 번 만들어 10개 파일 모두 같음. fixtures `*.xlsx`는 `.gitignore`의 `*운행기록_*.xlsx`로 커밋되지 않음(차량번호, DBR과 같음) — 이 PC에서만 시험 가능
- [x] 7. 분석 — `analyze.rs`·`xlsx.rs`: 서울 v1.0 규칙(F 운행/휴식·G 시간(분), `(n회)`, 차량별 굵은 테두리, 노선 탭 순서, B=18·G=13, H열·불법 판정·교대 없음). D006으로 들어오는 누락 행은 G `확인 불가`까지. `_완료` 한 파일(출처·전체데이터·누락 관찰·노선 탭) (F3, D004, D006) (after: 5, 6)
  - 확인: `cargo test -p busr-core analyze` — 기준 4일치·다중 노선 1개의 노선 탭이 v1.0 결과와 셀 값·수식·서식·열 폭·조건부 서식이 같다(누락 없는 날) | 누락 행 시험(관찰 있음·없음) | 정렬·테두리·열 폭을 일부러 틀리면 실패
  - 결과: 2026-12-17 통과 — `analyze(records, observed)`: 운행 횟수·교대·불법 판정·차량 빼기 없음, 누락 행 넣기(DBR D093)와 첫 운행순 정렬·노선 탭 순서만. 칸은 A~G(F `IF(G="운행 끝", …)`, G `IF(E다음<>E, "운행 끝", INT(…))`, 누락 행이 끼면 `"확인 불가"`). `xlsx.rs`: 교대 가는 테두리·H열·불법 조건부 서식 삭제, 조건부 서식은 F2:G `$G2="운행 끝"` 흰색, 폭 B 18·G 13(C는 정류소 순번 때문에 42 이상, DBR D093). `RouteRules` 삭제 → `Recorder::rollover(now)`, `Settings.rules`·`Command::SetRules` 삭제, `Done.analysis`·`Update::Completed.analysis`는 `Result<(), AnalyzeError>`, 로그 "[분석] 노선 분석 탭 추가", 빈 기록 오류 문구는 v1.0과 같게. 화면의 [운행 횟수 · 교대 설정] 메뉴·창·검사 함수·시험도 이때 지움(분석이 규칙을 안 받아 남길 이유가 없음, 계획 2에서 하려던 것). 시험: 기준 5개 파일의 노선 탭 셀 값·수식, 서식·열 폭(C 빼고)·조건부 서식이 같음, 모든 기록 행이 노선 탭에 있음, 누락 행 3개(관찰 없음·있음·출발 누락). 대진 실제 누락 기록 시험(`missing_rows_in_real_days_keep_cars`)은 기준 파일이 없어 지움. 정렬(첫 운행 대신 차량번호)·테두리 굵기·G 폭·조건부 서식 수식을 일부러 틀리면 실패함을 확인. 전체 120개 통과·1개 무시(judge 재생 → 작업 8·9), clippy·fmt 통과
- [x] 8. 판정 기준 데이터 — DBR `tools/capture_api.py`·`replay_python_judge.py`를 busr용으로(노선을 노선 ID 목록으로 받음, 원본 판정 메서드는 v1.24 것을 빌림, 키는 getpass·저장 안 함) (F2, 정할 것 3) (after: 1)
  - 확인: 기기: 사용자 키로 운행 시간대 2시간 기록 → 파일에 키 없음(`grep`) | 재생 두 번 같음
  - 결과: 2026-12-17 통과(1시간으로 줄임) — `tools/capture_api.py`·`replay_python_judge.py`: 노선은 이름으로 받아(`--routes`) 노선 검색(SRCH)에서 이름이 똑같은 노선을 찾고 v1.24 `_load_route_from_search`【6-21】로 모두 `routes`에 넣음(원본은 한 노선, D005). 판정은 v1.24 `fetch_api`【6-23】·`_fetch_first_time`【6-24】·`_process_routes`【6-38】·`_record`【6-39】를 그대로 빌림. 키는 클립보드로 받고 보조 키는 없어도 됨. 찾지 못한 노선이 있으면 파일을 지우고 끝냄. 키 없이 DBR 녹화 응답을 가짜 서버로 써서 녹화→재생 129행 같음·키 없음·`KEY_REDACTED` 가림을 먼저 확인. 사용자 녹화 `capture_20261217_135752`: 650·9401·6630, 25초, 13:57~14:55(갱신 138번, 키 1개), 기록 41행(650 시작 7·종료 5, 9401 13·10, 6630 3·3). 같은 차의 시작→종료가 이어진 사례는 없음(한 바퀴가 1시간보다 김) — 판정은 행 단위로 맞추므로 충분하다고 보고 사용자가 1시간으로 진행. 파일에 `ServiceKey` 없음, 재생 두 번 결과 같음. 녹화·기대 기록은 `.gitignore`의 `capture_*`로 커밋하지 않음(실제 차량번호, 작동에 불필요) — 재생 시험은 이 PC에서만 가능
- [x] 9. 판정 — `judge.rs`: 노선 목록을 운수사 검색 대신 ini/선택한 노선 ID로, 판정 규칙은 DBR 그대로(D006) (F2) (after: 5, 8)
  - 확인: `cargo test -p busr-core judge` — 녹화 재생 결과가 파이썬 기대 기록과 같다(예외: 순번이 붙은 출발 행, 켤 때 2~4번째에 있던 버스의 출발, `· n번째` 글자, DBR D094) | DBR의 만든 응답 시험(중복·dataTm 없음·깨진 XML·POS 정지·누락 관찰)이 그대로 통과
  - 결과: 2026-12-17 통과 — `Judge::init_routes(selected)`: 노선 검색 10번(운수사 대진여객 거르기)을 빼고 고른 노선 ID를 고른 순서 그대로 불러옴(D014). `route_list` = 고른 노선, `route_types` = 노선 정보(RINF)의 종류. `CORP_NAME`·`route_sort_key`와 이벤트 `RoutesFound`·`RouteListFailed`·`RoutesGone` 삭제(일어날 수 없음), 운수사 기본값 "서울시내버스"(v1.24). 판정 규칙은 그대로. 화면: 로그 줄 3개 삭제, "노선 불러오는 중..."(계획 2에서 다시 봄). 재생 시험 `replay_matches_python`을 busr 녹화로 되살림: 기록 도구의 노선 이름 검색(SRCH) 호출만 빼면 호출 순서·인자가 v1.24와 같고, 기록 40행이 파이썬 41행과 같음(예외 1행: 켤 때 9401 주공4단지(2번째 이후)에 있던 버스의 출발, D094). 만든 응답 시험은 검색 없이 준비하도록 고쳐 그대로 통과, 세션 시험은 "저장된 노선 ID·순서 그대로, 노선 검색 0번"으로 바꿈. 노선 불러오는 순서를 뒤집거나 기록 시각에 `dataTm` 대신 지금 시각을 쓰면 재생 시험이 실패함을 확인. 전체 123개 통과·0개 무시, clippy·fmt 통과
  - 원본과 다른 점: RINF에 `routeType`이 없으면 v1.24는 검색 결과의 종류를, Rust판은 "3"을 쓴다(ini에는 노선 ID·이름만 있음)
- [x] 10. 실시간 저장·완료 전환 — `record.rs`: 다중 노선 파일 이름, 노선 여럿이 한 파일, 여러 프로세스가 같은 폴더에서 저장·전환해도 서로 덮어쓰지 않음 (F3, D005, D012) (after: 5, 7)
  - 확인: `cargo test -p busr-core record` — 실시간 파일이 v1.24가 같은 기록으로 만든 파일과 시트·열 폭·값이 같다(노선 1개, `tools/make_live_golden.py`) | 두 Recorder가 같은 폴더·같은 시각에 시작·전환해도 파일이 둘로 남음 | 엑셀 잠금 건너뜀·재시도, 기존 `_완료` 안 덮어씀
  - 결과: 2026-12-17 통과 — `tools/make_live_golden.py`(v1.24 `_core_excel_save`·`_rotate_live_file`·`_write_source_sheet`·`_axs`·`_route_file_tag`, 시계 고정)로 `fixtures/live/` 3개를 다시 만듦. 기록은 650·9401 두 노선 4행(차량번호는 지어낸 것, 커밋함). 실시간 파일·완료 원자료 탭·빈 새 실시간 파일이 파이썬판과 시트·값·열 폭·머리글 서식이 같음. 출처 시트를 v1.24와 같게: "수집 대상" 줄 삭제(`Source.routes` 삭제), 소스 코드 링크 BusR. 여러 창(D005): 같은 노선·같은 초에 시작하면 실시간 파일 이름이 같아 뒤 창이 앞 창 파일을 덮어쓰고, 같은 날 전환하면 둘 다 같은 `_완료` 이름으로 바꿔(Windows rename은 덮어씀) 하나가 사라지는 문제가 있었음 → `day::claim`이 `create_new`로 이름을 빈 파일로 먼저 차지(있으면 `_1`, `_2` …). 실시간 파일은 첫 저장 때, `_완료`는 전환 때 차지하고, 못 쓰면 차지한 빈 `_완료`를 지움. 차지하지 않은 실시간 파일(첫 저장 전)은 전환 때 옮기지 않음(같은 이름의 다른 창 파일일 수 있음). `day.rs`는 `live_stem`·`done_stem`·`claim`으로. 시험: 두 Recorder가 같은 폴더·같은 초·같은 태그로 시작·전환 → 실시간 2개·`_완료` 2개가 각자 내용으로 남음, 첫 저장 전 창의 전환이 다른 창 실시간 파일을 건드리지 않음, 8개 스레드가 같은 이름을 동시에 차지 → 8개 다른 이름, 기존 파일 안 덮어씀. `create_new`를 `create`로 바꾸거나 "차지한 것만 옮김" 조건을 빼면 실패함을 확인. 저장 관련 주석의 원본 번호를 busr 것으로(【6-40】~【6-45】). 전체 123개 통과·1개 무시, clippy·fmt 통과
- [x] 11. API — `api.rs`: DBR 그대로, 노선 검색(SRCH)을 번호 문자열로 부르는 시험 추가(F1 검색 창용) (F6 API 부분) (after: 4)
  - 확인: `cargo test -p busr-core api` — 가짜 서버로 키 전환·한도 초과·결과에 키 없음, 검색 응답에서 노선 ID·이름·종류를 읽음
  - 결과: 2026-12-17 통과 — `api.rs > api_route_search_by_number`: "마포 09"를 percent-encoding해 `strSrch`로 보내고 SRCH 응답 2건에서 `busRouteId`·`busRouteNm`·`routeType`을 읽음, 호출 현황 SRCH 1. 코드 변경 없음(DBR 그대로). 기존 키 전환·한도·키 없음 시험 그대로 통과. 전체 118개 통과·5개 무시, clippy·fmt 통과
- [x] 12. 수용 — 이 계획의 F2·F3·F6(API) 수용 기준 전체, "같은 입력이면 기록·분석 탭이 같다"
  - 확인: `cargo test --workspace` 통과(120초 이내), clippy 통과 | 명세 검토: 맥락 없는 서브에이전트에게 이 파일·PRD F1~F3·F6·`git diff {시작 커밋}..`을 주고 빠진 것·더한 것·잘못된 것을 받음
  - 결과: 2026-12-17 통과(작업 2 빼고) — `cargo test --workspace` 125개 통과·0개 무시(11초), clippy `-D warnings`·fmt 통과. 분석·판정 재생 시험은 커밋하지 않은 기준 파일(실제 차량번호)을 써서 이 PC에서만 통과한다. 명세 검토(b156cb5..85d0d58): 높음 없음, 판단 "받아들임". 고친 것: ① 노선 3개를 고른 세션이 `운행기록_간선_650_외2_…` 한 파일에 세 노선을 쓰고 `_완료`에 노선 탭 3개를 만드는 시험(`three_routes_record_into_one_file_with_a_tab_each`, 태그에 넘기는 노선 순서를 뒤집으면 실패 확인) ② 첫 저장이 실패하면 차지한 빈 실시간 파일이 남던 것 — 재현 시험 뒤 지우게 고침 ③ 남은 대진 문자열(`lib.rs` 첫 줄, 시험 임시 폴더 `dbr_session_`, "v2.4 머리글") ④ 원본과 다른 점 3가지를 REFERENCE R§6에 ⑤ `busr-core` 주석의 원본 【번호】를 busr v1.24 목차 번호로(busr 원본에 없는 동작은 `DBR 원본 【…】`), DBR 결정 번호(D017 이상과 DBR D014)에 `DBR` 접두사. 화면 크레이트 `busr`의 번호는 계획 2에서. 그대로 둔 것: 즐겨찾기 읽기는 계획 2, 작업 여러 개를 묶은 커밋 3개(지난 일)

## 이후 계획 (이번 계획 밖)
- 계획 2 — 화면: 노선 검색 창(다중 선택·즐겨찾기), 노선 목록 패널(D013), 지도·기록 표·로그, 인증키 keyring(D008), 기록 조작·예약·갱신 주기, 도움말(한도 안내 D015), 테마·화면 개선, 여러 창 창 위치(D009). F7에서 원본에 없는 자동 시작·출처 시트 끄기 메뉴는 DBR 코드에서 뺀다(`Config.autostart`·`source_sheet` 포함, 운행 횟수 메뉴는 작업 7에서 지움). 즐겨찾기 JSON 읽기·쓰기
- 계획 3 — 교체: DBR 계획 3과 함께(배포 zip, macOS, README, 나란히 하루 비교, v2.0). BRWatch exe 이름은 따로

## 자체 검토
- 빠진 PRD 기능: 이번 계획은 F2·F3·F6(API)와 F1의 ini 부분만. 나머지는 계획 2·3
- 테스트로 못 바꾼 수용 기준: "같은 응답 → 같은 기록"은 작업 8의 사용자 키 녹화에 기댄다. 다중 노선 분석 기준은 실제 다중 노선 기록이 없어 두 노선 기록을 합친 파일로 대신한다(v1.0은 노선별로 나눠 같은 결과를 내야 함)
- 순서: 1→2, 1→8, 4→(5,6,11), (5,6)→7, (5,8)→9, (5,7)→10, 모두→12. 3은 아무 때나(4 전에 권장)
- 원본을 고치는 작업은 1뿐(동작 추가). Rust 쪽은 작업 6·8의 기준 파일이 원본 동작을 고정한다
