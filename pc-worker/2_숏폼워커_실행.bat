@echo off
chcp 65001 > nul
echo ============================================
echo   APEX CPA PC 숏폼 워커 가동 중 (포트 8787)
echo ============================================
if not exist output mkdir output
start "" output
python pc_shortform_worker.py --port 8787
pause
