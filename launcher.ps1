param([switch]$Stop)

# Steam 分组助手启动器（唯一启动入口）
# ------------------------------------------------------------------
# 启动：右键本文件 ->「使用 PowerShell 运行」，或在终端执行
#       powershell -NoProfile -ExecutionPolicy Bypass -File launcher.ps1
#       （直接双击 .ps1 系统会用记事本打开，不会启动程序）
# 停止：页面右上角「退出程序」按钮，或 powershell -ExecutionPolicy Bypass -File launcher.ps1 -Stop
#
# 说明：不依赖 VBScript（Windows 11 新版已弃用），也不经过 cmd / start.bat：
#       由 PowerShell 直接找到 node.exe，隐藏窗口启动 server/index.js，
#       轮询到 /api/state 就绪后打开浏览器；进程提前退出或超时会弹窗显示日志。
# ------------------------------------------------------------------

$ErrorActionPreference = 'SilentlyContinue'

$base = $PSScriptRoot
if (-not $base) { $base = Split-Path -Parent $MyInvocation.MyCommand.Path }
$dataDir = Join-Path $base 'data'
$outLog = Join-Path $dataDir 'launcher.log'
$errLog = Join-Path $dataDir 'launcher.err.log'
$installOut = Join-Path $dataDir 'install.log'
$installErr = Join-Path $dataDir 'install.err.log'
$noBrowser = ($env:SG_NO_BROWSER -eq '1')

# 下载自 GitHub ZIP 的文件带「网络标记」(Zone.Identifier)，会让 Windows 弹「未知发布者」，
# 并在 RemoteSigned 策略下拦截未签名的 ps1。程序跑起来后顺手清掉工具目录里所有文件的标记。
function Remove-WebMarks {
  try {
    Get-ChildItem -LiteralPath $base -Recurse -File -ErrorAction SilentlyContinue | ForEach-Object {
      try {
        if (Get-Item -LiteralPath $_.FullName -Stream Zone.Identifier -ErrorAction SilentlyContinue) {
          Unblock-File -LiteralPath $_.FullName -ErrorAction SilentlyContinue
        }
      } catch { }
    }
  } catch { }
}

function Test-FromExplorer {
  try {
    $me = Get-CimInstance Win32_Process -Filter "ProcessId=$PID"
    if (-not $me) { return $false }
    $parent = Get-CimInstance Win32_Process -Filter ("ProcessId=" + $me.ParentProcessId)
    return [bool]($parent -and $parent.Name -ieq 'explorer.exe')
  } catch { return $false }
}

function Hide-OwnConsole {
  try {
    Add-Type -Namespace SGLauncher -Name Native -MemberDefinition '[DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr hWnd, int nCmdShow);' -ErrorAction SilentlyContinue
    $h = (Get-Process -Id $PID).MainWindowHandle
    if ($h -ne [IntPtr]::Zero) { [void][SGLauncher.Native]::ShowWindow($h, 0) }
  } catch { }
}

