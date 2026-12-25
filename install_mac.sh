#!/bin/bash
# 서울시내버스 노선 운행기록 수집 프로그램 — macOS 설치 (DBR D110). VMware 시험용 브랜치 vmtest (DBR D121)
#
# 터미널에 한 줄을 붙여넣으면 이 Mac에서 직접 빌드해 홈 폴더의 "서울시내버스 운행기록"에 앱을 둔다:
#   curl -fsSL https://raw.githubusercontent.com/metapbl/BusR/vmtest/install_mac.sh | bash
#
# - 관리자 암호를 쓰지 않는다. Rust는 임시 폴더에 받아 쓰고 끝나면 지운다.
# - 다시 실행하면 앱과 licenses 폴더만 바꾼다. 기록 엑셀·로그·설정은 건드리지 않는다.
# - 시험할 때는 BUSR_REF에 브랜치나 커밋을 넣는다 (예: ... | BUSR_REF=main bash).
#
# macOS의 bash 3.2에서 돈다. 변수 뒤에 한글이 붙으면 이름을 잘못 읽으므로 늘 ${이름}으로 쓴다.

set -u

REF="${BUSR_REF:-vmtest}"
DEST="${HOME}/서울시내버스 운행기록"
APP="${DEST}/서울시내버스 운행기록.app"
EXE="Seoul_Bus_Drive_Recorder"
LSREGISTER="/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister"
WORK=""

say() { printf '\n▶ %s\n' "$1"; }

fail() {
    printf '\n[오류] %s\n설치하지 못했습니다. 이미 설치된 앱과 기록은 그대로입니다.\n' "$1" >&2
    exit 1
}

need_closed() {
    # 한글이 든 경로로는 켜진 앱을 못 찾아 영문 부분만 쓴다
    if pgrep -f "Contents/MacOS/${EXE}" >/dev/null; then
        fail "프로그램이 켜져 있습니다. 기록을 중지하고 프로그램을 끈 뒤 같은 줄을 다시 붙여넣으세요."
    fi
}

has_tools() { xcode-select -p >/dev/null 2>&1 && xcrun --find clang >/dev/null 2>&1; }

developer_tools() {
    has_tools && return
    say "애플 개발 도구가 필요합니다. 화면에 뜬 창에서 [설치]를 누르세요."
    echo "  설치가 끝나면 저절로 이어집니다. 인터넷 속도에 따라 오래 걸릴 수 있습니다."
    echo "  창을 닫았다면 Control+C를 누르고 같은 줄을 다시 붙여넣으세요."
    xcode-select --install >/dev/null 2>&1
    local waited=0
    until has_tools; do
        sleep 5
        waited=$((waited + 5))
        [ "${waited}" -lt 7200 ] || fail "애플 개발 도구 설치가 끝나지 않았습니다. 설치를 마친 뒤 같은 줄을 다시 붙여넣으세요."
    done
}

# 꾸러미를 만들어 $1에 둔다
make_app() {
    local version
    version="$(sed -n 's/^version = "\([0-9.]*\).*/\1/p' crates/busr/Cargo.toml | head -n 1)"
    mkdir -p "$1/Contents/MacOS" "$1/Contents/Resources" &&
        cp "${WORK}/target/release/busr" "$1/Contents/MacOS/${EXE}" &&
        cp assets/bus.icns "$1/Contents/Resources/bus.icns" &&
        cat >"$1/Contents/Info.plist" <<PLIST &&
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleDevelopmentRegion</key><string>ko</string>
    <key>CFBundleDisplayName</key><string>서울시내버스 운행기록</string>
    <key>CFBundleExecutable</key><string>${EXE}</string>
    <key>CFBundleIconFile</key><string>bus.icns</string>
    <key>CFBundleIdentifier</key><string>com.metapbl.seoulbusdriverecorder</string>
    <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
    <key>CFBundleName</key><string>서울시내버스 운행기록</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>${version}</string>
    <key>CFBundleVersion</key><string>${version}</string>
    <key>LSMinimumSystemVersion</key><string>13.0</string>
    <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST
        codesign --force --sign - "$1"
}

