# PROGRESS — busr

## 상태
- 단계: 2 범위 정하기 · PRD 초안(`docs/PRD.md`, Status: draft), 결정 D001~D015, 보류 질문 Q012·Q013
- 코드: 파이썬 v1.23만. Rust 작업은 DBR 계획 2-1 작업 5·계획 2 작업 13이 끝난 뒤 시작 (D001)
- 갱신: 2026-12-17

## 다음 단계
1. DBR 하루 시범 작동(12-17~18) 결과 확인 뒤 D006 세부 확정(Q013) → PRD 승인 요청
2. 계획 1 초안 `docs/plans/2026-12-17-core-engine.md`(Status: draft): 시작 때 `정할 것` 4개(DBR 복사 기준 커밋, 화면 크레이트 같이 복사, 판정 녹화 노선, 분석 기준 날짜)를 정하고 승인받아 active로. SECURITY_POLICY·REFERENCE는 그 작업 3

## 열린 문제
- `README.md` 작동 원리는 출발 판정을 "첫째·둘째 정류소"로 적었지만 코드는 1~4번째(v1.21). 교체 때 새 README로 정리
- `../BRWatch.py` 기본 exe 이름이 옛 판(v1_21). Rust판 교체 때 따로
<!-- head:end — 위 40줄 이내만 주입된다. 이 줄 위만 고친다. -->

## 완료 기록
- 2026-12-17 1단계 조사(DBR 대비 차이), 문서 뼈대: AGENTS·CLAUDE·PRD 초안·DECISIONS·OPEN·PROGRESS, 다중 노선 결정 D005·D012~D015
- 2026-12-17 계획 1 초안(기반과 핵심 엔진)
