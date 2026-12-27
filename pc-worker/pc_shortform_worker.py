#!/usr/bin/env python3
"""Render a dashboard bundle to a vertical MP4 from a file or an authenticated webhook."""

import argparse
import hmac
import json
import os
import pathlib
import re
import subprocess
import sys
from http.server import BaseHTTPRequestHandler, HTTPServer


OUTPUT_DIR = pathlib.Path("output")
CAMPAIGN_ID = re.compile(r"CP-[0-9]{1,20}")
MAX_BODY = 256 * 1024
VIDEO_SECONDS = 15


def campaign_id(bundle: dict) -> str:
    if not isinstance(bundle, dict):
        raise ValueError("번들은 JSON 객체여야 합니다.")
    value = bundle.get("campaign_id")
    if not isinstance(value, str) or not CAMPAIGN_ID.fullmatch(value):
        raise ValueError("캠페인 ID 형식이 올바르지 않습니다.")
    for field, limit in {
        "title": 500,
        "copy_draft": 8000,
        "tracking_url": 4096,
        "shortform_script": 4000,
        "srt_subtitles": 8000,
        "card_svg": 64 * 1024,
    }.items():
        text = bundle.get(field, "")
        if not isinstance(text, str) or len(text) > limit:
            raise ValueError(f"{field} 값의 형식 또는 길이를 확인하세요.")
    return value


def generate_tts_mp3(text: str, output: pathlib.Path) -> bool:
    clean_text = re.sub(r"^\[[^\]\n]+\]\s*", "", text, flags=re.MULTILINE)
    clean_text = " ".join(clean_text.split())
    try:
        subprocess.run(
            [
                sys.executable, "-m", "edge_tts", "--voice", "ko-KR-SunHiNeural",
                "--text", clean_text, "--write-media", str(output),
            ],
            check=True,
            capture_output=True,
            timeout=30,
        )
        return output.is_file() and output.stat().st_size > 0
    except (OSError, subprocess.SubprocessError):
        print("[안내] TTS를 생성할 수 없어 무음 트랙을 사용합니다.")
        return False


def audio_filter(mp3: pathlib.Path) -> str:
    duration = subprocess.run(
        ["ffprobe", "-v", "error", "-show_entries", "format=duration",
         "-of", "default=noprint_wrappers=1:nokey=1", str(mp3)],
        check=True, capture_output=True, text=True, timeout=5,
    )
    tempo = float(duration.stdout.strip()) / (VIDEO_SECONDS - 0.2)
    filters = []
    while tempo > 2:
        filters.append("atempo=2")
        tempo /= 2
    if tempo > 1:
        filters.append(f"atempo={tempo:.4f}")
    return ",".join([*filters, "apad"])


def render_shortform_mp4(bundle: dict) -> pathlib.Path:
    cid = campaign_id(bundle)
    OUTPUT_DIR.mkdir(parents=True, exist_ok=True)
    title = bundle.get("title", "CPA 특가 안내")
    script = bundle.get("shortform_script", title)
    srt_text = bundle.get("srt_subtitles", "")
    copy_draft = bundle.get("copy_draft", "")
    tracking_url = bundle.get("tracking_url", "")
    card_svg = bundle.get("card_svg", "")

    if card_svg:
        (OUTPUT_DIR / f"{cid}_card.svg").write_text(card_svg, encoding="utf-8")

    srt_path = OUTPUT_DIR / f"{cid}_subtitles.srt"
    srt_path.write_text(srt_text, encoding="utf-8")
    info_path = OUTPUT_DIR / f"{cid}_upload_info.txt"
    info_path.write_text(
        f"제목: {title}\n\n본문:\n{copy_draft}\n\n제휴 링크(고정댓글):\n{tracking_url}\n\n대본:\n{script}\n",
        encoding="utf-8",
    )

    mp3_path = OUTPUT_DIR / f"{cid}_voice.mp3"
    mp3_path.unlink(missing_ok=True)
    has_tts = generate_tts_mp3(script, mp3_path)
    audio = ["-f", "lavfi", "-i", "anullsrc=r=44100:cl=stereo"]
    filters = []
    if has_tts:
        audio = ["-i", str(mp3_path)]
        filters = ["-af", audio_filter(mp3_path)]
    if srt_text.strip():
        srt_escaped = str(srt_path).replace("\\", "/").replace(":", "\\:")
        filters += [
            "-vf",
            f"subtitles='{srt_escaped}':force_style='Fontsize=20,PrimaryColour=&H00FFFFFF,OutlineColour=&H00000000,BorderStyle=3,Alignment=2,MarginV=180'",
        ]
    mp4_path = OUTPUT_DIR / f"{cid}_shorts.mp4"
    temporary = OUTPUT_DIR / f"{cid}_shorts.tmp.mp4"
    command = [
        "ffmpeg", "-hide_banner", "-loglevel", "error", "-nostdin", "-y", "-f", "lavfi", "-i",
        f"color=c=#0f172a:s=1080x1920:r=25:d={VIDEO_SECONDS}", *audio, *filters,
        "-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac",
        "-t", str(VIDEO_SECONDS), str(temporary),
    ]
    try:
        print(f"[렌더링 시작] {cid} -> {mp4_path}")
        subprocess.run(command, check=True, timeout=120)
        temporary.replace(mp4_path)
    finally:
        temporary.unlink(missing_ok=True)
    print(f"[완료] 영상: {mp4_path} | 업로드 정보: {info_path}")
    return mp4_path


