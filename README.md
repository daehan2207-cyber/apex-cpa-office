# APEX CPA AI 마케팅 사무실

Axum 서버가 Google Sheets의 CPA 오퍼를 가져와 템플릿으로 원고와 숏폼 번들을 제작하고, 검수한 캠페인을 Telegram, WordPress, Webhook으로 전송합니다. 대시보드는 Firebase Google 로그인으로 보호됩니다.

## 로컬 실행

Rust stable이 필요합니다.

```bash
cargo test --locked
APEX_AFFILIATE_HOSTS=offers.example.com,merchant.example.com cargo run --locked
```

대시보드는 기본 포트 8080에서 실행됩니다. `APEX_OWNER_EMAIL`로 관리자 Google 계정을 지정할 수 있습니다. 로컬 상태는 기본적으로 `data/office.json`에 저장됩니다. 다른 경로를 쓰려면 `APEX_STATE_FILE`을 지정하세요.

## 무인 운영 설정

1. `APEX_AFFILIATE_HOSTS`에 제휴 링크와 리디렉션에 쓰이는 업체 도메인을 쉼표로 구분해 입력합니다. 표기한 호스트만 HTTPS 링크 검수에 사용합니다.
2. Google Sheets를 CSV로 게시합니다. 열은 `상품명, 카테고리, 단가, 제휴링크URL` 순서입니다. 단가는 숫자로 입력하세요. 이미 등록한 제휴 링크는 재시작 후에도 다시 가져오지 않습니다.
3. 대시보드에서 발행 채널과 CSV URL을 저장합니다. 서버는 채널과 수집 스케줄러를 꺼둔 상태로 시작합니다. 샘플 오퍼는 화면에서 직접 추가할 수 있으며 외부로 전송되지 않습니다.
4. 연결 테스트 후 사용할 채널을 켜고 무인 스케줄러를 활성화합니다. 자동 검수를 사용하려면 수동 검수 승인을 해제하세요. WordPress는 기본적으로 임시글을 생성하며 공개 발행으로 바꿀 수 있습니다. 연결 테스트는 전용 메시지 또는 임시글을 사용합니다.

수집 간격은 마지막 CSV 수집 시도를 기준으로 합니다. 일일 한도는 한국 시간 자정에 갱신되며 하나 이상의 채널에 성공적으로 전송된 캠페인을 한 건으로 셉니다. 수신 여부가 불확실한 전송도 확인이 끝날 때까지 해당 날짜의 한도를 예약합니다. Telegram, WordPress, Webhook 결과는 캠페인 상세에 각각 표시됩니다. 호출 제한(HTTP 429)은 예약된 시각에 제한 횟수만 재시도합니다. 시간 초과, 서버 오류, 전송 중 서버 교체는 수신 확인이 필요하며 같은 요청을 자동으로 재전송하지 않습니다.

수신 확인이 필요한 채널은 실제 게시물이나 워커 결과를 확인한 뒤 캠페인 상세에서 수신 또는 미수신으로 표시합니다. 실패한 채널만 다시 전송할 수 있습니다.

토큰과 비밀번호는 `TELEGRAM_BOT_TOKEN`, `WP_APP_PASSWORD`, `APEX_WEBHOOK_TOKEN` 환경 변수로 제공할 수 있습니다. 앞의 두 값을 대시보드에서 입력하면 상태 저장소에 보관되므로 운영에서는 Secret Manager를 우선 사용하세요. PC 워커 연동에는 서버와 워커에 같은 `APEX_WEBHOOK_TOKEN`을 설정합니다.

## Cloud Run 배포

Cloud Run에서는 `APEX_STATE_BUCKET`이 필요합니다. 서비스 계정이 읽고 쓸 수 있는 **비공개 Cloud Storage 버킷**을 만들고, 해당 계정에 그 버킷의 `roles/storage.objectUser` 권한을 부여하세요. 한 버킷을 여러 오피스가 공유하면 `APEX_STATE_OBJECT`를 오피스마다 다르게 지정합니다. 기본 객체 이름은 `office.json`입니다.

```bash
gcloud run deploy apex-cpa-office \
  --source . \
  --region asia-northeast3 \
  --service-account SERVICE_ACCOUNT_EMAIL \
  --min-instances=1 --max-instances=1 --no-cpu-throttling \
  --update-env-vars '^@^APEX_STATE_BUCKET=PRIVATE_BUCKET@APEX_AFFILIATE_HOSTS=offers.example.com,merchant.example.com@APEX_OWNER_EMAIL=OWNER_EMAIL'
```

백그라운드 스케줄러가 요청 사이에도 실행되려면 최소 인스턴스와 인스턴스 기반 CPU 설정이 필요합니다. 브라우저에서 대시보드를 이용할 수 있도록 기존 Cloud Run 접근 정책을 확인하고 Firebase Authentication의 승인된 도메인에 서비스 주소를 추가하세요.

[PC 숏폼 워커 실행 가이드](pc-worker/README_PC_WORKER.md)
