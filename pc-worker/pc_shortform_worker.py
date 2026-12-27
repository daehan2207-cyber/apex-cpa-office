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
COMFYUI_URL = os.environ.get("COMFYUI_URL", "http://127.0.0.1:8188").rstrip("/")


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
WAN_MODEL = os.environ.get("WAN_MODEL", "wan2.2_ti2v_5B_fp8_scaled.safetensors")
WAN_CLIP = os.environ.get("WAN_CLIP", "umt5_xxl_fp8_e4m3fn_scaled.safetensors")
WAN_VAE = os.environ.get("WAN_VAE", "wan2.2_vae.safetensors")
WAN_STEPS = int(os.environ.get("WAN_STEPS", "6"))
WAN_TIMEOUT = int(os.environ.get("WAN_TIMEOUT", "240"))


def is_comfyui_running() -> bool:
    try:
        with urllib.request.urlopen(f"{COMFYUI_URL}/system_stats", timeout=1.5) as resp:
            return resp.status == 200
    except Exception:
        return False


def generate_comfyui_wan_broll(
    title: str,
    category: str,
    out_video: pathlib.Path,
) -> bool:
    """로컬 ComfyUI(Wan 2.2)가 실행 중이면 5초 세로형 B-roll AI 영상을 무료 생성"""
    if os.environ.get("APEX_DISABLE_COMFYUI", "0") == "1" or not is_comfyui_running():
        return False

    import time
    import urllib.parse

    prompt_text = (
        f"Cinematic commercial product showcase video for {title} ({category}), "
        f"sleek modern studio lighting, smooth camera orbit, shallow depth of field, "
        f"high contrast dark navy and emerald rim light, photorealistic, 4k"
    )
    workflow = {
        "1": {
            "class_type": "CLIPLoader",
            "inputs": {"clip_name": WAN_CLIP, "type": "wan", "device": "default"},
        },
        "2": {
            "class_type": "CLIPTextEncode",
            "inputs": {"text": prompt_text, "clip": ["1", 0]},
        },
        "3": {
            "class_type": "CLIPTextEncode",
            "inputs": {"text": "blurry, distorted text, watermark, low quality, static", "clip": ["1", 0]},
        },
        "4": {
            "class_type": "UNETLoader",
            "inputs": {"unet_name": WAN_MODEL, "weight_dtype": "fp8_e4m3fn"},
        },
        "5": {
            "class_type": "VAELoader",
            "inputs": {"vae_name": WAN_VAE},
        },
        "6": {
            "class_type": "EmptyHunyuanLatentVideo",
            "inputs": {"width": 480, "height": 832, "length": 81, "batch_size": 1},
        },
        "7": {
            "class_type": "KSampler",
            "inputs": {
                "seed": int(time.time()) % 1000000,
                "steps": WAN_STEPS,
                "cfg": 1.0 if WAN_STEPS <= 8 else 5.0,
                "sampler_name": "euler",
                "scheduler": "simple",
                "denoise": 1.0,
                "model": ["4", 0],
                "positive": ["2", 0],
                "negative": ["3", 0],
                "latent_image": ["6", 0],
            },
        },
        "8": {
            "class_type": "VAEDecode",
            "inputs": {"samples": ["7", 0], "vae": ["5", 0]},
        },
        "9": {
            "class_type": "SaveAnimatedWEBP",
            "inputs": {
                "images": ["8", 0],
                "filename_prefix": "apex_wan22",
                "fps": 16.0,
                "lossless": False,
                "quality": 85,
                "method": "default",
            },
        },
    }
    try:
        req = urllib.request.Request(
            f"{COMFYUI_URL}/prompt",
            data=json.dumps({"prompt": workflow}).encode("utf-8"),
            headers={"Content-Type": "application/json"},
            method="POST",
        )
        with urllib.request.urlopen(req, timeout=10) as resp:
            prompt_id = json.loads(resp.read().decode("utf-8"))["prompt_id"]
        print(f"[Wan 2.2] ComfyUI AI 배경 영상 생성 시작 (prompt_id={prompt_id}, steps={WAN_STEPS})")

        deadline = time.time() + WAN_TIMEOUT
        while time.time() < deadline:
            time.sleep(3)
            with urllib.request.urlopen(f"{COMFYUI_URL}/history/{prompt_id}", timeout=5) as hresp:
                hist = json.loads(hresp.read().decode("utf-8"))
                if prompt_id in hist:
                    outputs = hist[prompt_id].get("outputs", {})
                    for node_out in outputs.values():
                        items = node_out.get("images") or node_out.get("videos") or node_out.get("gifs") or []
                        if items:
                            item = items[0]
                            qs = urllib.parse.urlencode({
                                "filename": item["filename"],
                                "subfolder": item.get("subfolder", ""),
                                "type": item.get("type", "output"),
                            })
                            with urllib.request.urlopen(f"{COMFYUI_URL}/view?{qs}", timeout=20) as vresp:
                                raw_path = out_video.with_suffix(".webp" if item["filename"].endswith(".webp") else ".mp4")
                                raw_path.write_bytes(vresp.read())
                            subprocess.run(
                                [
                                    "ffmpeg", "-y", "-i", str(raw_path),
                                    "-vf", "scale=1080:1920:force_original_aspect_ratio=increase,crop=1080:1920,eq=brightness=-0.12:contrast=1.08",
                                    "-c:v", "libx264", "-pix_fmt", "yuv420p", str(out_video),
                                ],
                                check=True,
                                capture_output=True,
                            )
                            print(f"[Wan 2.2] AI 배경 클립 생성 완료: {out_video}")
                            return True
    except Exception as exc:
        print(f"[Wan 2.2] ComfyUI 생성 건너뜀 -> 모션 그래픽 배경 사용 ({exc})")
    return False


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


