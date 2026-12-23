"""분석 기준 파일(골든) 생성: 서울버스운행분석기 v1.0의 분석 함수를 화면 없이 불러 _분석완료를,
대진여객운행분석기 v2.4에 시험용 운행 횟수·교대(RULES)를 주어 _판정완료를 만든다 (D020, D021).

사용 (BusR 폴더에서, .venv 파이썬으로):
    .venv\\Scripts\\python.exe tools\\make_analysis_golden.py

- 입력: ../Data/임시 의 파이썬판 `_완료` (SOURCES). fixtures로 복사하되, 출발·도착 짝이 안 맞는 차량(출발→출발,
  출발 없는 도착, 도착 없이 끝난 출발)의 행은 뺀다. Rust판은 그 자리에 누락 행을 넣어(DBR D093) v1.0과 칸이 달라지므로
  기준 비교는 누락 없는 기록으로만 한다(D006). 650 세 날은 그런 차량이 없어 그대로, 9401은 모든 날에 있어 그 차량만 뺀다
  다중 노선(MERGED): 실제 다중 노선 기록이 없어 두 노선 `_완료`의 기록 행을 첫 파일의 데이터 탭 하나에 이어 붙인다.
  두 날짜가 달라도 v1.0은 날짜를 보지 않고 노선·차량·시각으로만 나누므로 노선 탭의 셀·조건부 서식은 노선별로 따로 낸 것과 같다
  (열 폭만 첫 파일 데이터 탭의 것을 모든 노선 탭에 쓴다). 합친 데이터 탭의 열 폭은 파이썬판 기록 프로그램
  v1.24의 `_axs`로 다시 정한다(두 노선이 든 파일을 그 프로그램이 썼다면 가졌을 폭)
- 출력: crates/busr-core/tests/fixtures/analysis/ 에 입력 `*_완료.xlsx`와 결과 `*_분석완료.xlsx`(v1.0), `*_판정완료.xlsx`(v2.4)
- v2.4가 센 불법 횟수는 화면에 찍는다 (tests/analyze.rs의 JUDGED에 적는 값)
- 분석기 경로: BUS 폴더의 ../서울버스운행분석기v1.0.py, ../대진여객운행분석기v2.4.py. 다르면 환경 변수 BUSR_ANALYZER, DBR_ANALYZER로 지정
- 같은 입력으로 두 번 만들어 셀 값·수식·서식·열 폭·조건부 서식이 같은지 확인하고, 다르면 실패한다
"""

import glob
import importlib.util
import os
import shutil
import sys
import tempfile
import types

import pandas as pd
from openpyxl import load_workbook

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
BUS = os.path.dirname(ROOT)
DATA = os.path.join(BUS, "Data", "임시")
FIXTURES = os.path.join(ROOT, "crates", "busr-core", "tests", "fixtures", "analysis")
RECORDER = os.path.join(ROOT, "Seoul_Bus_Drive_Recorder_v1_23.py")
ANALYZER = os.environ.get("BUSR_ANALYZER", os.path.join(BUS, "서울버스운행분석기v1.0.py"))
JUDGE = os.environ.get("DBR_ANALYZER", os.path.join(BUS, "대진여객운행분석기v2.4.py"))
# 시험용 (하루 운행 횟수, 교대 회차). 실제 값이 아니라 기준과 같은·모자라는·넘는 차량이 모두 나오게 고른 값
RULES = {"650": (5, 3), "9401": (5, 2)}

# 650 평일·토·일, 9401 평일 (계획 1 정할 것 4)
SOURCES = [
    "운행기록_간선_650_20261125_완료.xlsx",
    "운행기록_간선_650_20261205_완료.xlsx",
    "운행기록_간선_650_20261129_완료.xlsx",
    "운행기록_광역_9401_20260924_완료.xlsx",
]
# 이름: (첫 파일, 이어 붙일 파일)
MERGED = {
    "운행기록_간선_650_외1_20261125_완료.xlsx": (
        "운행기록_간선_650_20261125_완료.xlsx",
        "운행기록_광역_9401_20260924_완료.xlsx",
    ),
}


def load_analyzer(path):
    # 화면 라이브러리(tkinterdnd2)는 분석에 쓰이지 않으므로 빈 모듈로 대신한다
    sys.modules.setdefault("tkinterdnd2", types.SimpleNamespace(DND_FILES=None, TkinterDnD=None))
    spec = importlib.util.spec_from_file_location("analyzer", path)
    assert spec and spec.loader
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)

    # 원본은 오류를 메시지 창으로만 알리고 False를 돌려준다. 여기서는 멈춘다
    def fail(title, message):
        raise SystemExit(f"{title}: {message}")

    mod.messagebox = types.SimpleNamespace(showerror=fail)
    return object.__new__(mod.ExcelProcessorApp)


