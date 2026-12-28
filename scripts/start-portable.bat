@echo off
chcp 65001 >nul
cd /d "%~dp0"
echo Starting Lutra IME (Portable Zero-Admin Mode)...
lutra-daemon.exe --portable
pause