def resolve_product_image(bundle: dict, out_img: pathlib.Path) -> bool:
    """번들의 image_path / image_url / 랜딩페이지 og:image에서 실제 제품 사진 확보"""
    from PIL import Image

    local_path = str(bundle.get("image_path") or "").strip()
    if local_path and pathlib.Path(local_path).exists():
        try:
            with Image.open(local_path) as im:
                im.convert("RGB").save(out_img, format="JPEG", quality=92)
            return True
        except Exception:
            pass

    candidates = []
    img_url = str(bundle.get("image_url") or "").strip()
    if img_url.startswith(("http://", "https://")):
        candidates.append(img_url)

    tracking_url = str(bundle.get("tracking_url") or "").strip()
    if tracking_url.startswith(("http://", "https://")) and "apex-cpa.kr" not in tracking_url:
        try:
            req = urllib.request.Request(tracking_url, headers={"User-Agent": "Mozilla/5.0"})
            html = urllib.request.urlopen(req, timeout=6).read(250_000).decode("utf-8", "ignore")
            for pat in [
                r'<meta[^>]+property=["\']og:image["\'][^>]+content=["\']([^"\']+)["\']',
                r'<meta[^>]+content=["\']([^"\']+)["\'][^>]+property=["\']og:image["\']',
                r'<meta[^>]+name=["\']twitter:image["\'][^>]+content=["\']([^"\']+)["\']',
            ]:
                m = re.search(pat, html, re.IGNORECASE)
                if m and m.group(1).startswith(("http://", "https://")):
                    candidates.append(m.group(1))
                    break
        except Exception:
            pass

    for url in candidates:
        try:
            req = urllib.request.Request(url, headers={"User-Agent": "Mozilla/5.0"})
            raw = urllib.request.urlopen(req, timeout=10).read(8_000_000)
            tmp = out_img.with_suffix(".dl")
            tmp.write_bytes(raw)
            with Image.open(tmp) as im:
                im.convert("RGB").save(out_img, format="JPEG", quality=92)
            tmp.unlink(missing_ok=True)
            print(f"[제품 이미지 확보] {url[:80]}")
            return True
        except Exception:
            continue
    return False


