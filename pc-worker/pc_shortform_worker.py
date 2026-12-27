#!/usr/bin/env python3
"""
APEX CPA PC 로컬 숏폼 MP4 + 로컬 Ollama(RTX 4060 Ti / 32GB RAM) 고도화 워커
- 그래픽 카드뉴스 배경 + 애니메이션 진행바 + 대형 헤드라인 + AI 성우 + 자막 합성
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
import textwrap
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


def find_font_path() -> str | None:
    candidates = [
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Bold.ttc",
        "/usr/share/fonts/truetype/noto/NotoSansCJK-Bold.ttc",
        "C:/Windows/Fonts/malgunbd.ttf",
        "C:/Windows/Fonts/malgun.ttf",
        "/System/Library/Fonts/AppleSDGothicNeo.ttc",
    ]
    for path in candidates:
        if pathlib.Path(path).exists():
            return path
    return None


def generate_visual_poster(
    out_png: pathlib.Path,
    title: str,
    category: str,
    payout: int,
    is_korean: bool,
) -> bool:
    """Pillow로 1080x1920 세로형 고화질 쇼츠 카드 배경 PNG 생성"""
    try:
        from PIL import Image, ImageDraw, ImageFont
    except ImportError:
        return False

    W, H = 1080, 1920
    img = Image.new("RGB", (W, H), "#0b1120")
    draw = ImageDraw.Draw(img)

    # 세로 그라데이션 배경
    for y in range(H):
        t = y / H
        r = int(11 + t * 18)
        g = int(17 + t * 24)
        b = int(34 + t * 44)
        draw.line([(0, y), (W, y)], fill=(r, g, b))

    # 상/하단 장식 글로우 원형 배지
    draw.ellipse([680, -140, 1220, 400], fill="#172554")
    draw.ellipse([-180, 1460, 380, 2020], fill="#064e3b")

    font_path = find_font_path()
    def load_font(sz: int):
        if font_path:
            return ImageFont.truetype(font_path, sz)
        return ImageFont.load_default()

    f_badge = load_font(34)
    f_title = load_font(68)
    f_card_h = load_font(42)
    f_card_b = load_font(34)
    f_cta = load_font(38)

    # 1. 상단 카테고리 필
    badge_text = f"{category} · 핵심 요약" if is_korean else f"{category} · Top Pick"
    draw.rounded_rectangle([80, 170, 520, 244], radius=37, fill="#2563eb")
    draw.text((300, 207), badge_text, font=f_badge, fill="#ffffff", anchor="mm")

    # 2. 대형 제목
    wrapped = textwrap.wrap(title, width=14 if is_korean else 22)[:3]
    y_cursor = 320
    for line in wrapped:
        draw.text((84, y_cursor), line, font=f_title, fill="#f8fafc")
        y_cursor += 92

    # 3. 중앙 글래스 정보 카드
    card_top, card_bot = 540, 980
    draw.rounded_rectangle([80, card_top, 1000, card_bot], radius=36, fill="#162033", outline="#334155", width=3)
    draw.rounded_rectangle([120, card_top + 42, 410, card_top + 100], radius=16, fill="#059669")
    badge2 = "오늘의 체크포인트" if is_korean else "Key Highlights"
    draw.text((265, card_top + 71), badge2, font=f_card_b, fill="#ffffff", anchor="mm")

    bullets = (
        [
            "1. 핵심 혜택 & 조건 10초 요약",
            "2. 실시간 비교 후 최적 선택",
            f"3. 제휴 혜택 / 기준단가 ₩{payout:,}",
        ]
        if is_korean
        else [
            "1. Key benefits in 15 seconds",
            "2. Side-by-side value check",
            "3. Official link in pinned comment",
        ]
    )
    by = card_top + 150
    for b_line in bullets:
        draw.text((125, by), b_line, font=f_card_h, fill="#e2e8f0")
        by += 86

    # 4. 하단 고정댓글 CTA 박스 (YouTube/Reels UI 피해서 1620~1730 배치)
    cta_text = "고정댓글 링크에서 지금 바로 확인하세요" if is_korean else "Check the pinned comment link now"
    draw.rounded_rectangle([90, 1600, 990, 1710], radius=28, fill="#1d4ed8", outline="#60a5fa", width=2)
    draw.text((540, 1655), cta_text, font=f_cta, fill="#ffffff", anchor="mm")

    img.save(out_png)
    return True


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
    category = str(bundle.get("category", "추천"))
    payout = int(bundle.get("payout", 10000) or 10000)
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

    bg_png = OUTPUT_DIR / f"{cid}_bg.png"
    has_bg = generate_visual_poster(bg_png, title, category, payout, is_korean)

    mp3_path = OUTPUT_DIR / f"{cid}_voice.mp3"
    has_tts = generate_tts_mp3(script, mp3_path, is_korean)

    mp4_path = OUTPUT_DIR / f"{cid}_shorts.mp4"
    srt_escaped = escape_subtitles_filter(srt_path)
    vcodec = "h264_nvenc" if has_nvenc_gpu() else "libx264"
    print(f"[FFmpeg 인코더] {vcodec} ({'RTX GPU 가속' if vcodec == 'h264_nvenc' else 'CPU'})")

    video_inputs = ["-loop", "1", "-t", "16", "-i", str(bg_png)] if has_bg else ["-f", "lavfi", "-i", "color=c=#0f172a:s=1080x1920:d=15"]
    audio_inputs = ["-i", str(mp3_path)] if has_tts else ["-f", "lavfi", "-i", "anullsrc=r=44100:cl=stereo"]
    duration_flags = ["-shortest"] if has_tts else ["-t", "15"]

    # 진행바 애니메이션 + 중앙 하단 고대비 자막
    vf_filter = (
        f"drawbox=x=0:y=0:w='min(iw,iw*t/15)':h=14:color=#10b981@0.95:t=fill,"
        f"subtitles='{srt_escaped}':force_style='Fontsize=18,Bold=1,PrimaryColour=&H00FFFFFF,BackColour=&HAA000000,BorderStyle=4,Outline=0,Shadow=0,Alignment=2,MarginV=68'"
    )

    cmd = [
        "ffmpeg",
        "-y",
        *video_inputs,
        *audio_inputs,
        "-vf",
        vf_filter,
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


def maybe_upload_youtube(bundle: dict, mp4_path: pathlib.Path) -> dict:
    if os.environ.get("APEX_AUTO_YOUTUBE", "1") == "0":
        return {"skipped": "APEX_AUTO_YOUTUBE=0"}
    uploader = pathlib.Path(__file__).with_name("youtube_uploader.py")
    has_secrets = pathlib.Path("client_secrets.json").exists() or any(pathlib.Path(".").glob("yt_token_*.json"))
    if not uploader.exists() or not has_secrets:
        return {"skipped": "youtube credentials not configured"}

    title = f"{bundle.get('title', '핵심 특가 비교')} #Shorts"
    copy = bundle.get("copy_draft", "")
    url = bundle.get("tracking_url", "")
    desc = f"{copy}\n\n👉 {url}\n※ 제휴마케팅 수수료가 지급될 수 있습니다."
    privacy = os.environ.get("APEX_YOUTUBE_PRIVACY", "public")
    account = str(bundle.get("youtube_account") or os.environ.get("APEX_YOUTUBE_ACCOUNT", "default"))
    cmd = [
        sys.executable,
        str(uploader),
        "--file",
        str(mp4_path),
        "--title",
        title,
        "--desc",
        desc,
        "--privacy",
        privacy,
        "--account",
        account,
    ]
    res = subprocess.run(cmd, capture_output=True, text=True)
    if res.returncode == 0:
        print(res.stdout.strip())
        return {"ok": True, "account": account}
    print(f"[YouTube 업로드 건너뜀/실패] {res.stderr.strip()}")
    return {"ok": False, "error": res.stderr.strip()[:200]}


def extract_auth_token(headers) -> str:
    auth = headers.get("Authorization", "")
    if auth.lower().startswith("bearer "):
        return auth[7:].strip()
    return headers.get("X-Apex-Token", "").strip()


class WebhookHandler(BaseHTTPRequestHandler):
    def do_POST(self):
        if WEBHOOK_TOKEN:
            incoming = extract_auth_token(self.headers)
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
            yt = maybe_upload_youtube(bundle, out)
            self.send_response(200)
            self.end_headers()
            self.wfile.write(json.dumps({"ok": True, "mp4": str(out), "youtube": yt}).encode("utf-8"))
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
