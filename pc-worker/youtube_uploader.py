#!/usr/bin/env python3
"""
APEX CPA 유튜브 쇼츠 자동 업로더 (YouTube Data API v3)
- 사전 준비:
  1. pip install google-api-python-client google-auth-oauthlib
  2. Google Cloud Console -> YouTube Data API v3 사용 설정 -> OAuth 클라이언트 ID (데스크톱 앱) JSON을 client_secrets.json 으로 저장
- 실행:
  python youtube_uploader.py --file output/CP-101_shorts.mp4 --title "상품명 #Shorts" --desc "설명 및 링크"
"""

import argparse
import pathlib

from google_auth_oauthlib.flow import InstalledAppFlow
from googleapiclient.discovery import build
from googleapiclient.http import MediaFileUpload

SCOPES = ["https://www.googleapis.com/auth/youtube.upload"]


def get_youtube_service(client_secrets: str = "client_secrets.json", token_file: str = "yt_token.json"):
    from google.oauth2.credentials import Credentials

    creds = None
    tp = pathlib.Path(token_file)
    if tp.exists():
        creds = Credentials.from_authorized_user_file(str(tp), SCOPES)
    if not creds or not creds.valid:
        flow = InstalledAppFlow.from_client_secrets_file(client_secrets, SCOPES)
        creds = flow.run_local_server(port=0)
        tp.write_text(creds.to_json(), encoding="utf-8")
    return build("youtube", "v3", credentials=creds)


def upload_short(
    video_path: str,
    title: str,
    description: str,
    privacy: str = "private",
    account: str = "default",
):
    safe_acc = "".join(c for c in account if c.isalnum() or c in ("-", "_")) or "default"
    youtube = get_youtube_service(token_file=f"yt_token_{safe_acc}.json")
    body = {
        "snippet": {
            "title": title[:100],
            "description": description,
            "tags": ["Shorts", "추천", "정보"],
            "categoryId": "22",
        },
        "status": {"privacyStatus": privacy},
    }
    media = MediaFileUpload(video_path, chunksize=-1, resumable=True, mimetype="video/mp4")
    req = youtube.videos().insert(part="snippet,status", body=body, media_body=media)
    resp = req.execute()
    print(f"[YouTube 업로드 완료 ({safe_acc})] https://youtube.com/shorts/{resp['id']}")
    return resp["id"]


if __name__ == "__main__":
    p = argparse.ArgumentParser()
    p.add_argument("--file", required=True)
    p.add_argument("--title", required=True)
    p.add_argument("--desc", default="")
    p.add_argument("--privacy", default="private", choices=["private", "unlisted", "public"])
    p.add_argument("--account", default="default", help="수익용 유튜브 브랜드 채널 별칭")
    args = p.parse_args()
    upload_short(args.file, args.title, args.desc, args.privacy, args.account)
