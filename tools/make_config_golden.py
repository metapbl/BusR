"""ini 설정 기준 파일(골든) 생성: 파이썬판 v1.24의 _load_config·_save_config·_save_favorites를 화면 없이 빌려 쓴다 (계획 1 작업 5).

사용 (BusR 폴더에서, .venv 파이썬으로):
    .venv\\Scripts\\python.exe tools\\make_config_golden.py

- 원본 메서드를 고치지 않고 쓴다. 인증키 암호화(_enc_key·_dec_key)만 그대로 돌려주게 바꿔 [keys] 값이 바뀌지 않게 한다
  (Rust판은 [keys]를 읽지도 쓰지도 않는다, D008).
- 파이썬판이 아는 설정은 [keys]·[favorites]·[options] refresh_interval뿐이다. [routes]·theme 등 Rust판 값은 Rust 시험이 따로 본다.
- 출력: crates/busr-core/tests/fixtures/config/
    {이름}.ini         입력 ini (CASES 바이트 그대로)
    loaded.json        이름별로 원본이 읽은 갱신 주기 (파일 없음은 "missing")
    {이름}.saved.ini   SAVE_CASES: 읽은 뒤 갱신 주기를 CHANGES로 바꿔 원본이 저장한 파일 (Windows에서 만들면 CRLF)
"""

import importlib.util
import json
import os
import shutil
import tempfile
import types

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
RECORDER = os.path.join(ROOT, "Seoul_Bus_Drive_Recorder_v1_23.py")
OUT = os.path.join(ROOT, "crates", "busr-core", "tests", "fixtures", "config")

FAVORITES = '[{"route_id": "100100100", "route_nm": "650", "st_nm": "외발산동"}, {"route_id": "100100389", "route_nm": "9401", "st_nm": "구미동"}]'

CASES = {
    "values": (
        "[keys]\nmain_key = gAAAAABkeyvalue==\nback_key = \n\n"
        f"[favorites]\ndata = {FAVORITES}\n\n"
        "[options]\nrefresh_interval = 40\ntheme = dark\n\n"
        "[routes]\nselected =  100100100:650 , ,bad,100100389:9401,100100100:650새이름\n"
    ).encode("utf-8"),
    "interval_abc": b"[options]\nrefresh_interval = abc\n",
    "interval_5": b"[options]\nrefresh_interval = 5\n",
    "dup_key": b"[options]\nrefresh_interval = 30\nrefresh_interval = 40\n",
    "dup_section": b"[options]\nrefresh_interval = 40\n[options]\ntheme = dark\n",
    "no_header": b"refresh_interval = 30\n[options]\nrefresh_interval = 40\n",
    "bom": "﻿[options]\nrefresh_interval = 40\n".encode("utf-8"),
    "syntax": (
        "[options]\n# 주석\n  ; 들여 쓴 주석\nrefresh_interval: 30\ntheme = light\n\n"
        "[Options]\nrefresh_interval = 50\n\n"
        "[routes]\nselected = 1:a,\n  2:b\n\n[etc]\nx = 1\n  y\n\n[keys]\nmain_key =\nback_key =\n"
    ).encode("utf-8"),
    "crlf": b"[options]\r\nrefresh_interval = 15\r\n",
}

SAVE_CASES = ("values", "syntax")
CHANGES = {"refresh_interval": 60}


def load():
    spec = importlib.util.spec_from_file_location("busr_v124", RECORDER)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def recorder(mod, path):
    s = types.SimpleNamespace()
    for name in ("_load_config", "_save_config", "_load_favorites", "_save_favorites"):
        setattr(s, name, types.MethodType(getattr(mod.SeoulBusRecorder, name), s))
    s._enc_key = s._dec_key = lambda v: v
    s._CFG_FILE = path
    s.api_key_main = s.api_key_back = ""
    s.refresh_interval = 25
    return s


def main():
    mod = load()
    if os.path.isdir(OUT):
        shutil.rmtree(OUT)
    os.makedirs(OUT)
    loaded = {}
    tmp = tempfile.mkdtemp()
    try:
        s = recorder(mod, os.path.join(tmp, "missing.ini"))
        s._load_config()
        loaded["missing"] = s.refresh_interval
        for name, data in CASES.items():
            with open(os.path.join(OUT, f"{name}.ini"), "wb") as f:
                f.write(data)
            path = os.path.join(tmp, f"{name}.ini")
            with open(path, "wb") as f:
                f.write(data)
            s = recorder(mod, path)
            s._load_config()
            loaded[name] = s.refresh_interval
            if name in SAVE_CASES:
                s.refresh_interval = CHANGES["refresh_interval"]
                s._save_config()
                assert s._load_favorites() == (json.loads(FAVORITES) if name == "values" else [])
                shutil.copyfile(path, os.path.join(OUT, f"{name}.saved.ini"))
    finally:
        shutil.rmtree(tmp)
    with open(os.path.join(OUT, "loaded.json"), "w", encoding="utf-8", newline="\n") as f:
        json.dump({"changes": CHANGES, "loaded": loaded}, f, ensure_ascii=False, indent=1)
        f.write("\n")


if __name__ == "__main__":
    main()
