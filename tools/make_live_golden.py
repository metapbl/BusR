"""실시간 저장 기준 파일(골든) 생성: 파이썬판 v1.24의 저장 메서드를 화면 없이 빌려 실시간·완료 파일을 만든다 (계획 1 작업 10).

사용 (BusR 폴더에서, .venv 파이썬으로):
    .venv\\Scripts\\python.exe tools\\make_live_golden.py

- 원본 메서드(_core_excel_save·_rotate_live_file·_write_source_sheet·_axs·_route_file_tag)를 고치지 않고 쓰고, 시계만 고정한다.
  완료 뒤 분석(_start_day_analysis)은 부르지 않는다 (분석은 작업 7에서 v1.0과 비교함).
- 노선 두 개(650 간선, 9401 광역)를 한 파일에 기록한다. 파이썬판은 노선 하나만 기록하지만 저장 코드는 노선을 가리지 않는다.
- 출력: crates/busr-core/tests/fixtures/live/
    live.xlsx        02:59:59와 03:00:00 기록이 있는 실시간 파일 (시트: 출처, 2026-12-08, 2026-12-09)
    done.xlsx        완료 전환으로 이름이 바뀐 파일 (12-08 영업일 기록만)
    live_empty.xlsx  완료 전환 직후 새 실시간 파일 (기록 없음 → 오늘 날짜 빈 시트)
- 기록 행은 crates/busr-core/tests/record.rs의 RECORDS와 같아야 한다. 차량번호는 시험용으로 지어낸 것이다.
"""

import glob
import importlib.util
import os
import shutil
import tempfile
import types
from datetime import datetime

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
RECORDER = os.path.join(ROOT, "Seoul_Bus_Drive_Recorder_v1_23.py")
OUT = os.path.join(ROOT, "crates", "busr-core", "tests", "fixtures", "live")

RECORDS = [
    ("2026-12-08 04:10:05", "운행시작", "외발산동기점 (16408)", "650", "서울74사9001"),
    ("2026-12-08 22:30:00", "운행종료", "외발산동기점 (16408)", "650", "서울74사9001"),
    ("2026-12-09 02:59:59", "운행종료", "구미동차고지앞 (07476)", "9401", "서울74사9002"),
    ("2026-12-09 03:00:00", "운행시작", "외발산동기점 (16408)", "650", "서울74사9003"),
]
ROUTES = [{"rnm": "650", "rtype": "3"}, {"rnm": "9401", "rtype": "6"}]
METHODS = ("_core_excel_save", "_rotate_live_file", "_write_source_sheet", "_axs", "_route_file_tag")


def load():
    clock = types.SimpleNamespace(now=datetime(2000, 1, 1))
    spec = importlib.util.spec_from_file_location("busr_v124", RECORDER)
    assert spec and spec.loader
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)

    class FrozenDatetime(datetime):
        @classmethod
        def now(cls, tz=None):
            return clock.now

    mod.datetime = FrozenDatetime
    return mod, clock


def saver(mod, folder, logs):
    s = types.SimpleNamespace()
    for name in METHODS:
        setattr(s, name, types.MethodType(getattr(mod.SeoulBusRecorder, name), s))
    s.current_dir = folder
    s.routes = ROUTES
    s.auto_save_path = os.path.join(folder, f"운행기록_{s._route_file_tag()}_{mod.datetime.now():%Y%m%d_%H%M%S}.xlsx")
    s.recorded_data, s._completed_dates_saved, s._saved_record_count = [], set(), 0
    s.log = logs.append
    s._start_day_analysis = lambda path: None
    return s


def main():
    mod, clock = load()
    if os.path.isdir(OUT):
        shutil.rmtree(OUT)
    os.makedirs(OUT)
    logs = []
    with tempfile.TemporaryDirectory() as tmp:
        a = os.path.join(tmp, "a")
        os.mkdir(a)
        clock.now = datetime(2026, 12, 9, 3, 30, 0)
        s = saver(mod, a, logs)
        s.recorded_data = list(RECORDS)
        s._core_excel_save(s.auto_save_path, False)
        shutil.copy(s.auto_save_path, os.path.join(OUT, "live.xlsx"))

        b = os.path.join(tmp, "b")
        os.mkdir(b)
        clock.now = datetime(2026, 12, 9, 10, 0, 0)
        s = saver(mod, b, logs)
        s.recorded_data = list(RECORDS[:3])
        s._core_excel_save(s.auto_save_path, False)
        clock.now = datetime(2026, 12, 9, 10, 0, 5)
        s._core_excel_save(s.auto_save_path, True)
        (done,) = glob.glob(os.path.join(b, "*_완료.xlsx"))
        shutil.copy(done, os.path.join(OUT, "done.xlsx"))
        shutil.copy(s.auto_save_path, os.path.join(OUT, "live_empty.xlsx"))
        print("\n".join(logs))
        print(sorted(os.listdir(b)))
    print("만듦:", sorted(os.listdir(OUT)))


if __name__ == "__main__":
    main()
