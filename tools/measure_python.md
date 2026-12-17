# 파이썬판 속도 기준 측정 (계획 1 작업 2, OPEN Q012)

DBR `tools/measure_python.md`와 같은 방법. Rust판도 같은 방법으로 잰다. 측정 PC·네트워크·고른 노선을 같게 둔다.

## 준비
- PC를 켜고 5분 기다린 뒤 다른 프로그램은 닫는다. 기록 중이 아닌 상태로 시작한다.
- `dist\Seoul_Bus_Drive_Recorder_v1_24.exe`와 같은 폴더의 `Seoul_Bus_Config.ini`(인증키·즐겨찾기가 평소와 같은 것)를 쓴다.
- 파이썬판은 켤 때 노선을 불러오지 않는다(노선 검색 창에서 고름). 그래서 DBR의 "노선목록 준비"는 재지 않는다.

## 1. 창 표시 (5회)
매번 프로그램을 닫고 다시 실행한다. 창 제목 일부는 `v1.24`.

```powershell
.venv\Scripts\python.exe tools\measure_window.py "dist\Seoul_Bus_Drive_Recorder_v1_24.exe" "v1.24" 30
```

- 창 표시: 첫 줄의 `창 표시 … ms`
- 기록: 5회 값과 중앙값, 30초 관찰 중 마지막 줄 JSON의 `stalls_over_100ms`·`max_stall_ms`

## 2. 기록 중 멈춤 (1회, 2분)
프로그램을 모두 닫고 아래로 띄운다(이미 실행 중이면 먼저 뜬 창을 잴 수 있다). 120초 안에 다음을 한다:
1. [노선 검색]에서 650을 골라 노선을 불러온다.
2. 기록을 시작하고 첫 갱신(25초)이 지나기를 기다린다.
3. 남은 시간 동안 창 크기 바꾸기, 메뉴 열기를 번갈아 한다.

```powershell
.venv\Scripts\python.exe tools\measure_window.py "dist\Seoul_Bus_Drive_Recorder_v1_24.exe" "v1.24" 120
```

- 기록: 마지막 줄 JSON의 `stalls_over_100ms`(100ms 이상 멈춘 횟수), `max_stall_ms`, `stalls`
- 끝나면 기록을 중지하고 프로그램을 닫는다. 만들어진 `운행기록_간선_650_…xlsx`는 측정용이라 지워도 된다.

## 결과
(측정 후 적는다: 날짜, PC, 웜/콜드 스타트, 표)
