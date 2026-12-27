# PC 숏폼 워커

웹에서 내려받은 번들이나 인증된 HTTPS 웹훅의 작업을 받아 MP4를 렌더링합니다. 영상은 `output/`에 저장됩니다.

## 설치 및 로컬 파일 변환

Python 3.9 이상, FFmpeg와 FFprobe가 필요합니다. Windows에서는 `winget install Gyan.FFmpeg`로 설치할 수 있습니다. 한국어 음성은 `python -m pip install edge-tts`로 설치합니다.

```bash
python pc_shortform_worker.py --file CP-101_bundle.json
```

워커는 1080×1920 세로형 15초 MP4, 업로드용 텍스트와 썸네일 SVG를 저장합니다. TTS 연결에 실패하면 자막이 있는 무음 영상으로 생성합니다.

## Cloud Run 자동 연동

1. 32자 이상의 공백 없는 무작위 토큰을 만들고 Cloud Run과 워커에 같은 값으로 `APEX_WEBHOOK_TOKEN`을 설정합니다. 토큰을 저장소에 올리지 마세요.
2. 토큰을 설정한 터미널에서 `python pc_shortform_worker.py --port 8787`을 실행합니다. 워커는 해당 PC의 루프백 주소에서만 대기합니다.
3. 재시작 후에도 주소가 유지되는 HTTPS 터널을 `http://127.0.0.1:8787`에 연결합니다. 대시보드의 Webhook URL에 터널의 `/webhook/cpa` 주소를 저장합니다.
4. 대시보드에서 연결을 테스트합니다. 연결 테스트 요청에는 응답만 반환합니다. 실제 캠페인 요청은 렌더링이 끝난 뒤 성공 응답을 반환하며, 같은 캠페인의 완성 영상이 있으면 기존 파일을 반환합니다.

렌더링 완료까지 PC와 터널을 켜두세요. 생성 파일과 업로드용 문구는 사용자가 검토한 뒤 각 플랫폼에 올릴 수 있습니다.