def data_sheet(wb):
    """기록 행이 있는 탭 (머리글 A1 "데이터시각")."""
    return next(ws for ws in wb.worksheets if ws["A1"].value == "데이터시각")


def gap_cars(rows):
    """출발·도착 짝이 안 맞는 (노선, 차량). rows: (데이터시각, 구분, 정류소, 노선, 차량)."""
    trips = {}
    for t, kind, _, route, car in sorted(rows, key=lambda r: str(r[0])):
        trips.setdefault((route, car), []).append(kind)
    bad = set()
    for key, kinds in trips.items():
        open_ = False
        for kind in kinds:
            if kind == "운행시작":
                if open_:
                    bad.add(key)
                open_ = True
            elif kind == "운행종료":
                if not open_:
                    bad.add(key)
                open_ = False
        if open_:
            bad.add(key)
    return bad


def copy_without_gaps(src, dst):
    """데이터 탭에서 짝이 안 맞는 차량의 행을 뺀 사본. 반환: 뺀 차량 수."""
    wb = load_workbook(src)
    ws = data_sheet(wb)
    rows = [(i, r[:5]) for i, r in enumerate(ws.iter_rows(min_row=2, values_only=True), start=2)
            if r[0] is not None and r[3] is not None and r[4] is not None]
    bad = gap_cars([r for _, r in rows])
    for i, r in reversed(rows):
        if (r[3], r[4]) in bad:
            ws.delete_rows(i)
    wb.save(dst)
    return len(bad)


def load_recorder():
    spec = importlib.util.spec_from_file_location("busr_v124", RECORDER)
    assert spec and spec.loader
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod.SeoulBusRecorder


def merge(first, second, dst):
    wb = load_workbook(first)
    ws = data_sheet(wb)
    other = load_workbook(second, read_only=True)
    for row in data_sheet(other).iter_rows(min_row=2, values_only=True):
        if any(v is not None for v in row):
            ws.append(row)
    other.close()
    rows = list(ws.iter_rows(values_only=True))
    load_recorder()._axs(None, ws, pd.DataFrame(rows[1:], columns=rows[0]))
    wb.save(dst)


def snapshot(path):
    """비교용: 시트별 셀 값·수식·서식, 열 폭, 조건부 서식 규칙."""
    wb = load_workbook(path)
    out = {}
    for ws in wb.worksheets:
        cells = {}
        for row in ws.iter_rows():
            for c in row:
                if c.value is not None or c.has_style:
                    cells[c.coordinate] = (c.value, c.number_format, repr(c.font), repr(c.fill),
                                           repr(c.border), repr(c.alignment))
        widths = {k: v.width for k, v in ws.column_dimensions.items()}
        cf = [(str(r.sqref), [repr(x) for x in r.rules]) for r in ws.conditional_formatting]
        out[ws.title] = (cells, widths, cf)
    return wb.sheetnames, out


def main():
    app = load_analyzer(ANALYZER)
    judge = load_analyzer(JUDGE)
    judge.TRIP_RULES = {route: [trips * 2, trips] for route, (trips, _) in RULES.items()}
    judge.GYODAE_LIMITS = {route: shift * 2 + 1 for route, (_, shift) in RULES.items()}
    if os.path.isdir(FIXTURES):
        shutil.rmtree(FIXTURES)
    os.makedirs(FIXTURES)
    for name in SOURCES:
        dropped = copy_without_gaps(os.path.join(DATA, name), os.path.join(FIXTURES, name))
        print(f"{name}: 짝이 안 맞는 차량 {dropped}대 뺌")
    for name, (first, second) in MERGED.items():
        merge(os.path.join(FIXTURES, first), os.path.join(FIXTURES, second), os.path.join(FIXTURES, name))
    for src in sorted(glob.glob(os.path.join(FIXTURES, "*_완료.xlsx"))):
        for analyzer, tail in ((app, "_분석완료.xlsx"), (judge, "_판정완료.xlsx")):
            dst = src.replace("_완료.xlsx", tail)
            with tempfile.TemporaryDirectory() as tmp:
                again = os.path.join(tmp, "again.xlsx")
                result = analyzer.process_excel(src, dst)
                analyzer.process_excel(src, again)
                if snapshot(dst) != snapshot(again):
                    sys.exit(f"같은 입력인데 결과가 다릅니다: {os.path.basename(dst)}")
            tabs = load_workbook(dst, read_only=True).sheetnames
            print(f"OK {os.path.basename(dst)} 탭 {tabs} 결과 {result} (두 번 만들어 같음)")


if __name__ == "__main__":
    main()
