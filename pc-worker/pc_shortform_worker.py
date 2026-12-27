#!/usr/bin/env python3
"""
APEX CPA PC 로컬 숏폼 MP4 + 로컬 Ollama(RTX 4060 Ti / 32GB RAM) 자동 워커
- 사용법 1 (단건 변환):    python pc_shortform_worker.py --file CP-101_bundle.json
- 사용법 2 (Webhook 서버): python pc_shortform_worker.py --port 8787
"""

import argparse
import hmac
import json
import os
import pathlib
import re
import subprocess
import sys
import urllib.request
from http.server import BaseHTTPRequestHandler, HTTPServer

OUTPUT_DIR = pathlib.Path("output")
OLLAMA_URL = os.environ.get("OLLAMA_URL", "http://127.0.0.1:11434/api/generate")
OLLAMA_MODEL = os.environ.get("OLLAMA_MODEL", "qwen2.5:7b")
WEBHOOK_TOKEN = os.environ.get("APEX_WEBHOOK_TOKEN", "")
SAFE_ID_RE = re.compile(r"^[A-Za-z0-9_-]{1,64}$")


def safe_campaign_id(raw_id: str) -> str:
    if SAFE_ID_RE.match(raw_id):
        return raw_id
    cleaned = re.sub(r"[^A-Za-z0-9_-]", "", raw_id)[:32]
    return cleaned or "CP-000"


def has_nvenc_gpu() -> bool:
    """RTX 4060 Ti 등 NVIDIA NVENC 하드웨어 인코더 실제 가용 여부 테스트"""
    try:
        res = subprocess.run(
            [
                "ffmpeg",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "color=c=black:s=256x256:d=0.1",
                "-c:v",
                "h264_nvenc",
                "-f",
                "null",
                "-",
            ],
            capture_output=True,
        )
        return res.returncode == 0
    except Exception:
        return False


def enhance_with_local_ollama(title: str, script: str) -> str:
    """PC에 Ollama가 실행 중이면 API 비용 0원으로 숏폼 대본을 다듬음"""
    prompt = (
        f"Rewrite this 15-second short-form video hook & script to maximize viewer retention "
        f"(keep the same language as the title, concise 3 lines, no exaggerated claims):\n"
        f"Title: {title}\nOriginal:\n{script}"
    )
    payload = json.dumps({
        "model": OLLAMA_MODEL,
        "prompt": prompt,
        "stream": False,
    }).encode("utf-8")
    req = urllib.request.Request(
        OLLAMA_URL,
        data=payload,
        headers={"Content-Type": "application/json"},
        method="POST",
    )
    try:
        with urllib.request.urlopen(req, timeout=8) as resp:
            data = json.loads(resp.read().decode("utf-8"))
            text = (data.get("response") or "").strip()
            if text:
                print(f"[Ollama 로컬 GPU] {OLLAMA_MODEL}로 대본 고도화 완료 (비용 0원)")
                return text
    except Exception:
        pass
    return script


