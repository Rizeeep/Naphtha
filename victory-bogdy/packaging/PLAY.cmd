@echo off
rem VIctory Bogdy: double-click to play without the launcher (asks the game folder the first time).
call "%~dp0scripts\START_PACKAGE.cmd" en play
exit /b %ERRORLEVEL%
