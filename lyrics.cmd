@echo off
rem Karastella Lyrics (development build). First run: cargo xtask lyrics
cd /d "%~dp0"
start "" ".toolchain\python\pythonw.exe" -I -B -X utf8 apps\run_lyrics.py %*