def generate_tts_mp3(text: str, out_mp3: pathlib.Path, is_korean: bool) -> bool:
    voice = "ko-KR-SunHiNeural" if is_korean else "en-US-AriaNeural"
    clean_text = text.replace("\n", " ").strip()
    try:
        subprocess.run(
            [
                sys.executable,
                "-m",
                "edge_tts",
                "--voice",
                voice,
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
        print(f"[안내] edge-tts 미설치 또는 오류({exc}) -> 무음 트랙 사용")
        return False


def escape_subtitles_filter(path: pathlib.Path) -> str:
    s = str(path.resolve()).replace("\\", "/")
    s = s.replace(":", "\\:").replace("'", "\\'")
    return s


def render_shortform_mp4(bundle: dict) -> pathlib.Path:
    OUTPUT_DIR.mkdir(parents=True, exist_ok=True)
    cid = safe_campaign_id(str(bundle.get("campaign_id", "CP-000")))
    title = str(bundle.get("title", "CPA Offer"))
    raw_script = str(bundle.get("shortform_script", title))
    script = enhance_with_local_ollama(title, raw_script)
    srt_text = str(bundle.get("srt_subtitles", ""))
    copy_draft = str(bundle.get("copy_draft", ""))
    tracking_url = str(bundle.get("tracking_url", ""))
    card_svg = str(bundle.get("card_svg", ""))
    is_korean = any("\uac00" <= ch <= "\ud7a3" for ch in title)

    if card_svg:
        (OUTPUT_DIR / f"{cid}_card.svg").write_text(card_svg, encoding="utf-8")

    srt_path = OUTPUT_DIR / f"{cid}_subtitles.srt"
    srt_path.write_text(srt_text, encoding="utf-8")

    info_path = OUTPUT_DIR / f"{cid}_upload_info.txt"
    info_path.write_text(
        f"Title: {title}\n\nPost:\n{copy_draft}\n\nAffiliate Link:\n{tracking_url}\n\nScript:\n{script}\n",
        encoding="utf-8",
    )

    mp3_path = OUTPUT_DIR / f"{cid}_voice.mp3"
    has_tts = generate_tts_mp3(script, mp3_path, is_korean)

    mp4_path = OUTPUT_DIR / f"{cid}_shorts.mp4"
    srt_escaped = escape_subtitles_filter(srt_path)
    vcodec = "h264_nvenc" if has_nvenc_gpu() else "libx264"
    print(f"[FFmpeg 인코더] {vcodec} ({'RTX GPU 가속' if vcodec == 'h264_nvenc' else 'CPU'})")

    audio_inputs = ["-i", str(mp3_path)] if has_tts else ["-f", "lavfi", "-i", "anullsrc=r=44100:cl=stereo"]
    duration_flags = ["-shortest"] if has_tts else ["-t", "15"]

    cmd = [
        "ffmpeg",
        "-y",
        "-f",
        "lavfi",
        "-i",
        "color=c=#0f172a:s=1080x1920:d=15",
        *audio_inputs,
        "-vf",
        f"subtitles='{srt_escaped}':force_style='Fontsize=20,PrimaryColour=&H00FFFFFF,OutlineColour=&H00000000,BorderStyle=3,Alignment=2,MarginV=180'",
        "-c:v",
        vcodec,
        "-pix_fmt",
        "yuv420p",
        "-c:a",
        "aac",
        *duration_flags,
        str(mp4_path),
    ]
    subprocess.run(cmd, check=True)
    print(f"[완료] 영상: {mp4_path} | 정보: {info_path}")
    return mp4_path


class WebhookHandler(BaseHTTPRequestHandler):
    def do_POST(self):
        if WEBHOOK_TOKEN:
            incoming = self.headers.get("X-Apex-Token", "")
            if not hmac.compare_digest(incoming, WEBHOOK_TOKEN):
                self.send_response(401)
                self.end_headers()
                return
        length = int(self.headers.get("Content-Length", "0"))
        if length > 2_000_000:
            self.send_response(413)
            self.end_headers()
            return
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
    parser = argparse.ArgumentParser(description="APEX CPA PC 숏폼 렌더링 워커 (RTX 4060 Ti + Ollama)")
    parser.add_argument("--file", help="웹에서 다운받은 *_bundle.json 파일 경로")
    parser.add_argument("--port", type=int, default=8787, help="Webhook 수신 포트 (기본 8787)")
    args = parser.parse_args()

    if args.file:
        bundle = json.loads(pathlib.Path(args.file).read_text(encoding="utf-8"))
        render_shortform_mp4(bundle)
        return

    server = HTTPServer(("127.0.0.1", args.port), WebhookHandler)
    print(f"APEX CPA PC 워커 대기 중 (RTX GPU / Ollama 지원): http://127.0.0.1:{args.port}")
    server.serve_forever()


if __name__ == "__main__":
    main()