class WebhookServer(HTTPServer):
    def __init__(self, address: tuple, token: str):
        super().__init__(address, WebhookHandler)
        self.authorization = f"Bearer {token}".encode("utf-8")


class WebhookHandler(BaseHTTPRequestHandler):
    def reply(self, status: int, **payload):
        body = json.dumps(payload, ensure_ascii=False).encode("utf-8")
        self.send_response(status)
        self.send_header("Content-Type", "application/json; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_POST(self):
        if self.path not in ("/", "/webhook/cpa"):
            self.reply(404, ok=False)
            return
        authorization = self.headers.get("Authorization", "").encode("utf-8")
        if not hmac.compare_digest(authorization, self.server.authorization):
            self.reply(401, ok=False)
            return
        try:
            length = int(self.headers.get("Content-Length", ""))
            if length <= 0:
                raise ValueError()
        except ValueError:
            self.reply(400, ok=False, error="유효한 Content-Length가 필요합니다.")
            return
        if length > MAX_BODY:
            self.reply(413, ok=False)
            return
        self.connection.settimeout(10)
        try:
            bundle = json.loads(self.rfile.read(length))
            if isinstance(bundle, dict) and bundle.get("kind") == "test":
                self.reply(200, ok=True, kind="test")
                return
            cid = campaign_id(bundle)
        except TimeoutError:
            self.reply(408, ok=False)
            return
        except (UnicodeError, ValueError):
            self.reply(400, ok=False, error="숏폼 번들 형식을 확인하세요.")
            return

        try:
            mp4 = OUTPUT_DIR / f"{cid}_shorts.mp4"
            if not mp4.is_file() or mp4.stat().st_size == 0:
                mp4 = render_shortform_mp4(bundle)
        except (OSError, ValueError, subprocess.SubprocessError) as error:
            print(f"[오류] {cid} 렌더링 실패: {type(error).__name__}", file=sys.stderr)
            self.reply(500, ok=False, error="영상 렌더링 실패")
            return
        self.reply(200, ok=True, mp4=str(mp4))


def main():
    parser = argparse.ArgumentParser(description="APEX CPA PC 숏폼 렌더링 워커")
    parser.add_argument("--file", help="웹에서 다운받은 *_bundle.json 파일 경로")
    parser.add_argument("--port", type=int, default=8787, help="Webhook 수신 포트 (기본 8787)")
    args = parser.parse_args()
    if args.file:
        bundle = json.loads(pathlib.Path(args.file).read_text(encoding="utf-8"))
        render_shortform_mp4(bundle)
        return
    token = os.environ.get("APEX_WEBHOOK_TOKEN", "").strip()
    if len(token) < 32 or not token.isascii() or any(char.isspace() for char in token):
        parser.error("웹훅 모드에는 32자 이상의 공백 없는 APEX_WEBHOOK_TOKEN이 필요합니다.")
    with WebhookServer(("127.0.0.1", args.port), token) as server:
        print(f"APEX CPA PC 숏폼 워커 대기 중: http://127.0.0.1:{args.port}/webhook/cpa")
        server.serve_forever()


if __name__ == "__main__":
    main()
