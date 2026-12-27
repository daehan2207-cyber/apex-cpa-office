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

## AI 수익 포트폴리오

포트폴리오 모드는 제휴망에서 확정한 수수료와 시트에 등록한 발행 비용을 비교해 다음 캠페인을 배정합니다. 기존 자동 수집과 발행 한도를 사용하며, 실험별 비교 기준을 유지하기 위해 Telegram 또는 공개 WordPress 중 한 채널에 발행합니다.

### 설정

- 서버에 Gemini API 키 `GEMINI_API_KEY`와 정산 수신용 `APEX_POSTBACK_TOKEN`을 등록합니다. 포스트백 토큰은 공백 없는 ASCII 32자 이상이며, 두 값 모두 운영에서는 Secret Manager로 관리합니다. Gemini 기본 모델은 `gemini-2.5-flash`입니다. Google 프로젝트가 사용할 수 있는 모델을 `APEX_GEMINI_MODEL`로 지정할 수 있습니다.
- 기존 시트에 **승인 근거**, **제휴망 추적 파라미터**, **발행 비용(원)** 열을 순서대로 추가합니다. 승인 근거에 공식 오퍼에서 확인한 사실 2~6개를 `|`로 구분합니다. 발행 비용이 실제로 없으면 `0`을 입력합니다.
- 제휴망이 고유 추적 값을 돌려주는 파라미터를 사용합니다. 아래의 `aff_sub`는 예시이며 연동 네트워크에 맞춰 바꿉니다. 기존 URL에 해당 파라미터 값이 들어있으면 실험 후보에서 제외됩니다. 이 파라미터 추가를 허용하는 제휴 URL만 시트에 등록합니다.
- 대시보드에서 채널, Gemini 호출 한도와 일일 발행 비용 한도를 저장한 뒤 포트폴리오와 자동 수집을 켭니다. 비용 한도의 초기값은 0원이고, Gemini 호출 한도의 초기값은 한국 시간 하루 3회입니다. 실험 모드는 기본값이 꺼져 있습니다.

```csv
상품명,카테고리,단가,제휴링크URL,승인근거,추적파라미터,발행비용원
예시 서비스,구독,10000,https://offers.example.com/offer?ref=partner,월 단위 신청 가능|모바일 웹 지원,aff_sub,0
```

### Gemini와 APEX가 나누어 맡는 일

APEX가 조건 체크, 사용 상황, 적합성 중 하나를 배정합니다. Gemini에는 카테고리, 배정된 각도와 승인 근거만 보내며, 사실 번호의 순서와 마무리 형식을 받습니다. APEX가 해당 근거를 그대로 넣고 제휴 고지를 첫 줄에 붙입니다. 모델이 다른 내용을 반환하거나 응답이 없으면 검증된 기본 형식으로 원고를 만듭니다. 응답 오류와 일시 중단 중에도 이미 예약한 Gemini 호출을 같은 캠페인에서 다시 사용하지 않습니다.

정산 신호가 들어오면 최근 90일 이내의 같은 카테고리·채널·각도에서 발행 후 7일 지난 캠페인을 비교합니다. 초기에는 각도를 고르게 탐색하고, 데이터가 쌓이면 발행 자리 4개 중 1개는 계속 탐색에 사용합니다. 표본이 작은 그룹의 점수는 0에 가깝게 보정합니다. 성숙 캠페인 4건 이상에서 순기여액이 음수인 각도는 해당 카테고리·채널의 신규 배정에서 제외합니다. 옵션을 켜면 같은 오퍼의 첫 전송이 확인된 지 7일 뒤 각도가 다른 소재를 한 건까지 추가로 시험합니다. 최근 30일 동안 정산 신호가 없으면 탐색 모드로 돌아갑니다.

순기여액은 **승인된 수수료 − 시트에 등록한 발행 비용**입니다. 시트에 포함되지 않은 모델 사용료, 인건비, 세금 등은 차감되지 않습니다. 기여액은 캠페인 단위 성과를 비교하는 데 쓰며, 무작위 대조 실험의 인과 효과를 추정하는 지표는 아닙니다.

### 제휴망 정산 연동

제휴망 또는 내부 중계기가 APEX의 `POST /api/portfolio/postback`으로 JSON을 보냅니다. 네트워크 자체에 이 JSON과 인증 헤더를 생성하는 기능이 없다면 중계기에서 변환합니다. 브라우저 방문에는 이 엔드포인트를 사용하지 않습니다.

```http
Authorization: Bearer <APEX_POSTBACK_TOKEN>
Content-Type: application/json
```

```json
{
  "transaction_id": "network-order-833",
  "revision": 1,
  "sub_id": "apex_cp-101",
  "outcome": "approved",
  "amount_krw": 10000
}
```

- `transaction_id`는 네트워크 이름과 주문 식별자를 결합해 서비스 안에서 고유하게 유지합니다. `sub_id`에는 제휴망이 돌려준 추적 값을 그대로 사용합니다.
- `outcome`은 `pending`, `approved`, `reversed` 중 하나입니다. 금액 또는 상태가 바뀌면 같은 거래 ID에 더 높은 정수 `revision`을 보냅니다. 취소는 `reversed`로 보냅니다. 보류와 취소 금액은 승인 수수료에 포함하지 않습니다.
- 적용, 동일 이벤트 재수신, 오래된 이벤트에는 각각 `"applied"`, `"duplicate"`, `"stale"`로 응답합니다. 같은 버전의 내용이나 귀속 캠페인이 바뀌면 HTTP 409를 반환합니다.
