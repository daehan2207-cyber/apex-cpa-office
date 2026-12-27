# APEX CPA AI 마케팅 사무실 (Rust Edition)

Rust(`Axum` + `Tokio`)로 구축된 CPA 제휴마케팅 자동화 오피스 및 무인 발행 파이프라인입니다.

## 주요 구성
- **AI 직원 오피스 (`src/processor.rs`)**:
  - `한대표(CEO)`: 전략 총괄
  - `서탐색`: CPA 오퍼 발굴 및 Google Sheets(CSV) 자동 수집
  - `강카피`: 플랫폼별(블로그/숏폼/SNS) 원고 생성
  - `최미디어`: 무료 SVG 카드뉴스 썸네일 및 15초 숏폼 대본/SRT 자막 생성
  - `박세팅`: `Sub-ID` 및 트래킹 링크 세팅
  - `윤검수`: 금지어·공정위 대가성 문구·링크 상태 검수 후 실발행
  - `정데이터`: 성과 분석
- **백엔드 & 인증 (`src/main.rs`)**:
  - Firebase Auth (Google 로그인) ID 토큰 검증 (소유자 전용)
  - 텔레그램 Bot API, 워드프레스 REST API, 범용 Webhook 실발행 지원
  - 무인 스케줄러 (`daily_limit`, `interval_minutes`, Google Sheets CSV 피드)
- **웹 GUI (`web/index.html`)**: 단일 바이너리에 내장(`include_str!`)된 대시보드
- **PC 로컬 워커 (`pc-worker/`)**: `edge-tts` + `FFmpeg`로 1080×1920 숏폼 MP4 자동 렌더링

## 실행 및 테스트
```bash
cargo test
cargo run
```