# 새 앱을 임시 폴더에서 다 만든 뒤 설치된 앱의 속(Contents)만 바꾼다. 실패하면 이전 속을 되돌린다.
# 앱 폴더째 바꾸면 켜져 있던 Finder가 지워진 앱을 기억해 더블클릭으로 "열 수 없습니다"(-10810)가 나온다
replace_app() {
    local made="${WORK}/${EXE}.app" new="${APP}/.new" old="${APP}/.old"
    make_app "${made}" || return 1
    need_closed
    mkdir -p "${APP}" || return 1
    # 지난번에 바꾸다 끊겼으면 이전 속부터 되돌린다
    if [ -d "${old}" ] && [ ! -d "${APP}/Contents" ]; then
        mv "${old}" "${APP}/Contents" || return 1
    fi
    rm -rf "${new}" "${old}"
    if ! mv "${made}/Contents" "${new}"; then
        rm -rf "${new}"
        return 1
    fi
    if [ -d "${APP}/Contents" ]; then
        mv "${APP}/Contents" "${old}" || return 1
    fi
    if ! mv "${new}" "${APP}/Contents"; then
        rm -rf "${new}"
        [ -d "${old}" ] && mv "${old}" "${APP}/Contents"
        return 1
    fi
    rm -rf "${old}" "${DEST}/licenses"
    cp -R licenses "${DEST}/licenses" || return 1
    # 바뀐 앱을 macOS에 다시 등록한다. 안 되어도 설치는 된 것이다
    touch "${APP}"
    "${LSREGISTER}" -f "${APP}" || true
}

main() {
    [ "$(uname -s)" = "Darwin" ] || fail "macOS에서만 설치할 수 있습니다."
    [ "$(id -u)" -ne 0 ] || fail "sudo 없이 실행하세요."
    local os
    os="$(sw_vers -productVersion)"
    [ "${os%%.*}" -ge 13 ] || fail "macOS 13 이상이 필요합니다. 지금은 ${os}입니다."
    need_closed
    developer_tools

    WORK="$(mktemp -d "${TMPDIR:-/tmp}/busr.XXXXXX")" || fail "임시 폴더를 만들지 못했습니다."
    trap 'rm -rf "${WORK}"' EXIT
    trap 'exit 130' INT TERM HUP

    say "프로그램 소스를 받습니다. (1/4)"
    curl -fsSL "https://github.com/metapbl/BusR/archive/${REF}.tar.gz" -o "${WORK}/source.tar.gz" ||
        fail "소스를 받지 못했습니다. 인터넷 연결을 확인하세요."
    mkdir "${WORK}/source" && tar -xzf "${WORK}/source.tar.gz" -C "${WORK}/source" --strip-components 1 &&
        cd "${WORK}/source" || fail "받은 소스를 풀지 못했습니다."

    say "빌드 도구(Rust)를 임시로 받습니다. (2/4)"
    # 소스가 정한 판을 쓴다. 이미 깔린 Rust는 판이 다를 수 있어 쓰지도 바꾸지도 않는다
    RUSTUP_TOOLCHAIN="$(sed -n 's/^channel = "\(.*\)"$/\1/p' rust-toolchain.toml)"
    export RUSTUP_TOOLCHAIN RUSTUP_HOME="${WORK}/rustup" CARGO_HOME="${WORK}/cargo" CARGO_TARGET_DIR="${WORK}/target"
    export RUSTUP_INIT_SKIP_PATH_CHECK=yes
    curl --proto '=https' --tlsv1.2 -fsSL https://sh.rustup.rs -o "${WORK}/rustup.sh" &&
        sh "${WORK}/rustup.sh" -y --quiet --no-modify-path --profile minimal --default-toolchain "${RUSTUP_TOOLCHAIN}" ||
        fail "Rust를 받지 못했습니다. 인터넷 연결과 남은 저장 공간을 확인하세요."

    say "이 Mac에 맞게 빌드합니다. 몇 분 걸립니다. (3/4)"
    "${CARGO_HOME}/bin/cargo" build --release --locked -p busr ||
        fail "빌드하지 못했습니다. 바로 위에 나온 내용을 만든이에게 보내 주세요."

    say "앱을 설치합니다. (4/4)"
    mkdir -p "${DEST}" && replace_app || fail "앱을 ${DEST} 폴더에 두지 못했습니다. 남은 저장 공간을 확인하세요."

    say "설치가 끝났습니다. 홈 폴더의 \"서울시내버스 운행기록\"에 있습니다."
    echo "  기록 엑셀과 로그도 이 폴더에 생깁니다."
    echo "  더블클릭으로 열리지 않으면 터미널에 killall Finder 를 넣고 다시 열어 보세요."
    open "${APP}" || echo "  앱을 열지 못했습니다. 폴더에서 직접 열어 주세요."
}

# 다 받기 전에 끊기면 아무것도 실행되지 않게 마지막 줄에서 부른다. 입력은 이 스크립트 자신이라 막아 둔다
main </dev/null
