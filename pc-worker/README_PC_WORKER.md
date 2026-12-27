# APEX CPA PC 로컬 숏폼 MP4 자동 제작 가이드 (추가 비용 0원)

이 스크립트는 사용자님 PC의 CPU/GPU와 무료 음성합성(`edge-tts`) + `FFmpeg`를 이용해 **유튜브 쇼츠 / 인스타 릴스 / 틱톡용 세로형(1080x1920) MP4 영상**을 자동으로 만들어 줍니다.

## 1. PC에 1회 설치할 것
1. **Python 3** 및 **FFmpeg** 설치 (`winget install Gyan.FFmpeg` 또는 ffmpeg.org)
2. 무료 한국어 TTS 설치:
   ```bash
   pip install edge-tts
   ```

## 2. 초간단 사용법 (파일 다운 후 1초 만에 영상 생성)
1. 웹 앱(`🛡️ 검수·미디어·발행 데스크`)에서 **`🎬 PC 숏폼 번들`** 버튼을 눌러 `CP-101_bundle.json` 파일을 다운로드합니다.
2. PC 터미널에서 실행합니다:
   ```bash
   python pc_shortform_worker.py --file CP-101_bundle.json
   ```
3. `output/` 폴더 안에 아래 파일들이 즉시 생성됩니다:
   - `CP-101_shorts.mp4` (자막 + 한국어 음성 포함된 15초 세로형 쇼츠 영상)
   - `CP-101_upload_info.txt` (유튜브/릴스 업로드용 제목, 본문, 고정댓글 제휴 링크)
   - `CP-101_card.svg` (썸네일 카드뉴스)

## 3. 완전 자동 연동 (Cloud Run → 내 PC 자동 전송)
1. PC에서 워커 서버 실행:
   ```bash
   python pc_shortform_worker.py --port 8787
   ```
2. Cloudflare Tunnel (`cloudflared tunnel --url http://localhost:8787`)로 발급된 주소를 웹 앱 **`📡 실발행 채널 설정` → `3. 범용 Webhook 연동`**에 입력하면, 검수 통과 즉시 PC의 `output/` 폴더에 영상이 자동 생성됩니다!
