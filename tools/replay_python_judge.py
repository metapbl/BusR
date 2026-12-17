"""판정 기준 데이터 재생 하네스: 기록해 둔 API 응답을 파이썬판 v1.24 판정 코드에 다시 넣어 기대 기록을 만든다 (계획 1 작업 8, DBR D043).

사용 (BusR 폴더에서, .venv 파이썬으로):
    .venv\\Scripts\\python.exe tools\\replay_python_judge.py crates\\busr-core\\tests\\fixtures\\judge\\capture_*.jsonl.gz

- 입력: tools/capture_api.py가 만든 기록 파일 (한 줄에 한 갱신: 그때의 시각과 requests.get 호출·응답들)
- 출력: 같은 이름의 *.expected.json — 판정 기록 행 [데이터시각, 운행시작/종료, 정류소(번호), 노선, 차량번호] 목록
- 원본 클래스의 판정 메서드(【6-21】 _load_route_from_search, 【6-23】 fetch_api, 【6-24】 _fetch_first_time,
  【6-38】 _process_routes, 【6-39】 _record)를 고치지 않고 그대로 쓴다.
  바꾸는 것은 네트워크(requests.get → 기록한 응답)와 시계(time.time·datetime.now → 기록한 갱신 시각)뿐이다.
- 노선 준비: 원본은 노선 검색 창에서 한 노선을 고르지만, 여기서는 노선 이름마다 노선 검색(SRCH)으로 이름이 똑같은 노선을 찾아
  `_load_route_from_search`로 불러 모두 `routes`에 넣는다(Rust판 다중 노선, D005). 판정은 노선마다 따로 돈다.
- 기록 때 실시간으로 나온 기록 행과 재생 결과가 다르면 실패한다.
"""

import gzip
import importlib.util
import json
import os
import sys
import types
from datetime import datetime

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
RECORDER = os.path.join(ROOT, "Seoul_Bus_Drive_Recorder_v1_23.py")

# 판정에 쓰는 원본 메서드 (화면 없는 객체에 빌려 붙인다)
METHODS = ("fetch_api", "_fetch_first_time", "_load_route_from_search", "_process_routes", "_record")


class Clock:
    """갱신 하나 동안 멈춘 시계. t: time.time() 값, now: datetime.now() 값(기록한 PC의 현지 시각)."""

    def __init__(self):
        self.t = 0.0
        self.now = datetime(2000, 1, 1)

    def set(self, t, now):
        self.t, self.now = t, now


def load_recorder(clock, get):
    """원본 모듈을 불러 시계·네트워크만 바꾼다. get(url, params=..., timeout=...)는 requests.get 자리."""
    spec = importlib.util.spec_from_file_location("busr_v124", RECORDER)
    assert spec and spec.loader
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)

    class FrozenDatetime(datetime):
        @classmethod
        def now(cls, tz=None):
            return clock.now

    mod.datetime = FrozenDatetime
    mod.time = types.SimpleNamespace(time=lambda: clock.t)
    mod.requests = types.SimpleNamespace(get=get)
    return mod


def make_judge(mod, key_count, logs):
    """화면 없이 판정만 하는 객체. 인증키 자리에는 개수만 맞춘 가짜 값을 둔다(재생) — 기록 때는 호출한 쪽이 바꾼다."""
    judge = types.SimpleNamespace()
    cls = mod.SeoulBusRecorder
    for name in METHODS:
        setattr(judge, name, types.MethodType(getattr(cls, name), judge))
    keys = [f"KEY{i}" for i in range(1, key_count + 1)] + ["", ""]
    judge.api_key_main, judge.api_key_back = keys[0], keys[1]
    judge.routes = []
    judge.last_arrival_logs, judge.departed_vehicles = {}, {}
    judge.pos_suspend_until, judge.pos_resume_logged = {}, set()
    judge.temp_pos1_data, judge.temp_pos2_data = {}, {}
    judge._key_limit_notified = False
    judge._last_date = mod.datetime.now().date()
    judge.api_stats_today = {"POS1": 0, "POS2": 0, "SLST": 0, "RINF": 0, "SRCH": 0, "기타": 0}
    judge.api_stats_yesterday = dict(judge.api_stats_today)
    judge.route_map_panels = {}
    judge.recorded_data = []
    judge.log = logs.append
    judge._perform_auto_save = lambda: None
    quiet = types.SimpleNamespace(emit=lambda *a: None)
    judge.sig_clear_map = judge.sig_sect_speeds = judge.sig_update_map = judge.sig_record = quiet

    def loaded(data):
        if data:
            data.pop("dlg", None)
            judge.routes.append(data)

    judge.sig_route_loaded = types.SimpleNamespace(emit=loaded)
    return judge


