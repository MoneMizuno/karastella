@echo off
rem Karastella Studio (development build). First run: cargo xtask studio
cd /d "%~dp0"
".toolchain\python\python.exe" -I -B -X utf8 apps\run_studio.py %*
