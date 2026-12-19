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
$noBrowser = ($env:SG_NO_BROWSER -eq '1')

# 从资源管理器（右键「使用 PowerShell 运行」/快捷方式）拉起时，立刻隐藏这个 PowerShell 窗口；
# 在终端里手动运行时（父进程是终端）保持窗口不动。
function Hide-OwnConsoleIfFromExplorer {
  try {
    $me = Get-CimInstance Win32_Process -Filter "ProcessId=$PID"
    if (-not $me) { return }
    $parent = Get-CimInstance Win32_Process -Filter ("ProcessId=" + $me.ParentProcessId)
    if ($parent -and $parent.Name -ieq 'explorer.exe') {
      Add-Type -Namespace SGLauncher -Name Native -MemberDefinition '[DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr hWnd, int nCmdShow);'
      $h = (Get-Process -Id $PID).MainWindowHandle
      if ($h -ne [IntPtr]::Zero) { [void][SGLauncher.Native]::ShowWindow($h, 0) }
    }
  } catch { }
}

function Test-AppUp([string]$u) {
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
    if ($txt -match '"ok"\s*:\s*true') { return $true }
  } catch { }
  return $false
}

function Get-ActiveUrl {
  $rf = Join-Path $dataDir 'runtime.json'
  if (Test-Path -LiteralPath $rf) {
    try {
      $j = Get-Content -LiteralPath $rf -Raw -Encoding UTF8 | ConvertFrom-Json
      if ($j.url -and (Test-AppUp ([string]$j.url))) { return [string]$j.url }
    } catch { }
  }
  if (Test-AppUp 'http://127.0.0.1:5178') { return 'http://127.0.0.1:5178' }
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

function Read-LogsTail([int]$max) {
  $a = Read-Tail $outLog $max
  $b = Read-Tail $errLog $max
  if ($a -and $b) { return ($a.TrimEnd() + "`r`n--- 错误输出 ---`r`n" + $b.TrimEnd()) }
  if ($a) { return $a.TrimEnd() }
  if ($b) { return $b.TrimEnd() }
  return '（暂无日志）'
}

function Find-Node {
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

$activeUrl = Get-ActiveUrl

if ($Stop) {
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

Hide-OwnConsoleIfFromExplorer

# 已经在运行：直接打开页面，不再启动第二个
if ($activeUrl) {
  if (-not $noBrowser) { Start-Process $activeUrl }
  exit 0
}

New-Item -ItemType Directory -Force -Path $dataDir | Out-Null
Remove-Item -LiteralPath $outLog -Force
Remove-Item -LiteralPath $errLog -Force

$node = Find-Node
if (-not $node) {
  Show-Box ("没有找到 Node.js。`r`n`r`n请到 https://nodejs.org/zh-cn/download 下载 LTS 版本，安装时保持默认选项，装完后重新运行 launcher.ps1。") 'Exclamation'
  exit 1
}

$nodeDir = Split-Path -Parent $node
$verText = (& $node -p "process.versions.node" 2>$null | Out-String).Trim()
$major = 0
try { $major = [int]($verText.Split('.')[0]) } catch { $major = 0 }
if ($major -lt 22) {
  Show-Box ("当前 Node.js 版本过低（检测到 " + $verText + "），需要 22 或更新版本。`r`n`r`n请到 https://nodejs.org/zh-cn/download 下载安装 LTS 版本后重试。") 'Exclamation'
  exit 1
}

# 首次运行：安装依赖（用 node 自带的 npm-cli.js，不经过 cmd）
$pkgDir = Join-Path $base 'node_modules\classic-level'
if (-not (Test-Path -LiteralPath $pkgDir)) {
  $npmCli = Join-Path $nodeDir 'node_modules\npm\bin\npm-cli.js'
  if (Test-Path -LiteralPath $npmCli) {
    Push-Location $base
    & $node $npmCli install --no-audit --no-fund 2>&1 | Out-File -FilePath $outLog -Encoding UTF8 -Append
    Pop-Location
  }
  if (-not (Test-Path -LiteralPath $pkgDir)) {
    $msg = "依赖安装失败（或缺少 npm）。请检查网络后重试。`r`n`r`n" + (Read-LogsTail 1200) + "`r`n详细日志：" + $outLog
    Show-Box $msg 'Exclamation'
    exit 1
  }
}

# 隐藏窗口、直接启动 node server/index.js（不经过 cmd / start.bat）
$env:SG_NO_OPEN = '1'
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
