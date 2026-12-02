@echo off
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0scripts\build_and_run.ps1" %*
