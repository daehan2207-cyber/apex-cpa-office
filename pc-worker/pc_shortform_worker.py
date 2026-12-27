#!/usr/bin/env python3
"""
APEX CPA PC 로컬 숏폼 MP4 자동 렌더링 워커
- 사용법 1 (단건 파일 변환): python pc_shortform_worker.py --file CP-101_bundle.json
- 사용법 2 (Webhook 서버):  python pc_shortform_worker.py --port 8787
"""

import argparse
import json
import os
import pathlib
import subprocess
import sys
from http.server import BaseHTTPRequestHandler, HTTPServer


OUTPUT_DIR = pathlib.Path("output")


def ensure_dir():
    OUTPUT_DIR.mkdir(parents=True, exist_ok=True)


def generate_tts_mp3(text: str, out_mp3: pathlib.Path) -> bool:
    """무료 Microsoft Edge TTS(한국어 여성 음성)로 MP3 생성"""
    clean_text = text.replace("\n", " ").strip()
    try:
        subprocess.run(
            [
                sys.executable,
                "-m",
                "edge_tts",
                "--voice",
                "ko-KR-SunHiNeural",
                "--text",
                clean_text,
                "--write-media",
                str(out_mp3),
            ],
            check=True,
            capture_output=True,
        )
        return out_mp3.exists() and out_mp3.stat().st_size > 0
    except Exception as exc:
        print(f"[안내] edge-tts 미설치 또는 오류({exc}) -> 무음 15초 트랙으로 대체합니다.")
        return False


def render_shortform_mp4(bundle: dict) -> pathlib.Path:
    ensure_dir()
    cid = bundle.get("campaign_id", "CP-000")
    title = bundle.get("title", "CPA 특가 안내")
    script = bundle.get("shortform_script", title)
    srt_text = bundle.get("srt_subtitles", "")
    copy_draft = bundle.get("copy_draft", "")
    tracking_url = bundle.get("tracking_url", "")
    card_svg = bundle.get("card_svg", "")

    # 1. 텍스트/카드뉴스/자막 파일 저장
    if card_svg:
        (OUTPUT_DIR / f"{cid}_card.svg").write_text(card_svg, encoding="utf-8")

    srt_path = OUTPUT_DIR / f"{cid}_subtitles.srt"
    srt_path.write_text(srt_text, encoding="utf-8")

    info_path = OUTPUT_DIR / f"{cid}_upload_info.txt"
    info_path.write_text(
        f"제목: {title}\n\n본문:\n{copy_draft}\n\n제휴 링크(고정댓글):\n{tracking_url}\n\n대본:\n{script}\n",
        encoding="utf-8",
    )

    # 2. 무료 TTS 음성 생성
    mp3_path = OUTPUT_DIR / f"{cid}_voice.mp3"
    has_tts = generate_tts_mp3(script, mp3_path)

    # 3. FFmpeg로 1080x1920 세로형 쇼츠/릴스 MP4 합성
    mp4_path = OUTPUT_DIR / f"{cid}_shorts.mp4"
    srt_escaped = str(srt_path).replace("\\", "/").replace(":", "\\:")

    if has_tts:
        cmd = [
            "ffmpeg",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "color=c=#0f172a:s=1080x1920:d=15",
            "-i",
            str(mp3_path),
            "-vf",
            f"subtitles='{srt_escaped}':force_style='Fontsize=20,PrimaryColour=&H00FFFFFF,OutlineColour=&H00000000,BorderStyle=3,Alignment=2,MarginV=180'",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-shortest",
            str(mp4_path),
        ]
    else:
        cmd = [
            "ffmpeg",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "color=c=#0f172a:s=1080x1920:d=15",
            "-f",
            "lavfi",
            "-i",
            "anullsrc=r=44100:cl=stereo",
            "-vf",
            f"subtitles='{srt_escaped}':force_style='Fontsize=20,PrimaryColour=&H00FFFFFF,OutlineColour=&H00000000,BorderStyle=3,Alignment=2,MarginV=180'",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-t",
            "15",
            str(mp4_path),
        ]

    print(f"[렌더링 시작] {cid} -> {mp4_path}")
    subprocess.run(cmd, check=True)
    print(f"[완료] 영상: {mp4_path} | 업로드 정보: {info_path}")
    return mp4_path


class WebhookHandler(BaseHTTPRequestHandler):
    def do_POST(self):
        length = int(self.headers.get("Content-Length", "0"))
        raw = self.rfile.read(length)
        try:
            bundle = json.loads(raw.decode("utf-8"))
            out = render_shortform_mp4(bundle)
            self.send_response(200)
            self.end_headers()
            self.wfile.write(json.dumps({"ok": True, "mp4": str(out)}).encode("utf-8"))
        except Exception as exc:
            self.send_response(500)
            self.end_headers()
            self.wfile.write(json.dumps({"ok": False, "error": str(exc)}).encode("utf-8"))


def main():
    parser = argparse.ArgumentParser(description="APEX CPA PC 숏폼 렌더링 워커")
    parser.add_argument("--file", help="웹에서 다운받은 *_bundle.json 파일 경로")
    parser.add_argument("--port", type=int, default=8787, help="Webhook 수신 포트 (기본 8787)")
    args = parser.parse_args()

    if args.file:
        bundle = json.loads(pathlib.Path(args.file).read_text(encoding="utf-8"))
        render_shortform_mp4(bundle)
        return

    server = HTTPServer(("0.0.0.0", args.port), WebhookHandler)
    print(f"APEX CPA PC 숏폼 워커 대기 중: http://127.0.0.1:{args.port}")
    server.serve_forever()


if __name__ == "__main__":
    main()