def generate_motion_backdrop(out_png: pathlib.Path, product_img: pathlib.Path | None = None) -> bool:
    """Ken Burns 카메라 줌/팬용 고해상도(1440x2560) 입체 배경 생성 (제품 이미지가 있으면 블러 배경 활용)"""
    try:
        from PIL import Image, ImageDraw, ImageEnhance, ImageFilter, ImageOps
    except ImportError:
        return False

    W, H = 1440, 2560
    if product_img and product_img.exists():
        with Image.open(product_img) as src:
            bg = ImageOps.fit(src.convert("RGB"), (W, H), method=Image.Resampling.LANCZOS)
            bg = bg.filter(ImageFilter.GaussianBlur(radius=42))
            bg = ImageEnhance.Brightness(bg).enhance(0.32)
            bg.save(out_png)
            return True

    img = Image.new("RGB", (W, H), "#070b14")
    draw = ImageDraw.Draw(img)

    for y in range(H):
        t = y / H
        r = int(7 + 16 * (1 - abs(t - 0.35)))
        g = int(12 + 28 * (1 - abs(t - 0.5)))
        b = int(26 + 52 * (1 - abs(t - 0.3)))
        draw.line([(0, y), (W, y)], fill=(r, g, b))

    draw.ellipse([780, -180, 1620, 660], fill="#172554")
    draw.ellipse([-260, 720, 520, 1500], fill="#0f2942")
    draw.ellipse([540, 1650, 1500, 2610], fill="#064e3b")
    for gx in range(0, W, 120):
        draw.line([(gx, 0), (gx, H)], fill="#111b2e", width=2)
    for gy in range(0, H, 120):
        draw.line([(0, gy), (W, gy)], fill="#111b2e", width=2)

    img.save(out_png)
    return True


