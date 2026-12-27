# APEX CPA 공동 작업

AI 포트폴리오의 핵심 구현은 `src/portfolio.rs`, Gemini API 어댑터는 `src/gemini.rs`, 공개 발행은 `src/publishing.rs`에 있습니다. API 계약과 운영 설정은 `README.md`의 AI 수익 포트폴리오 절을 사용합니다.

- Gemini의 출력은 승인 근거 번호와 마무리 유형으로 제한합니다. 공개 카피는 APEX가 검증된 데이터와 제휴 고지로 조립합니다.
- 실제 승인·취소 정산은 Sub-ID와 거래 ID로 귀속합니다. 샘플, 보류 전환, 예상 단가가 실적에 반영되지 않는지 확인하세요.
- 채널별 단일 전송 계획, 상태 저장, 정책 한도 검사와 재시도 규칙을 함께 유지하세요. 실험 테스트는 로컬 콜백과 모의 Gemini 응답을 사용합니다.
- 변경 검증은 `cargo fmt --check`, `cargo test --locked`, `cargo clippy --locked --all-targets -- -D warnings`입니다.
