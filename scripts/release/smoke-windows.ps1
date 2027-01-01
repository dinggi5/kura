# Windows 설치본 점검 — 새로 설치, 사이드카가 도는 중에 업데이트 방식으로 교체, 앱 실행, 제거.
param([Parameter(Mandatory)][string]$Dir)
$ErrorActionPreference = 'Stop'

function Assert($ok, $msg) {
  if (-not $ok) { throw "FAIL: $msg" }
  Write-Host "ok  $msg"
}
function Run($exe, $argList, $sec = 180) {
  $p = Start-Process $exe -ArgumentList $argList -PassThru
  $null = $p.Handle
  if (-not $p.WaitForExit($sec * 1000)) { $p.Kill(); throw "FAIL: timeout: $exe $argList" }
  Assert ($p.ExitCode -eq 0) "exit 0: $(Split-Path $exe -Leaf) $argList"
}
function Wait-Until($sec, [scriptblock]$cond) {
  for ($i = 0; $i -lt $sec * 2; $i++) { if (& $cond) { return $true }; Start-Sleep -Milliseconds 500 }
  return $false
}
# AI 도구처럼 표준 입력을 열어 둔 채 MCP 서버를 띄운다.
function Start-Mcp($exe) {
  $psi = [Diagnostics.ProcessStartInfo]::new($exe)
  $psi.RedirectStandardInput = $true
  $psi.RedirectStandardOutput = $true
  $psi.UseShellExecute = $false
  return [Diagnostics.Process]::Start($psi)
}
function Ask-Version($proc) {
  $proc.StandardInput.WriteLine('{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"smoke","version":"1"}}}')
  $line = $proc.StandardOutput.ReadLineAsync()
  if (-not $line.Wait(20000)) { throw 'FAIL: kura-mcp did not answer' }
  return ($line.Result | ConvertFrom-Json).result.serverInfo.version
}

$setup = @(Get-ChildItem $Dir -Filter 'Kura_*_x64-setup.exe')
Assert ($setup.Count -eq 1) 'one installer'
$setup = $setup[0]
$version = $setup.Name -replace '^Kura_(.+)_x64-setup\.exe$', '$1'
$want = (Get-Content (Join-Path $Dir 'SHA256SUMS')).Split(' ')[0]
Assert ((Get-FileHash $setup.FullName -Algorithm SHA256).Hash -eq $want) 'installer matches SHA256SUMS'

$app = Join-Path $env:LOCALAPPDATA 'Kura'
$uninstKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Kura'
$runKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$exes = 'kura.exe', 'kura-mcp.exe', 'kura-cli.exe'

# 지갑 폴더가 설치·교체·제거를 거쳐도 그대로인지 보는 표식.
$wallet = Join-Path $env:USERPROFILE '.kura'
New-Item -ItemType Directory -Force $wallet | Out-Null
$marker = Join-Path $wallet 'smoke-marker'
Set-Content $marker 'keep'

Run $setup.FullName '/S'
foreach ($f in $exes) { Assert (Test-Path "$app\$f") "installed $f" }
Assert (-not (Test-Path "$app\kura.mcpb")) 'macOS-only extension is not bundled'
Assert ((Get-ItemProperty $uninstKey).DisplayVersion -eq $version) "registered $version"
Assert ((& "$app\kura-cli.exe" --version) -match [regex]::Escape($version)) 'kura-cli version'

# 끝에 한 바이트를 붙여 옛 버전을 흉내 낸다. 그래야 교체된 파일과 비켜 둔 파일의 사본을 가릴 수 있다.
$fresh = (Get-FileHash "$app\kura-mcp.exe").Hash
$stream = [IO.File]::Open("$app\kura-mcp.exe", 'Append'); $stream.WriteByte(0); $stream.Close()
Assert ((Get-FileHash "$app\kura-mcp.exe").Hash -ne $fresh) 'kura-mcp.exe marked as old'
$mcp = Start-Mcp "$app\kura-mcp.exe"
Assert ((Ask-Version $mcp) -eq $version) 'kura-mcp handshake'

# 업데이터가 넘기는 인자 그대로(/R 제외) 교체한다. 옛 서버는 살아 있고 새 파일은 제자리에 있어야 한다.
Run $setup.FullName '/P /UPDATE /ARGS'
Assert (-not $mcp.HasExited) 'running kura-mcp survives the update'
Assert ((Get-FileHash "$app\kura-mcp.exe").Hash -eq $fresh) 'kura-mcp.exe was replaced'
Assert (@(Get-ChildItem $app -Filter 'kura-mcp.old-*').Count -eq 1) 'previous kura-mcp set aside'
$next = Start-Mcp "$app\kura-mcp.exe"
Assert ((Ask-Version $next) -eq $version) 'new kura-mcp handshake'
$next.Kill(); $next.WaitForExit()
$mcp.Kill(); $mcp.WaitForExit()
Run $setup.FullName '/P /UPDATE /ARGS'
Assert (@(Get-ChildItem $app -Filter '*.old-*').Count -eq 0) 'set-aside files cleaned on next update'

$gui = Start-Process "$app\kura.exe" -PassThru
Start-Sleep -Seconds 10
Assert (-not $gui.HasExited) 'kura.exe stays running'

# 앱과 서버가 켜진 채로 제거한다.
$mcp = Start-Mcp "$app\kura-mcp.exe"
$null = Ask-Version $mcp
if (-not (Test-Path $runKey)) { New-Item $runKey -Force | Out-Null }
New-ItemProperty $runKey -Name Kura -Value "`"$app\kura.exe`" --background" -Force | Out-Null
Run "$app\uninstall.exe" '/S'
Assert (Wait-Until 60 { -not (Test-Path $app) }) 'install folder removed'
Assert ($gui.HasExited -and $mcp.HasExited) 'no Kura process left'
Assert (Wait-Until 20 { -not (Test-Path $uninstKey) }) 'uninstall entry removed'
Assert ((Get-Item $runKey).Property -notcontains 'Kura') 'autostart entry removed'
Assert ((Get-Content $marker) -eq 'keep') 'wallet folder untouched'
Write-Host 'smoke test passed'
