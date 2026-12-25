@echo off
rem VIctory Bogdy: prepara los shaders y pipelines de partidas anteriores sin abrir el juego (PREPARE_AMD).
rem Prepares the shaders and pipelines of earlier starts without the game.
call "%~dp0scripts\START_PACKAGE.cmd" es prepare
exit /b %ERRORLEVEL%
