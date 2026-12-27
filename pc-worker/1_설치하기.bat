@echo off
chcp 65001 > nul
echo ============================================
echo   APEX CPA PC 숏폼 워커 1회 자동 설치
echo ============================================
pip install edge-tts pillow
winget install -e --id Gyan.FFmpeg --accept-source-agreements --accept-package-agreements
echo.
echo 설치가 완료되었습니다! 이제 2_숏폼워커_실행.bat 을 더블클릭하세요.
pause