def init_routes(mod, judge, names):
    """노선 이름마다 노선 검색(SRCH)으로 이름이 똑같은 노선을 찾아 원본 `_load_route_from_search`로 불러온다.
    반환: 못 찾은 이름들."""
    missing = []
    for name in names:
        rs = judge.fetch_api(mod.URL_SRCH, {"strSrch": name})
        found = None
        if rs is not None and not isinstance(rs, tuple):
            for it in rs.iter("itemList"):
                if (it.findtext("busRouteNm") or "").strip() == name:
                    found = ((it.findtext("busRouteId") or "").strip(), (it.findtext("routeType") or "").strip())
                    break
        if found is None:
            missing.append(name)
            continue
        judge._load_route_from_search(found[0], name, found[1], None)
    return missing


def read_capture(path):
    with gzip.open(path, "rt", encoding="utf-8") as f:
        return [json.loads(line) for line in f]


def replay(path):
    """기록 파일을 재생해 (기록 행들, 기록 때 실시간 기록 행들 또는 None)을 돌려준다."""
    lines = read_capture(path)
    meta = lines[0]
    if meta.get("type") != "meta":
        raise SystemExit(f"기록 파일 첫 줄이 meta가 아닙니다: {path}")
    clock = Clock()
    pending = []

    def get(url, params=None, timeout=None):
        p = {k: v for k, v in (params or {}).items() if k != "ServiceKey"}
        if not pending:
            raise SystemExit(f"기록에 없는 호출: {url} {p}")
        call = pending.pop(0)
        if call["url"] != url or call["params"] != p:
            raise SystemExit(f"호출 순서가 기록과 다릅니다: {url} {p} ≠ {call['url']} {call['params']}")
        if "error" in call:
            raise ConnectionError(call["error"])  # fetch_api는 모든 예외를 같게 처리한다
        return types.SimpleNamespace(status_code=call["status"], text=call["text"])

    mod = load_recorder(clock, get)
    logs = []
    judge = None
    live = None
    for line in lines[1:]:
        if line["type"] == "records":
            live = [list(r) for r in line["records"]]
            continue
        clock.set(line["t"], datetime.fromisoformat(line["now"]))
        if judge is None:
            judge = make_judge(mod, meta["keys"], logs)
        pending[:] = line["calls"]
        if line["type"] == "init":
            init_routes(mod, judge, meta["routes"])
        else:
            judge._process_routes()
        if pending:
            raise SystemExit(f"{line['now']} 갱신에서 기록된 호출 {len(pending)}개가 쓰이지 않았습니다")
    return [list(r) for r in judge.recorded_data], live


def main():
    paths = sys.argv[1:]
    if not paths:
        raise SystemExit(__doc__)
    for path in paths:
        records, live = replay(path)
        if live is not None and live != records:
            raise SystemExit(f"재생 결과가 기록 때와 다릅니다: {os.path.basename(path)} ({len(records)}행 / 기록 때 {len(live)}행)")
        out = path.removesuffix(".jsonl.gz") + ".expected.json"
        with open(out, "w", encoding="utf-8", newline="\n") as f:
            f.write("[\n" + ",\n".join(json.dumps(r, ensure_ascii=False) for r in records) + "\n]\n")
        same = "기록 때와 같음" if live is not None else "기록 때 결과 없음(중간에 끊긴 기록)"
        print(f"OK {os.path.basename(out)}: {len(records)}행, {same}")


if __name__ == "__main__":
    main()
