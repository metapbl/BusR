"""bus.ico → bus.res: exe에 넣을 아이콘 리소스 (crates/busr/build.rs가 링크). 실행: python assets/make_res.py"""

import struct
from pathlib import Path

HERE = Path(__file__).resolve().parent
RT_ICON, RT_GROUP_ICON = 3, 14


def resource(kind: int, name: int, data: bytes) -> bytes:
    head = struct.pack("<IIHHHHIHHII", len(data), 32, 0xFFFF, kind, 0xFFFF, name, 0, 0x1010, 0, 0, 0)
    return head + data + b"\0" * (-len(data) % 4)


ico = (HERE / "bus.ico").read_bytes()
count = struct.unpack_from("<H", ico, 4)[0]
out = struct.pack("<IIHHHHIHHII", 0, 32, 0xFFFF, 0, 0xFFFF, 0, 0, 0, 0, 0, 0)  # .res 파일의 빈 첫 항목
group = ico[:6]
for i in range(count):
    entry = ico[6 + 16 * i : 22 + 16 * i]
    size, offset = struct.unpack_from("<II", entry, 8)
    out += resource(RT_ICON, i + 1, ico[offset : offset + size])
    group += entry[:12] + struct.pack("<H", i + 1)
(HERE / "bus.res").write_bytes(out + resource(RT_GROUP_ICON, 1, group))
print(f"bus.res: 아이콘 {count}개")
