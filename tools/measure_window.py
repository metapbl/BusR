"""창 표시 시간과 화면 멈춤을 재는 Windows 전용 측정 스크립트 (DBR D009, DBR에서 복사).

사용: python tools/measure_window.py <실행 파일> <창 제목 일부> [관찰 초, 기본 120]
- 창 표시: 프로세스 시작부터 제목에 <창 제목 일부>가 든 보이는 창이 생길 때까지(ms)
- 멈춤: 창이 뜬 뒤 50ms마다 WM_NULL을 보내 응답이 100ms 이상 걸린 횟수와 최대값
  (화면 스레드가 메시지를 처리하지 못한 시간이라 Qt판·Rust판 모두 같은 기준으로 잰다)
표준 라이브러리만 쓴다. 결과는 마지막 줄에 JSON 한 줄로 찍는다.
"""

import ctypes
import json
import subprocess
import sys
import time
from ctypes import wintypes

user32 = ctypes.windll.user32
WM_NULL = 0x0000
SMTO_ABORTIFHUNG = 0x0002
STALL_MS = 100


def find_window(part):
    found = []

    @ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)
    def cb(hwnd, _):
        if user32.IsWindowVisible(hwnd):
            buf = ctypes.create_unicode_buffer(512)
            user32.GetWindowTextW(hwnd, buf, 512)
            if part in buf.value:
                found.append(hwnd)
                return False
        return True

    user32.EnumWindows(cb, 0)
    return found[0] if found else None


def main():
    exe, part = sys.argv[1], sys.argv[2]
    watch_s = float(sys.argv[3]) if len(sys.argv) > 3 else 120.0
    t0 = time.perf_counter()
    start_wall = time.strftime("%H:%M:%S")
    subprocess.Popen([exe])
    hwnd = None
    while hwnd is None:
        if time.perf_counter() - t0 > 60:
            sys.exit("60초 안에 창이 뜨지 않았습니다.")
        hwnd = find_window(part)
        time.sleep(0.005)
    shown_ms = (time.perf_counter() - t0) * 1000
    print(f"창 표시 {shown_ms:.0f} ms (시작 {start_wall}). 이제 {watch_s:.0f}초 동안 평소처럼 조작하세요.")

    stalls = []
    end = time.perf_counter() + watch_s
    while time.perf_counter() < end and user32.IsWindow(hwnd):
        res = wintypes.DWORD()
        a = time.perf_counter()
        user32.SendMessageTimeoutW(hwnd, WM_NULL, 0, 0, SMTO_ABORTIFHUNG, 5000, ctypes.byref(res))
        took = (time.perf_counter() - a) * 1000
        if took >= STALL_MS:
            stalls.append(round(took))
        time.sleep(0.05)

    print(json.dumps({"shown_ms": round(shown_ms), "start": start_wall,
                      "stalls_over_100ms": len(stalls), "max_stall_ms": max(stalls, default=0),
                      "stalls": stalls}, ensure_ascii=False))


if __name__ == "__main__":
    main()