def generate_scene_overlays(
    out_dir: pathlib.Path,
    cid: str,
    title: str,
    category: str,
    payout: int,
    is_korean: bool,
    has_product: bool = False,
) -> list[pathlib.Path]:
    """세련된 에디토리얼 스타일 3단계 투명 RGBA 오버레이 (원색 박스 제거, 그라데이션 스크림 + 미니멀 타이포)"""
    from PIL import Image, ImageDraw, ImageFont

    W, H = 1080, 1920
    font_path = find_font_path()

    def load_font(sz: int):
        if font_path:
            return ImageFont.truetype(font_path, sz)
        return ImageFont.load_default()

    f_kicker = load_font(30)
    f_title = load_font(62)
    f_pill = load_font(32)
    f_cta = load_font(34)

    wrapped_title = textwrap.wrap(title, width=16 if is_korean else 22)[:2]
    kicker_text = f"{category} · 실시간 특가 큐레이션" if is_korean else f"{category} · Curated Pick"

    def build_base_scrim() -> Image.Image:
        img = Image.new("RGBA", (W, H), (0, 0, 0, 0))
        draw = ImageDraw.Draw(img)
        # 상단 & 하단 부드러운 다크 그라데이션 스크림 (텍스트 가독성 확보)
        for y in range(0, 400):
            alpha = int(225 * (1 - y / 400) ** 1.3)
            draw.line([(0, y), (W, y)], fill=(8, 11, 18, alpha))
        for y in range(1180, H):
            t = (y - 1180) / (H - 1180)
            alpha = int(240 * (t ** 0.85))
            draw.line([(0, y), (W, y)], fill=(8, 11, 18, alpha))

        # 상단 미니멀 타이포그래피 (투명 배경 + 그림자)
        draw.text((74, 126), kicker_text, font=f_kicker, fill=(148, 163, 184, 240))
        yc = 178
        for line in wrapped_title:
            draw.text((76, yc + 3), line, font=f_title, fill=(0, 0, 0, 160))
            draw.text((74, yc), line, font=f_title, fill=(255, 255, 255, 255))
            yc += 76
        return img

    def draw_glass_tag(draw: ImageDraw.ImageDraw, text: str, accent: tuple[int, int, int, int]):
        # 제품 하단 경계에 얹히는 슬림한 프로스트 글래스 배지 1개
        tw = min(880, max(440, len(text) * 28 + 110))
        x0 = (W - tw) // 2
        y0, y1 = 1230, 1300
        draw.rounded_rectangle([x0, y0, x0 + tw, y1], radius=35, fill=(12, 17, 28, 195), outline=(255, 255, 255, 55), width=2)
        draw.ellipse([x0 + 24, y0 + 25, x0 + 44, y0 + 45], fill=accent)
        draw.text((W // 2 + 12, (y0 + y1) // 2), text, font=f_pill, fill=(248, 250, 252, 255), anchor="mm")

    def draw_minimal_cta(draw: ImageDraw.ImageDraw, highlight: bool):
        cta = "고정댓글에서 혜택 확인 →" if is_korean else "Check pinned comment →"
        if highlight:
            fill = (255, 255, 255, 245)
            txt_col = (10, 15, 26, 255)
            outline = (255, 255, 255, 255)
        else:
            fill = (255, 255, 255, 24)
            txt_col = (241, 245, 249, 235)
            outline = (255, 255, 255, 75)
        draw.rounded_rectangle([210, 1665, 870, 1745], radius=40, fill=fill, outline=outline, width=2)
        draw.text((540, 1705), cta, font=f_cta, fill=txt_col, anchor="mm")

    # Scene 1 (0~5.0초): 전체 샷 + 훅 태그
    s1 = build_base_scrim()
    d1 = ImageDraw.Draw(s1)
    draw_glass_tag(
        d1,
        f"실시간 혜택 기준 ₩{payout:,}" if is_korean else f"Estimated Value ₩{payout:,}",
        (52, 211, 153, 255),
    )
    draw_minimal_cta(d1, highlight=False)
    p1 = out_dir / f"{cid}_scene1.png"
    s1.save(p1)

    # Scene 2 (5.0~10.5초): 디테일 클로즈업 + 핵심 포인트
    s2 = build_base_scrim()
    d2 = ImageDraw.Draw(s2)
    draw_glass_tag(
        d2,
        "최저가 · 사은품 조건 비교 완료" if is_korean else "Price & Bonus Perks Compared",
        (96, 165, 250, 255),
    )
    draw_minimal_cta(d2, highlight=False)
    p2 = out_dir / f"{cid}_scene2.png"
    s2.save(p2)

    # Scene 3 (10.5초~끝): 풀아웃 + 화이트 CTA 하이라이트
    s3 = build_base_scrim()
    d3 = ImageDraw.Draw(s3)
    draw_glass_tag(
        d3,
        "지금 아래 고정댓글 링크 확인" if is_korean else "Tap the pinned comment link",
        (52, 211, 153, 255),
    )
    draw_minimal_cta(d3, highlight=True)
    p3 = out_dir / f"{cid}_scene3.png"
    s3.save(p3)

    return [p1, p2, p3]


def generate_tts_mp3(text: str, out_mp3: pathlib.Path, is_korean: bool) -> bool:
    clean_text = text.replace("\n", " ").strip()

    # 1순위: ElevenLabs API 키가 있으면 사람 수준의 트렌디한 쇼츠 보이스 사용
    el_key = os.environ.get("ELEVENLABS_API_KEY", "").strip()
    if el_key:
        voice_id = os.environ.get("ELEVENLABS_VOICE_ID", "pNInz6obpgDQGcFmaJgB")
        try:
            req = urllib.request.Request(
                f"https://api.elevenlabs.io/v1/text-to-speech/{voice_id}",
                data=json.dumps({
                    "text": clean_text,
                    "model_id": "eleven_flash_v2_5",
                    "voice_settings": {"stability": 0.45, "similarity_boost": 0.78, "speed": 1.12},
                }).encode("utf-8"),
                headers={
                    "xi-api-key": el_key,
                    "Content-Type": "application/json",
                    "Accept": "audio/mpeg",
                },
                method="POST",
            )
            with urllib.request.urlopen(req, timeout=20) as resp:
                out_mp3.write_bytes(resp.read())
                if out_mp3.exists() and out_mp3.stat().st_size > 0:
                    print("[TTS] ElevenLabs 트렌디 보이스 생성 완료")
                    return True
        except Exception as exc:
            print(f"[안내] ElevenLabs 오류({exc}) -> 무료 뉴럴 보이스로 폴백")

    # 2순위 (무료 0원): 최신 MultilingualNeural 보이스 + 쇼츠 텐션 속도(+16%)
    default_voice = "ko-KR-HyunsuMultilingualNeural" if is_korean else "en-US-AndrewMultilingualNeural"
    voice = os.environ.get("TTS_VOICE", default_voice)
    rate = os.environ.get("TTS_RATE", "+16%")
    pitch = os.environ.get("TTS_PITCH", "+2Hz")
    try:
        subprocess.run(
            [
                sys.executable,
                "-m",
                "edge_tts",
                "--voice",
                voice,
                "--rate",
                rate,
                "--pitch",
                pitch,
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


def get_audio_duration(audio_path: pathlib.Path, default: float = 15.0) -> float:
    try:
        res = subprocess.run(
            [
                "ffprobe", "-v", "error", "-show_entries", "format=duration",
                "-of", "default=noprint_wrappers=1:nokey=1", str(audio_path),
            ],
            capture_output=True, text=True, check=True,
        )
        val = float(res.stdout.strip())
        return max(4.0, min(60.0, val))
    except Exception:
        return default


def fmt_srt_time(sec: float) -> str:
    ms = int(round(max(0.0, sec) * 1000))
    h, ms = divmod(ms, 3600000)
    m, ms = divmod(ms, 60000)
    s, ms = divmod(ms, 1000)
    return f"{h:02d}:{m:02d}:{s:02d},{ms:03d}"


def build_rhythmic_srt(script: str, duration_sec: float, out_srt: pathlib.Path) -> None:
    """대본을 1초~1.5초 단위의 짧은 2~4단어 리듬 자막으로 분할"""
    raw = re.sub(r"\s+", " ", script).strip()
    words = raw.split(" ") if raw else ["지금", "확인하세요"]
    chunks = []
    buf = []
    for w in words:
        buf.append(w)
        if len(" ".join(buf)) >= 11 or w.endswith(("!", "?", ".", ",", "~")):
            chunks.append(" ".join(buf))
            buf = []
    if buf:
        chunks.append(" ".join(buf))
    if not chunks:
        chunks = [raw or "지금 확인하세요"]

    weights = [max(4, len(c)) for c in chunks]
    total_w = sum(weights)
    t = 0.0
    lines = []
    for idx, (chunk, w) in enumerate(zip(chunks, weights), start=1):
        span = max(0.75, (w / total_w) * duration_sec)
        end_t = duration_sec if idx == len(chunks) else min(duration_sec, t + span)
        lines.append(f"{idx}\n{fmt_srt_time(t)} --> {fmt_srt_time(end_t)}\n{chunk}\n")
        t = end_t
    out_srt.write_text("\n".join(lines), encoding="utf-8")


def fetch_pexels_broll_clips(
    query: str, out_dir: pathlib.Path, cid: str, max_clips: int = 2
) -> list[pathlib.Path]:
    """PEXELS_API_KEY가 있으면 무료 HD 세로 실사 영상 클립 자동 다운로드"""
    api_key = os.environ.get("PEXELS_API_KEY", "").strip()
    if not api_key:
        return []
    import urllib.parse

    clips: list[pathlib.Path] = []
    try:
        q = urllib.parse.quote(query)
        req = urllib.request.Request(
            f"https://api.pexels.com/videos/search?query={q}&orientation=portrait&size=medium&per_page={max_clips}",
            headers={"Authorization": api_key, "User-Agent": "Mozilla/5.0"},
        )
        with urllib.request.urlopen(req, timeout=10) as resp:
            data = json.loads(resp.read().decode("utf-8"))
        for i, vid in enumerate(data.get("videos", [])[:max_clips]):
            files = sorted(
                vid.get("video_files", []),
                key=lambda f: abs((f.get("width") or 0) - 1080),
            )
            if not files:
                continue
            url = files[0].get("link")
            if not url:
                continue
            dst = out_dir / f"{cid}_pexels_{i}.mp4"
            req_v = urllib.request.Request(url, headers={"User-Agent": "Mozilla/5.0"})
            dst.write_bytes(urllib.request.urlopen(req_v, timeout=20).read(25_000_000))
            clips.append(dst)
        if clips:
            print(f"[Pexels 무료 실사] {len(clips)}개 HD 세로 클립 확보")
    except Exception as exc:
        print(f"[Pexels 건너뜀] {exc}")
    return clips


def resolve_broll_images(bundle: dict, out_dir: pathlib.Path, cid: str) -> list[pathlib.Path]:
    """번들의 broll_paths / broll_urls에서 추가 실사/라이프스타일 이미지 확보"""
    from PIL import Image

    imgs: list[pathlib.Path] = []
    for i, p in enumerate(bundle.get("broll_paths") or []):
        src = pathlib.Path(str(p))
        if src.exists():
            dst = out_dir / f"{cid}_broll_{i}.jpg"
            try:
                with Image.open(src) as im:
                    im.convert("RGB").save(dst, format="JPEG", quality=92)
                imgs.append(dst)
            except Exception:
                pass
    for i, u in enumerate(bundle.get("broll_urls") or []):
        url = str(u).strip()
        if not url.startswith(("http://", "https://")):
            continue
        dst = out_dir / f"{cid}_broll_u_{i}.jpg"
        try:
            req = urllib.request.Request(url, headers={"User-Agent": "Mozilla/5.0"})
            tmp = dst.with_suffix(".dl")
            tmp.write_bytes(urllib.request.urlopen(req, timeout=10).read(8_000_000))
            with Image.open(tmp) as im:
                im.convert("RGB").save(dst, format="JPEG", quality=92)
            tmp.unlink(missing_ok=True)
            imgs.append(dst)
        except Exception:
            pass
    return imgs


def generate_bgm_and_sfx_wav(
    out_wav: pathlib.Path, duration_sec: float, cut_times: list[float]
) -> bool:
    """트렌디한 114 BPM 로파이/커머스 신스 비트 + 장면 전환 효과음(Whoosh/Pop) 자동 생성"""
    import math
    import random
    import struct
    import wave

    sr = 24000
    n_samples = int(duration_sec * sr)
    bpm = 114.0
    beat_sec = 60.0 / bpm
    # Cmaj9 -> Am9 -> Fmaj9 -> G6 따뜻한 코드 진행
    chords = [
        [261.63, 329.63, 392.00, 493.88],
        [220.00, 261.63, 329.63, 392.00],
        [174.61, 220.00, 261.63, 329.63],
        [196.00, 246.94, 293.66, 329.63],
    ]
    rng = random.Random(42)
    buf = [0.0] * n_samples

    # 1. 따뜻한 신스 패드 + 펀치 킥 + 소프트 하이햇
    for i in range(n_samples):
        t = i / sr
        beat_idx = int(t / beat_sec)
        beat_pos = (t % beat_sec) / beat_sec
        bar_idx = (beat_idx // 4) % len(chords)
        chord = chords[bar_idx]

        # 패드 (부드러운 4화음 + 바 엔벨로프)
        bar_pos = ((t % (beat_sec * 4)) / (beat_sec * 4))
        pad_env = math.sin(math.pi * min(1.0, bar_pos * 1.15)) ** 0.5
        pad = sum(math.sin(2.0 * math.pi * f * t) for f in chord) * 0.045 * pad_env

        # 킥 (1박, 3박)
        kick = 0.0
        if beat_idx % 2 == 0 and beat_pos < 0.22:
            k_env = math.exp(-beat_pos * 22.0)
            k_freq = 110.0 * math.exp(-beat_pos * 14.0) + 46.0
            kick = math.sin(2.0 * math.pi * k_freq * (beat_pos * beat_sec)) * 0.26 * k_env

        # 소프트 하이햇 (반박)
        hat = 0.0
        half_pos = (t % (beat_sec * 0.5)) / (beat_sec * 0.5)
        if half_pos < 0.07:
            hat = (rng.random() * 2.0 - 1.0) * 0.035 * math.exp(-half_pos * 45.0)

        buf[i] = pad + kick + hat

    # 2. 장면 전환 효과음 (Whoosh + Pop)
    for ct in cut_times:
        start_i = max(0, int((ct - 0.12) * sr))
        end_i = min(n_samples, int((ct + 0.20) * sr))
        for i in range(start_i, end_i):
            dt = (i / sr) - ct
            env = math.exp(-abs(dt) * 18.0)
            whoosh = (rng.random() * 2.0 - 1.0) * 0.10 * env
            pop = math.sin(2.0 * math.pi * (420.0 + dt * 900.0) * dt) * 0.08 * env if dt >= 0 else 0.0
            buf[i] += whoosh + pop

    # 페이드아웃 & WAV 저장
    fade_samples = min(n_samples, int(0.6 * sr))
    for k in range(fade_samples):
        buf[n_samples - 1 - k] *= k / fade_samples

    with wave.open(str(out_wav), "wb") as wf:
        wf.setnchannels(1)
        wf.setsampwidth(2)
        wf.setframerate(sr)
        frames = bytearray()
        for s in buf:
            clamped = max(-0.95, min(0.95, s))
            frames.extend(struct.pack("<h", int(clamped * 32767)))
        wf.writeframes(bytes(frames))
    return out_wav.exists()


def render_shortform_mp4(bundle: dict) -> pathlib.Path:
    OUTPUT_DIR.mkdir(parents=True, exist_ok=True)
    cid = safe_campaign_id(str(bundle.get("campaign_id", "CP-000")))
    title = str(bundle.get("title", "CPA Offer"))
    category = str(bundle.get("category", "추천"))
    payout = int(bundle.get("payout", 10000) or 10000)
    raw_script = str(bundle.get("shortform_script", title))
    script = enhance_with_local_ollama(title, raw_script)
    copy_draft = str(bundle.get("copy_draft", ""))
    tracking_url = str(bundle.get("tracking_url", ""))
    card_svg = str(bundle.get("card_svg", ""))
    is_korean = any("\uac00" <= ch <= "\ud7a3" for ch in title)

    if card_svg:
        (OUTPUT_DIR / f"{cid}_card.svg").write_text(card_svg, encoding="utf-8")

    info_path = OUTPUT_DIR / f"{cid}_upload_info.txt"
    info_path.write_text(
        f"Title: {title}\n\nPost:\n{copy_draft}\n\nAffiliate Link:\n{tracking_url}\n\nScript:\n{script}\n",
        encoding="utf-8",
    )

    mp3_path = OUTPUT_DIR / f"{cid}_voice.mp3"
    has_tts = generate_tts_mp3(script, mp3_path, is_korean)
    total_dur = get_audio_duration(mp3_path, 15.0) if has_tts else 15.0

    srt_path = OUTPUT_DIR / f"{cid}_subtitles.srt"
    build_rhythmic_srt(script, total_dur, srt_path)

    product_img = OUTPUT_DIR / f"{cid}_product.jpg"
    has_product = resolve_product_image(bundle, product_img)

    broll_imgs = resolve_broll_images(bundle, OUTPUT_DIR, cid)
    pexels_clips = fetch_pexels_broll_clips(f"{category} {title}", OUTPUT_DIR, cid, max_clips=2)

    wan_broll = OUTPUT_DIR / f"{cid}_wan22_broll.mp4"
    has_wan = generate_comfyui_wan_broll(title, category, wan_broll)

    backdrop_png = OUTPUT_DIR / f"{cid}_backdrop.png"
    has_backdrop = False if has_wan else generate_motion_backdrop(backdrop_png, product_img if has_product else None)

    scenes = generate_scene_overlays(OUTPUT_DIR, cid, title, category, payout, is_korean, has_product=has_product)

    # 빠른 컷 타이밍 (2.5초 단위) & BGM + 전환 SFX 생성
    cut_times = [2.5, 5.0, 7.5, 10.5]
    bgm_wav = OUTPUT_DIR / f"{cid}_bgm.wav"
    has_bgm = generate_bgm_and_sfx_wav(bgm_wav, total_dur + 0.5, cut_times)

    mp4_path = OUTPUT_DIR / f"{cid}_shorts.mp4"
    srt_escaped = escape_subtitles_filter(srt_path)
    vcodec = "h264_nvenc" if has_nvenc_gpu() else "libx264"
    print(f"[FFmpeg 인코더] {vcodec} | 길이: {total_dur:.1f}s | 제품사진: {has_product} | B-roll: {len(broll_imgs) + len(pexels_clips)}")

    inputs = []
    if has_wan:
        inputs.extend(["-stream_loop", "-1", "-i", str(wan_broll)])
        bg_chain = "[0:v]fps=30,scale=1080:1920[bg];"
    elif has_backdrop:
        inputs.extend(["-i", str(backdrop_png)])
        bg_chain = (
            "[0:v]zoompan=z='min(zoom+0.0004,1.14)':"
            "x='iw/2-(iw/zoom/2)':y='ih/2-(ih/zoom/2)':"
            "d=540:s=1080x1920:fps=30[bg];"
        )
    else:
        inputs.extend(["-f", "lavfi", "-i", "color=c=#0b0f17:s=1080x1920:r=30:d=18"])
        bg_chain = "[0:v]copy[bg];"

    for sc in scenes:
        inputs.extend(["-loop", "1", "-t", "18", "-i", str(sc)])
    next_idx = 4

    # 다중 컷 시네마틱 몽타주 구성 (라이프스타일/스톡 + 제품 3앵글 교차 컷)
    if has_product and not has_wan:
        prod_idx = next_idx
        inputs.extend(["-i", str(product_img)])
        next_idx += 1

        if pexels_clips:
            clip_idx = next_idx
            inputs.extend(["-stream_loop", "-1", "-i", str(pexels_clips[0])])
            next_idx += 1
            cut1_chain = f"[{clip_idx}:v]fps=30,scale=1080:1020:force_original_aspect_ratio=increase,crop=1080:1020,trim=duration=2.5,setpts=PTS-STARTPTS[c1];"
        elif broll_imgs:
            b_idx = next_idx
            inputs.extend(["-i", str(broll_imgs[0])])
            next_idx += 1
            cut1_chain = (
                f"[{b_idx}:v]scale=1620:1530:force_original_aspect_ratio=increase,crop=1620:1530,"
                f"zoompan=z='min(1.0+on*0.0014,1.12)':x='iw/2-(iw/zoom/2)':y='ih/2-(ih/zoom/2)':d=75:s=1080x1020:fps=30[c1];"
            )
        else:
            cut1_chain = (
                f"[{prod_idx}:v]scale=1620:1530:force_original_aspect_ratio=increase,crop=1620:1530,"
                f"zoompan=z='1.28':x='iw*0.1+on*1.2':y='ih*0.2':d=75:s=1080x1020:fps=30[c1];"
            )

        prod_chain = (
            f"{cut1_chain}"
            f"[{prod_idx}:v]scale=1620:1530:force_original_aspect_ratio=increase,crop=1620:1530,split=4[p2][p3][p4][p5];"
            f"[p2]zoompan=z='min(1.0+on*0.0015,1.14)':x='iw/2-(iw/zoom/2)':y='ih/2-(ih/zoom/2)':d=75:s=1080x1020:fps=30[c2];"
            f"[p3]zoompan=z='1.34':x='iw*0.15+on*1.1':y='ih*0.28':d=75:s=1080x1020:fps=30[c3];"
            f"[p4]zoompan=z='1.24':x='iw*0.32-on*1.0':y='ih*0.16':d=90:s=1080x1020:fps=30[c4];"
            f"[p5]zoompan=z='max(1.16-on*0.0008,1.02)':x='iw/2-(iw/zoom/2)':y='ih/2-(ih/zoom/2)':d=240:s=1080x1020:fps=30[c5];"
            f"[c1][c2][c3][c4][c5]concat=n=5:v=1:a=0[prod];"
            f"[bg][prod]overlay=0:320[base];"
        )
    else:
        prod_chain = "[bg]copy[base];"

    voice_idx = next_idx
    if has_tts:
        inputs.extend(["-i", str(mp3_path)])
    else:
        inputs.extend(["-f", "lavfi", "-i", "anullsrc=r=44100:cl=stereo"])
    next_idx += 1

    if has_bgm:
        bgm_idx = next_idx
        inputs.extend(["-i", str(bgm_wav)])
        audio_chain = (
            f"[{voice_idx}:a]volume=1.35[va];"
            f"[{bgm_idx}:a]volume=0.38[ba];"
            f"[va][ba]amix=inputs=2:duration=first:dropout_transition=1,loudnorm=I=-14:TP=-1.5[aout];"
        )
        audio_map = "[aout]"
    else:
        audio_chain = ""
        audio_map = f"{voice_idx}:a"

    filter_complex = (
        f"{bg_chain}"
        f"{prod_chain}"
        f"[base][1:v]overlay=0:0:enable='lt(t,5.0)'[v1];"
        f"[v1][2:v]overlay=0:0:enable='between(t,5.0,10.5)'[v2];"
        f"[v2][3:v]overlay=0:0:enable='gte(t,10.5)'[v3];"
        f"[v3]drawbox=x=0:y=0:w='min(iw,iw*t/{total_dur:.2f})':h=5:color=#34d399@0.9:t=fill,"
        f"subtitles='{srt_escaped}':force_style='Fontsize=20,Bold=1,PrimaryColour=&H00FFFFFF,OutlineColour=&H00000000,BorderStyle=1,Outline=3,Shadow=1,Alignment=2,MarginV=58'[vout];"
        f"{audio_chain}"
    ).rstrip(";")

    duration_flags = ["-t", f"{total_dur:.2f}"]
    cmd = [
        "ffmpeg",
        "-y",
        *inputs,
        "-filter_complex",
        filter_complex,
        "-map",
        "[vout]",
        "-map",
        audio_map,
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
