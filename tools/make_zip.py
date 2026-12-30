"""Windows 배포 zip을 만든다 (DBR D029·D111·D112).

먼저 `cargo build --release -p busr --locked`. 실행: python tools/make_zip.py
licenses/를 새로 만들고 dist/BusR_{판 번호}.zip(2.0.0은 2.0)을 쓴다. cargo-about 필요.
"""

import json
import re
import shutil
import subprocess
import sys
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
EXE = ROOT / "target/release/BusR.exe"
LICENSES = ROOT / "licenses"
TOP = "BusR"
GUIDE = """BusR v{version} — 서울시내버스 노선 운행기록 수집 프로그램

1. 이 폴더를 통째로 원하는 곳(예: 문서 폴더)에 옮깁니다.
2. BusR.exe를 실행합니다.
   "Windows의 PC 보호" 창이 뜨면 [추가 정보] → [실행]을 누릅니다.
3. 처음에는 [설정] → [인증키 입력]에서 공공데이터포털 인증키를 넣습니다.
4. [노선 검색]에서 기록할 노선을 찾아 추가하고 [기록] → [기록 시작]을 누릅니다.

기록 엑셀과 설정 파일은 이 폴더에 생깁니다.
새 버전은 프로그램을 끄고 BusR.exe와 licenses 폴더만 바꾸면 됩니다.

https://github.com/metapbl/BusR
"""


def run(*args: str) -> str:
    return subprocess.run(args, cwd=ROOT, check=True, capture_output=True, encoding="utf-8").stdout


def check_exe() -> None:
    if not EXE.exists():
        sys.exit("release 실행 파일이 없습니다: cargo build --release -p busr --locked")
    sources = [ROOT / "Cargo.toml", ROOT / "Cargo.lock", ROOT / ".cargo/config.toml"]
    sources += [p for d in ("crates", "assets") for p in (ROOT / d).rglob("*") if p.is_file() and "tests" not in p.parts]
    newer = [p for p in sources if p.stat().st_mtime > EXE.stat().st_mtime]
    if newer:
        sys.exit(f"실행 파일이 소스보다 오래됐습니다. 다시 빌드하세요: {newer[0].relative_to(ROOT)}")
    if re.search(rb"(?i)vcruntime140\.dll", EXE.read_bytes()):
        sys.exit("실행 파일이 VCRUNTIME140.dll을 부릅니다 (.cargo/config.toml 확인)")


def make_licenses(packages: list[dict]) -> None:
    out = LICENSES / "THIRD_PARTY_LICENSES.txt"
    run("cargo", "about", "generate", "--locked", "--fail", "-o", str(out), "about.hbs")
    # 라이선스 파일이 없는 크레이트는 빈 표준 양식이 들어간다: 저작자는 위 목록에 있다
    text = out.read_text(encoding="utf-8")
    text = text.replace("Copyright (c) <year> <copyright holders>", "Copyright (c) 위 목록의 각 라이브러리 저작자")
    out.write_text(text, encoding="utf-8", newline="\n")
    # egui 기본 글꼴의 라이선스는 크레이트 하위 폴더에 있어 cargo-about이 모으지 않는다
    fonts = next(p for p in packages if p["name"] == "epaint_default_fonts")
    dest = LICENSES / "egui-fonts"
    shutil.rmtree(dest, ignore_errors=True)
    dest.mkdir()
    for txt in sorted((Path(fonts["manifest_path"]).parent / "fonts").glob("*.txt")):
        shutil.copyfile(txt, dest / txt.name)


def main() -> None:
    check_exe()
    packages = json.loads(run("cargo", "metadata", "--format-version", "1", "--locked"))["packages"]
    version = next(p["version"] for p in packages if p["name"] == "busr")
    make_licenses(packages)
    dest = ROOT / f"dist/BusR_{version.removesuffix('.0')}.zip"
    dest.parent.mkdir(exist_ok=True)
    temp = dest.with_suffix(".tmp")
    with zipfile.ZipFile(temp, "w", zipfile.ZIP_DEFLATED) as z:
        z.write(EXE, f"{TOP}/BusR.exe")
        z.writestr(f"{TOP}/사용 방법.txt", GUIDE.format(version=version).replace("\n", "\r\n").encode("utf-8-sig"))
        for p in sorted(LICENSES.rglob("*.txt")):
            z.write(p, f"{TOP}/licenses/{p.relative_to(LICENSES).as_posix()}")
    temp.replace(dest)
    print(f"{dest.relative_to(ROOT)}  {dest.stat().st_size / 1e6:.1f} MB")


if __name__ == "__main__":
    main()
