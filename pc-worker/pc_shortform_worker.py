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
    """제품 중심 미니멀 텍스트 3단계 투명 RGBA HUD 오버레이 생성"""
    from PIL import Image, ImageDraw, ImageFont

    W, H = 1080, 1920
    font_path = find_font_path()

    def load_font(sz: int):
        if font_path:
            return ImageFont.truetype(font_path, sz)
        return ImageFont.load_default()

    f_badge = load_font(30)
    f_title = load_font(56 if has_product else 64)
    f_title_sm = load_font(46)
    f_sub = load_font(34)
    f_card_b = load_font(32)
    f_cta = load_font(38)

    wrapped_big = textwrap.wrap(title, width=16 if is_korean else 24)[:2]
    badge_text = f"HOT | {category} · 특가 비교" if is_korean else f"HOT | {category} · Top Pick"

    def draw_header(draw: ImageDraw.ImageDraw):
        draw.rounded_rectangle([80, 120, 540, 186], radius=33, fill=(37, 99, 235, 240))
        draw.text((310, 153), badge_text, font=f_badge, fill=(255, 255, 255, 255), anchor="mm")
        yc = 220
        for line in wrapped_big:
            draw.text((84, yc), line, font=f_title, fill=(255, 255, 255, 255))
            yc += 72

    def draw_product_frame(draw: ImageDraw.ImageDraw):
        if has_product:
            # 중앙 상단 920x660 제품 사진 프레임 테두리 (영상은 FFmpeg가 아래 레이어에 줌인 합성)
            draw.rounded_rectangle([76, 336, 1004, 1004], radius=34, outline=(255, 255, 255, 90), width=4)
            # 우측 하단 플로팅 혜택 배지
            price_tag = f"혜택 기준 ₩{payout:,}" if is_korean else f"Value ₩{payout:,}"
            draw.rounded_rectangle([670, 922, 980, 984], radius=22, fill=(16, 185, 129, 242))
            draw.text((825, 953), price_tag, font=f_badge, fill=(255, 255, 255, 255), anchor="mm")

    def draw_bottom_cta(draw: ImageDraw.ImageDraw, highlight: bool):
        fill = (16, 185, 129, 245) if highlight else (29, 78, 216, 235)
        outline = (167, 243, 208, 255) if highlight else (96, 165, 250, 255)
        cta = "고정댓글 링크에서 지금 바로 확인 →" if is_korean else "Check the pinned comment link now →"
        draw.rounded_rectangle([85, 1620, 995, 1730], radius=30, fill=fill, outline=outline, width=4 if highlight else 2)
        draw.text((540, 1675), cta, font=f_cta, fill=(255, 255, 255, 255), anchor="mm")

    # Scene 1 (0~4.5초): 제품 사진 + 짧은 후킹 배지 1줄
    s1 = Image.new("RGBA", (W, H), (0, 0, 0, 0))
    d1 = ImageDraw.Draw(s1)
    draw_header(d1)
    draw_product_frame(d1)
    hook_y = 1020 if has_product else 640
    d1.rounded_rectangle([80, hook_y, 1000, hook_y + 92], radius=24, fill=(220, 38, 38, 235))
    d1.text(
        (540, hook_y + 46),
        "아직도 비교 안 하고 정가 결제하세요?" if is_korean else "Still paying full price without checking?",
        font=f_sub,
        fill=(255, 255, 255, 255),
        anchor="mm",
    )
    draw_bottom_cta(d1, highlight=False)
    p1 = out_dir / f"{cid}_scene1.png"
    s1.save(p1)

    # Scene 2 (4.5~10.5초): 제품 사진 + 2칸 핵심 비교 스트립
    s2 = Image.new("RGBA", (W, H), (0, 0, 0, 0))
    d2 = ImageDraw.Draw(s2)
    draw_header(d2)
    draw_product_frame(d2)
    strip_y = 1020 if has_product else 640
    d2.rounded_rectangle([80, strip_y, 525, strip_y + 92], radius=24, fill=(15, 23, 42, 232), outline=(59, 130, 246, 220), width=2)
    d2.text((302, strip_y + 46), "01 실시간 최저가 비교" if is_korean else "01 Best Price Check", font=f_card_b, fill=(241, 245, 249, 255), anchor="mm")
    d2.rounded_rectangle([555, strip_y, 1000, strip_y + 92], radius=24, fill=(15, 23, 42, 232), outline=(16, 185, 129, 220), width=2)
    d2.text((777, strip_y + 46), "02 추가 혜택·사은품" if is_korean else "02 Bonus & Perks", font=f_card_b, fill=(52, 211, 153, 255), anchor="mm")
    draw_bottom_cta(d2, highlight=False)
    p2 = out_dir / f"{cid}_scene2.png"
    s2.save(p2)

    # Scene 3 (10.5초~끝): 제품 사진 + 강력한 CTA 배너
    s3 = Image.new("RGBA", (W, H), (0, 0, 0, 0))
    d3 = ImageDraw.Draw(s3)
    draw_header(d3)
    draw_product_frame(d3)
    cta_y = 1020 if has_product else 640
    d3.rounded_rectangle([80, cta_y, 1000, cta_y + 92], radius=24, fill=(6, 95, 70, 240), outline=(52, 211, 153, 255), width=3)
    d3.text((540, cta_y + 46), "지금 아래 고정댓글에서 특가 확인 ▼" if is_korean else "Tap pinned comment link below ▼", font=f_sub, fill=(255, 255, 255, 255), anchor="mm")
    draw_bottom_cta(d3, highlight=True)
    p3 = out_dir / f"{cid}_scene3.png"
    s3.save(p3)

    return [p1, p2, p3]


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

    mp3_path = OUTPUT_DIR / f"{cid}_voice.mp3"
    has_tts = generate_tts_mp3(script, mp3_path, is_korean)

    product_img = OUTPUT_DIR / f"{cid}_product.jpg"
    has_product = resolve_product_image(bundle, product_img)

    wan_broll = OUTPUT_DIR / f"{cid}_wan22_broll.mp4"
    has_wan = generate_comfyui_wan_broll(title, category, wan_broll)

    backdrop_png = OUTPUT_DIR / f"{cid}_backdrop.png"
    has_backdrop = False if has_wan else generate_motion_backdrop(backdrop_png, product_img if has_product else None)

    scenes = generate_scene_overlays(OUTPUT_DIR, cid, title, category, payout, is_korean, has_product=has_product)

    mp4_path = OUTPUT_DIR / f"{cid}_shorts.mp4"
    srt_escaped = escape_subtitles_filter(srt_path)
    vcodec = "h264_nvenc" if has_nvenc_gpu() else "libx264"
    print(f"[FFmpeg 인코더] {vcodec} ({'RTX GPU 가속' if vcodec == 'h264_nvenc' else 'CPU'}) | 제품사진: {has_product}")

    inputs = []
    if has_wan:
        inputs.extend(["-stream_loop", "-1", "-i", str(wan_broll)])
        bg_chain = "[0:v]fps=30,scale=1080:1920[bg];"
    elif has_backdrop:
        inputs.extend(["-i", str(backdrop_png)])
        bg_chain = (
            "[0:v]zoompan=z='min(zoom+0.0005,1.18)':"
            "x='iw/2-(iw/zoom/2)+sin(on/45)*30':y='ih/2-(ih/zoom/2)+cos(on/55)*20':"
            "d=540:s=1080x1920:fps=30[bg];"
        )
    else:
        inputs.extend(["-f", "lavfi", "-i", "color=c=#0f172a:s=1080x1920:r=30:d=18"])
        bg_chain = "[0:v]copy[bg];"

    for sc in scenes:
        inputs.extend(["-loop", "1", "-t", "18", "-i", str(sc)])

    if has_product and not has_wan:
        # 4번 입력: 실제 제품 사진 920x660 부드러운 줌인(Ken Burns)
        inputs.extend(["-i", str(product_img)])
        prod_chain = (
            "[4:v]scale=1380:990:force_original_aspect_ratio=increase,crop=1380:990,"
            "zoompan=z='min(zoom+0.00045,1.14)':x='iw/2-(iw/zoom/2)':y='ih/2-(ih/zoom/2)':d=540:s=920x660:fps=30[prod];"
            "[bg][prod]overlay=80:340[base];"
        )
        audio_idx = 5
    else:
        prod_chain = "[bg]copy[base];"
        audio_idx = 4

    if has_tts:
        inputs.extend(["-i", str(mp3_path)])
    else:
        inputs.extend(["-f", "lavfi", "-i", "anullsrc=r=44100:cl=stereo"])

    filter_complex = (
        f"{bg_chain}"
        f"{prod_chain}"
        f"[base][1:v]overlay=0:0:enable='lt(t,4.5)'[v1];"
        f"[v1][2:v]overlay=0:0:enable='between(t,4.5,10.5)'[v2];"
        f"[v2][3:v]overlay=0:0:enable='gte(t,10.5)'[v3];"
        f"[v3]drawbox=x=0:y=0:w='min(iw,iw*t/15)':h=14:color=#10b981@0.95:t=fill,"
        f"drawbox=x=90:y=1585:w='900*(0.35+0.65*abs(sin(t*2.4)))':h=6:color=#38bdf8@0.85:t=fill,"
        f"subtitles='{srt_escaped}':force_style='Fontsize=16,Bold=1,PrimaryColour=&H00FFFFFF,BackColour=&HAA000000,BorderStyle=4,Outline=0,Shadow=0,Alignment=2,MarginV=56'[vout]"
    )

    duration_flags = ["-shortest"] if has_tts else ["-t", "15"]
    cmd = [
        "ffmpeg",
        "-y",
        *inputs,
        "-filter_complex",
        filter_complex,
        "-map",
        "[vout]",
        "-map",
        f"{audio_idx}:a",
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
