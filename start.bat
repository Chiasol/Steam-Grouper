@echo off
chcp 936 >nul
setlocal EnableExtensions
cd /d "%~dp0"
title Steam 分组 AI 助手

rem 手动调试/备用入口：平时请用 launcher.ps1（右键 -> 使用 PowerShell 运行）。带 --silent 时不暂停、不自动开浏览器，错误标记写进日志
set "SG_SILENT="
if /i "%~1"=="--silent" set "SG_SILENT=1"
if defined SG_SILENT set "SG_NO_OPEN=1"

set "NODE_EXE="
set "PF=%ProgramFiles%"
set "PF86=%ProgramFiles(x86)%"
set "LAD=%LOCALAPPDATA%"
set "RAD=%APPDATA%"
set "UP=%USERPROFILE%"

rem 0) 便携包自带的 Node 运行时优先
if exist "%~dp0runtime\node.exe" set "NODE_EXE=%~dp0runtime\node.exe"

rem 1) PATH 里能找到就直接用
if not defined NODE_EXE (
  for /f "delims=" %%I in ('where node.exe 2^>nul') do (
    if not defined NODE_EXE set "NODE_EXE=%%I"
  )
)

rem 2) PATH 里没有，去常见安装位置找
if not defined NODE_EXE (
  for %%P in (
    "%PF%\nodejs\node.exe"
    "%PF86%\nodejs\node.exe"
    "%LAD%\Programs\nodejs\node.exe"
    "%UP%\.volta\bin\node.exe"
    "%UP%\scoop\apps\nodejs\current\node.exe"
    "%UP%\scoop\apps\nodejs-lts\current\node.exe"
    "%RAD%\fnm\aliases\default\node.exe"
  ) do (
    if not defined NODE_EXE if exist "%%~P" set "NODE_EXE=%%~P"
  )
)

rem 3) 版本目录：WorkBuddy 自带运行环境 / nvm
if not defined NODE_EXE (
  for /d %%D in ("%UP%\.workbuddy\binaries\node\versions\*") do (
    if not defined NODE_EXE if exist "%%~D\node.exe" set "NODE_EXE=%%~D\node.exe"
  )
)
if not defined NODE_EXE if defined NVM_HOME (
  for /d %%D in ("%NVM_HOME%\v*") do (
    if not defined NODE_EXE if exist "%%~D\node.exe" set "NODE_EXE=%%~D\node.exe"
  )
)
if not defined NODE_EXE (
  for /d %%D in ("%RAD%\nvm\v*") do (
    if not defined NODE_EXE if exist "%%~D\node.exe" set "NODE_EXE=%%~D\node.exe"
  )
)

if not defined NODE_EXE goto :no_node

for %%I in ("%NODE_EXE%") do set "NODE_DIR=%%~dpI"
set "PATH=%NODE_DIR%;%PATH%"

set "NODE_MAJOR=0"
for /f "tokens=1 delims=." %%V in ('node -p "process.versions.node" 2^>nul') do set "NODE_MAJOR=%%V"
if %NODE_MAJOR% LSS 22 goto :old_node

if not exist "node_modules\classic-level" set "NEED_INSTALL=1"
if not exist "node_modules\undici" set "NEED_INSTALL=1"
if defined NEED_INSTALL (
  echo 首次运行：正在安装依赖，需要联网，请稍候...
  call npm install --no-audit --no-fund
  if errorlevel 1 (
    echo.
    echo [错误] 依赖安装失败，请检查网络后再重新启动。
    call :fail
    if not defined SG_SILENT pause
    exit /b 1
  )
)

echo 正在启动，稍后浏览器会自动打开页面。
echo 关闭本窗口即停止程序；也可以在页面「设置 → 退出程序」里停止。
echo.
node server/index.js
if errorlevel 1 (
  call :fail
  if not defined SG_SILENT pause
)
exit /b 0

:no_node
echo.
echo [错误] 没有找到 Node.js。
echo 请到 https://nodejs.org/zh-cn/download 下载 LTS 版本，安装时保持默认选项，
echo 装完后右键工具目录里的 launcher.ps1 ->「使用 PowerShell 运行」。
echo.
call :fail
if not defined SG_SILENT pause
exit /b 1

:old_node
echo.
echo [错误] 当前 Node.js 版本过低，需要 22 或更新版本。
echo 请到 https://nodejs.org/zh-cn/download 下载安装 LTS 版本后重试。
echo.
call :fail
if not defined SG_SILENT pause
exit /b 1

:fail
if defined SG_SILENT echo [SG_LAUNCH_FAILED]
exit /b 0