# 端口上响应的是不是「本目录」的实例：ok 为 true 且 dataDir 与本目录一致（旧版没有 dataDir 字段时只要 ok 即可）
function Test-OwnApp([string]$u) {
  if (-not $u) { return $false }
  try {
    $req = [System.Net.HttpWebRequest]::Create($u + '/api/state')
    $req.Timeout = 1500
    $req.ReadWriteTimeout = 1500
    $req.Proxy = New-Object System.Net.WebProxy
    $resp = $req.GetResponse()
    $sr = New-Object System.IO.StreamReader($resp.GetResponseStream(), [System.Text.Encoding]::UTF8)
    $txt = $sr.ReadToEnd()
    $sr.Close()
    $resp.Close()
    if ($txt -notmatch '"ok"\s*:\s*true') { return $false }
    if ($txt -match '"dataDir"\s*:\s*"((?:[^"\\]|\\.)*)"') {
      $remote = ($Matches[1] -replace '\\\\', '\').TrimEnd('\', '/')
      $mine = $dataDir.TrimEnd('\', '/')
      if ($remote -ine $mine) { return $false }
    }
    return $true
  } catch { }
  return $false
}

# 只认本目录 data\runtime.json 记录的实例；别的目录/拷贝启动的程序占着 5178 不会被误认
function Get-ActiveUrl {
  $rf = Join-Path $dataDir 'runtime.json'
  if (Test-Path -LiteralPath $rf) {
    try {
      $j = Get-Content -LiteralPath $rf -Raw -Encoding UTF8 | ConvertFrom-Json
      if ($j.url -and (Test-OwnApp ([string]$j.url))) { return [string]$j.url }
    } catch { }
  }
  return ''
}

function Show-Box([string]$msg, [string]$icon) {
  try {
    Add-Type -AssemblyName System.Windows.Forms
    [System.Windows.Forms.MessageBox]::Show($msg, 'Steam 分组助手', 'OK', $icon) | Out-Null
  } catch { }
}

function Read-Tail([string]$file, [int]$max) {
  try {
    if (Test-Path -LiteralPath $file) {
      $t = Get-Content -LiteralPath $file -Raw -Encoding UTF8
      if ($t -and $t.Trim().Length -gt 0) {
        if ($t.Length -gt $max) { $t = '...' + $t.Substring($t.Length - $max) }
        return $t
      }
    }
  } catch { }
  return ''
}

function Join-Tails([string]$a, [string]$b) {
  if ($a -and $b) { return ($a.TrimEnd() + "`r`n--- 错误输出 ---`r`n" + $b.TrimEnd()) }
  if ($a) { return $a.TrimEnd() }
  if ($b) { return $b.TrimEnd() }
  return ''
}

function Read-LogsTail([int]$max) {
  $t = Join-Tails (Read-Tail $outLog $max) (Read-Tail $errLog $max)
  if ($t) { return $t }
  return '（暂无日志）'
}

function Read-InstallTail([int]$max) {
  $t = Join-Tails (Read-Tail $installOut $max) (Read-Tail $installErr $max)
  if ($t) { return $t }
  return '（暂无安装日志）'
}

function Find-Node {
  # 便携包自带的 Node 运行时优先（解压即用，不依赖本机安装 Node.js）
  $bundled = Join-Path $base 'runtime\node.exe'
  if (Test-Path -LiteralPath $bundled) { return $bundled }
  $cands = New-Object System.Collections.ArrayList
  $cmd = Get-Command node.exe -ErrorAction SilentlyContinue
  if ($cmd -and $cmd.Source) { [void]$cands.Add($cmd.Source) }
  $fixed = @(
    (Join-Path $env:ProgramFiles 'nodejs\node.exe'),
    (Join-Path $env:LOCALAPPDATA 'Programs\nodejs\node.exe'),
    (Join-Path $env:USERPROFILE '.volta\bin\node.exe'),
    (Join-Path $env:USERPROFILE 'scoop\apps\nodejs\current\node.exe'),
    (Join-Path $env:USERPROFILE 'scoop\apps\nodejs-lts\current\node.exe'),
    (Join-Path $env:APPDATA 'fnm\aliases\default\node.exe')
  )
  if (${env:ProgramFiles(x86)}) { $fixed += (Join-Path ${env:ProgramFiles(x86)} 'nodejs\node.exe') }
  foreach ($p in $fixed) { if ($p) { [void]$cands.Add($p) } }
  # WorkBuddy 自带运行环境
  $wb = Join-Path $env:USERPROFILE '.workbuddy\binaries\node\versions'
  if (Test-Path -LiteralPath $wb) {
    foreach ($d in (Get-ChildItem -LiteralPath $wb -Directory)) { [void]$cands.Add((Join-Path $d.FullName 'node.exe')) }
  }
  # nvm 目录
  foreach ($nv in @($env:NVM_HOME, (Join-Path $env:APPDATA 'nvm'))) {
    if ($nv -and (Test-Path -LiteralPath $nv)) {
      foreach ($d in (Get-ChildItem -LiteralPath $nv -Directory -Filter 'v*')) { [void]$cands.Add((Join-Path $d.FullName 'node.exe')) }
    }
  }
  foreach ($c in ($cands | Select-Object -Unique)) {
    if (Test-Path -LiteralPath $c) { return $c }
  }
  return ''
}

function Test-DepsReady {
  & $node --input-type=module -e "import('classic-level').then(()=>import('undici')).then(()=>process.exit(0)).catch(()=>process.exit(2))" *> $null
  return ($LASTEXITCODE -eq 0)
}

# 读取当前 Windows 用户的系统代理（Internet 选项），交给程序走代理访问 Steam；
# 程序自己也会尝试读取，这里先读一次免得每次启动都去查注册表。
function Get-SystemProxyUrl {
  try {
    $p = Get-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Internet Settings' -ErrorAction SilentlyContinue
    if (-not $p -or [int]$p.ProxyEnable -ne 1 -or -not $p.ProxyServer) { return '' }
    $s = [string]$p.ProxyServer
    if ($s -match '=') {
      $map = @{}
      foreach ($part in $s.Split(';')) {
        $kv = $part.Split('=', 2)
        if ($kv.Count -eq 2) { $map[$kv[0].Trim().ToLower()] = $kv[1].Trim() }
      }
      if ($map['https']) { $s = $map['https'] } elseif ($map['http']) { $s = $map['http'] } else { return '' }
    }
    if ($s -match '^socks') { return '' }
    if ($s -notmatch '^https?://') { $s = 'http://' + $s }
    return $s
  } catch { return '' }
}

function Install-Deps {
  Remove-Item -LiteralPath $installOut, $installErr -Force -ErrorAction SilentlyContinue
  # 上次失败可能留下半截 node_modules，npm 清理时会 EPERM；先自己移走再全新安装
  $nm = Join-Path $base 'node_modules'
  if (Test-Path -LiteralPath $nm) {
    Remove-Item -LiteralPath $nm -Recurse -Force -ErrorAction SilentlyContinue
    if (Test-Path -LiteralPath $nm) {
      $bak = Join-Path $base ('node_modules.old-' + (Get-Date -Format 'yyyyMMdd-HHmmss'))
      Move-Item -LiteralPath $nm -Destination $bak -ErrorAction SilentlyContinue
    }
  }
  $npmCli = Join-Path $nodeDir 'node_modules\npm\bin\npm-cli.js'
  $p = $null
  if (Test-Path -LiteralPath $npmCli) {
    $line = '"' + $npmCli + '" install --no-audit --no-fund --loglevel=warn'
    $p = Start-Process -FilePath $node -ArgumentList $line -WorkingDirectory $base -WindowStyle Hidden -RedirectStandardOutput $installOut -RedirectStandardError $installErr -PassThru
  } else {
    $npmCmd = Get-Command npm.cmd -ErrorAction SilentlyContinue
    if ($npmCmd -and $npmCmd.Source) {
      $line = '/c ""' + $npmCmd.Source + '" install --no-audit --no-fund --loglevel=warn"'
      $p = Start-Process -FilePath $env:ComSpec -ArgumentList $line -WorkingDirectory $base -WindowStyle Hidden -RedirectStandardOutput $installOut -RedirectStandardError $installErr -PassThru
    }
  }
  if (-not $p) { return -1 }
  if (-not $p.WaitForExit(300000)) {
    try { $p.Kill() } catch { }
    return 124
  }
  return $p.ExitCode
}

$fromExplorer = Test-FromExplorer
$activeUrl = Get-ActiveUrl

if ($Stop) {
  if ($fromExplorer) { Hide-OwnConsole }
  if (-not $activeUrl) {
    Show-Box 'Steam 分组助手当前没有在运行。' 'Information'
    exit 0
  }
  try {
    $req = [System.Net.HttpWebRequest]::Create($activeUrl + '/api/shutdown')
    $req.Method = 'POST'
    $req.ContentType = 'application/json'
    $req.Timeout = 3000
    $req.Proxy = New-Object System.Net.WebProxy
    $body = [System.Text.Encoding]::UTF8.GetBytes('{}')
    $req.ContentLength = $body.Length
    $s = $req.GetRequestStream()
    $s.Write($body, 0, $body.Length)
    $s.Close()
    $resp = $req.GetResponse()
    $code = [int]$resp.StatusCode
    $resp.Close()
    if ($code -eq 200) {
      Show-Box '已停止 Steam 分组助手，可以关闭浏览器页面了。' 'Information'
    } else {
      Show-Box ("停止失败（HTTP $code）。可以关闭启动时的窗口，或在任务管理器里结束 node.exe。") 'Exclamation'
    }
  } catch {
    Show-Box ('停止失败：' + $_.Exception.Message) 'Exclamation'
  }
  exit 0
}

# 已经在运行：直接打开页面，不再启动第二个
if ($activeUrl) {
  if ($fromExplorer) { Hide-OwnConsole }
  if (-not $noBrowser) { Start-Process $activeUrl }
  exit 0
}

New-Item -ItemType Directory -Force -Path $dataDir | Out-Null
# 日志滚动：只保留上一次运行的日志（launcher.prev*.log），避免日志越积越大
$prevOut = Join-Path $dataDir 'launcher.prev.log'
$prevErr = Join-Path $dataDir 'launcher.prev.err.log'
if (Test-Path -LiteralPath $outLog) { Copy-Item -LiteralPath $outLog -Destination $prevOut -Force; Remove-Item -LiteralPath $outLog -Force }
if (Test-Path -LiteralPath $errLog) { Copy-Item -LiteralPath $errLog -Destination $prevErr -Force; Remove-Item -LiteralPath $errLog -Force }
Remove-WebMarks

$node = Find-Node
if (-not $node) {
  if ($fromExplorer) { Hide-OwnConsole }
  Show-Box ("没有找到 Node.js。`r`n`r`n请到 https://nodejs.org/zh-cn/download 下载 LTS 版本，安装时保持默认选项，装完后重新运行 launcher.ps1。") 'Exclamation'
  exit 1
}

# 关键：把 node 所在目录放到 PATH 最前面。
# 从资源管理器启动时 PATH 里往往没有 node（本启动器会去 WorkBuddy/nvm 等目录找），
# 而 npm 安装依赖时执行 node-gyp-build 等脚本需要 cmd 里能直接找到 node，否则报「'node' 不是内部或外部命令」。
$nodeDir = Split-Path -Parent $node
$env:Path = $nodeDir + ';' + $env:Path
$verText = (& $node -p "process.versions.node" 2>$null | Out-String).Trim()
$major = 0
try { $major = [int]($verText.Split('.')[0]) } catch { $major = 0 }
if ($major -lt 22) {
  if ($fromExplorer) { Hide-OwnConsole }
  Show-Box ("当前 Node.js 版本过低（检测到 " + $verText + "），需要 22 或更新版本。`r`n`r`n请到 https://nodejs.org/zh-cn/download 下载安装 LTS 版本后重试。") 'Exclamation'
  exit 1
}

# 首次运行：安装依赖（用 node 自带的 npm-cli.js；期间保持控制台可见，安装完再隐藏）
Push-Location -LiteralPath $base
$depsOk = Test-DepsReady
if (-not $depsOk) {
  if ($fromExplorer) {
    Write-Host ''
    Write-Host '  首次运行：正在安装依赖（需要联网，通常几秒到几十秒），请稍候...'
  }
  $code = Install-Deps
  $depsOk = Test-DepsReady
  if (-not $depsOk) {
    Pop-Location
    $msg = "依赖安装失败（退出码 " + $code + "）。请检查网络后重试；如果这台电脑里的 Node.js 不带 npm，请重新安装 Node.js 22+ 官方版本。`r`n`r`n" + (Read-InstallTail 1000) + "`r`n`r`n详细日志：" + $installOut + " / " + $installErr
    if ($fromExplorer) { Hide-OwnConsole }
    Show-Box $msg 'Exclamation'
    exit 1
  }
}
Pop-Location

if ($fromExplorer) { Hide-OwnConsole }

# 隐藏窗口、直接启动 node server/index.js（不经过 cmd / start.bat）
$env:SG_NO_OPEN = '1'
$sysProxy = Get-SystemProxyUrl
if ($sysProxy) { $env:SG_SYSTEM_PROXY = $sysProxy } else { Remove-Item Env:SG_SYSTEM_PROXY -ErrorAction SilentlyContinue }
$proc = Start-Process -FilePath $node -ArgumentList 'server/index.js' -WorkingDirectory $base -WindowStyle Hidden -RedirectStandardOutput $outLog -RedirectStandardError $errLog -PassThru
if (-not $proc) {
  Show-Box ("启动 node 失败。`r`n`r`n详细日志：" + $outLog) 'Exclamation'
  exit 1
}

# 最多等 5 分钟（首次运行可能较慢）；起来后打开浏览器
for ($i = 0; $i -lt 750; $i++) {
  Start-Sleep -Milliseconds 400
  $u = Get-ActiveUrl
  if ($u) {
    if (-not $noBrowser) { Start-Process $u }
    exit 0
  }
  if ($proc.HasExited) {
    $msg = "程序启动后很快退出了（退出码 " + $proc.ExitCode + "）。日志：" + "`r`n`r`n" + (Read-LogsTail 1400) + "`r`n`r`n详细日志：" + $outLog + " / " + $errLog
    Show-Box $msg 'Exclamation'
    exit 1
  }
}

$msg = "等了 5 分钟还没启动成功，已放弃等待。请查看日志：" + "`r`n`r`n" + (Read-LogsTail 1400) + "`r`n`r`n详细日志：" + $outLog + " / " + $errLog
Show-Box $msg 'Exclamation'
exit 1
