$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
Set-Location $repo

Write-Host 'Building the deadTorrent desktop executable...'
& npx tauri build --no-bundle
if ($LASTEXITCODE -ne 0) { throw "Tauri release build failed with exit code $LASTEXITCODE" }

$appExe = Join-Path $repo 'src-tauri\target\release\deadtorrent.exe'
if (-not (Test-Path -LiteralPath $appExe -PathType Leaf)) { throw "Release executable not found: $appExe" }

$stage = Join-Path $env:TEMP "deadTorrent-portable-$PID"
$tempRoot = [System.IO.Path]::GetFullPath($env:TEMP).TrimEnd('\') + '\'
$stageFull = [System.IO.Path]::GetFullPath($stage)
if (-not $stageFull.StartsWith($tempRoot, [System.StringComparison]::OrdinalIgnoreCase)) { throw 'Refusing to package outside the temporary directory.' }
New-Item -ItemType Directory -Path $stageFull -Force | Out-Null
Copy-Item -LiteralPath $appExe -Destination (Join-Path $stageFull 'deadTorrent.exe') -Force
Copy-Item -LiteralPath (Join-Path $repo 'src\assets\anarchy-logo.png') -Destination (Join-Path $stageFull 'deadtorrent-logo.png') -Force

$bootstrapper = Join-Path $stageFull 'MicrosoftEdgeWebView2Setup.exe'
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
Invoke-WebRequest -Uri 'https://go.microsoft.com/fwlink/p/?LinkId=2124703' -OutFile $bootstrapper
$verifyScript = Join-Path $stageFull 'verify-bootstrapper.ps1'
@'
param([string]$File)
Import-Module (Join-Path $env:WINDIR 'System32\WindowsPowerShell\v1.0\Modules\Microsoft.PowerShell.Security\Microsoft.PowerShell.Security.psd1')
$signature = Get-AuthenticodeSignature -FilePath $File
if ($signature.Status -ne 'Valid' -or $signature.SignerCertificate.Subject -notmatch 'Microsoft Corporation') { exit 1 }
'@ | Set-Content -LiteralPath $verifyScript -Encoding UTF8
& "$env:WINDIR\System32\WindowsPowerShell\v1.0\powershell.exe" -NoLogo -NoProfile -ExecutionPolicy Bypass -File $verifyScript $bootstrapper
if ($LASTEXITCODE -ne 0) { throw 'The downloaded WebView2 bootstrapper does not have a valid Microsoft signature.' }

@'
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing
[System.Windows.Forms.Application]::EnableVisualStyles()

$form = New-Object System.Windows.Forms.Form
$form.Text = 'deadTorrent'
$form.FormBorderStyle = 'None'
$form.StartPosition = 'CenterScreen'
$form.ClientSize = New-Object System.Drawing.Size(440, 270)
$form.BackColor = [System.Drawing.Color]::FromArgb(13, 17, 23)
$form.ForeColor = [System.Drawing.Color]::FromArgb(230, 237, 243)
$form.TopMost = $true
$form.ShowInTaskbar = $false

$logo = New-Object System.Windows.Forms.PictureBox
$logo.Location = New-Object System.Drawing.Point(32, 31)
$logo.Size = New-Object System.Drawing.Size(44, 44)
$logo.SizeMode = 'Zoom'
$logo.Image = [System.Drawing.Image]::FromFile((Join-Path $PSScriptRoot 'deadtorrent-logo.png'))
$form.Controls.Add($logo)

$brand = New-Object System.Windows.Forms.Label
$brand.Text = 'deadTorrent'
$brand.Font = New-Object System.Drawing.Font('Segoe UI Semibold', 16, [System.Drawing.FontStyle]::Bold)
$brand.Location = New-Object System.Drawing.Point(88, 32)
$brand.Size = New-Object System.Drawing.Size(300, 27)
$form.Controls.Add($brand)

$sub = New-Object System.Windows.Forms.Label
$sub.Text = 'PORTABLE PEER-TO-PEER CLIENT'
$sub.Font = New-Object System.Drawing.Font('Consolas', 8)
$sub.ForeColor = [System.Drawing.Color]::FromArgb(125, 143, 161)
$sub.Location = New-Object System.Drawing.Point(90, 62)
$sub.Size = New-Object System.Drawing.Size(300, 18)
$form.Controls.Add($sub)

$message = New-Object System.Windows.Forms.Label
$message.Text = 'Preparing the torrent session'
$message.Font = New-Object System.Drawing.Font('Segoe UI', 10)
$message.Location = New-Object System.Drawing.Point(32, 133)
$message.Size = New-Object System.Drawing.Size(376, 23)
$form.Controls.Add($message)

$bar = New-Object System.Windows.Forms.ProgressBar
$bar.Location = New-Object System.Drawing.Point(32, 170)
$bar.Size = New-Object System.Drawing.Size(376, 7)
$bar.Style = 'Continuous'
$bar.Minimum = 0
$bar.Maximum = 100
$bar.Value = 8
$form.Controls.Add($bar)

$status = New-Object System.Windows.Forms.Label
$status.Text = 'STARTING'
$status.Font = New-Object System.Drawing.Font('Consolas', 8)
$status.ForeColor = [System.Drawing.Color]::FromArgb(125, 143, 161)
$status.Location = New-Object System.Drawing.Point(32, 190)
$status.Size = New-Object System.Drawing.Size(376, 18)
$form.Controls.Add($status)

function Set-Stage([int]$value, [string]$text, [string]$state) {
  $bar.Value = [Math]::Max($bar.Minimum, [Math]::Min($bar.Maximum, $value))
  $message.Text = $text
  $status.Text = $state.ToUpperInvariant()
  [System.Windows.Forms.Application]::DoEvents()
}

function Get-WebViewRuntimeVersion {
  $client = '{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}'
  $paths = @(
    "HKLM:\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\$client",
    "HKCU:\Software\Microsoft\EdgeUpdate\Clients\$client"
  )
  foreach ($path in $paths) {
    $pv = (Get-ItemProperty -LiteralPath $path -Name pv -ErrorAction SilentlyContinue).pv
    if ($pv -and $pv -ne '0.0.0.0') { return $pv }
  }
  return $null
}

$app = $null
try {
  $form.Show()
  Set-Stage 18 'Checking the WebView2 runtime' 'CHECKING DEPENDENCIES'
  if (-not (Get-WebViewRuntimeVersion)) {
    Set-Stage 24 'Downloading and installing WebView2' 'MICROSOFT WEBVIEW2'
    $bar.Style = 'Marquee'
    $bar.MarqueeAnimationSpeed = 24
    $setup = Start-Process -FilePath (Join-Path $PSScriptRoot 'MicrosoftEdgeWebView2Setup.exe') -ArgumentList '/silent /install' -PassThru -WindowStyle Hidden
    while (-not $setup.HasExited) { [System.Windows.Forms.Application]::DoEvents(); Start-Sleep -Milliseconds 100 }
    if ($setup.ExitCode -notin @(0, 3010)) { throw "WebView2 setup failed with exit code $($setup.ExitCode)." }
    $bar.Style = 'Continuous'
    Set-Stage 72 'WebView2 is ready' 'DEPENDENCY READY'
  } else {
    Set-Stage 72 'WebView2 is ready' 'DEPENDENCY READY'
  }

  Set-Stage 84 'Starting the torrent engine' 'STARTING SESSION'
  $app = Start-Process -FilePath (Join-Path $PSScriptRoot 'deadTorrent.exe') -PassThru -WorkingDirectory $PSScriptRoot
  $deadline = [DateTime]::UtcNow.AddSeconds(20)
  while (-not $app.HasExited -and $app.MainWindowHandle -eq [IntPtr]::Zero -and [DateTime]::UtcNow -lt $deadline) {
    $app.Refresh()
    [System.Windows.Forms.Application]::DoEvents()
    Start-Sleep -Milliseconds 100
  }
  if ($app.HasExited) { throw "deadTorrent exited during startup with code $($app.ExitCode)." }
  Set-Stage 100 'Session ready' 'READY'
  Start-Sleep -Milliseconds 180
  $form.Close()
  $app.WaitForExit()
} catch {
  $form.Close()
  [System.Windows.Forms.MessageBox]::Show($_.Exception.Message, 'deadTorrent startup error', 'OK', 'Error') | Out-Null
  exit 1
} finally {
  if ($logo.Image) { $logo.Image.Dispose() }
  $form.Dispose()
}
'@ | Set-Content -LiteralPath (Join-Path $stageFull 'launch.ps1') -Encoding UTF8

$artifactDir = Join-Path $repo 'artifacts'
New-Item -ItemType Directory -Path $artifactDir -Force | Out-Null
$target = Join-Path $artifactDir 'deadTorrent-0.15.0-portable.exe'
if (Test-Path -LiteralPath $target) {
  try { Remove-Item -LiteralPath $target -Force -ErrorAction Stop }
  catch {
    $target = Join-Path $artifactDir 'deadTorrent-0.15.0-portable-updated.exe'
    if (Test-Path -LiteralPath $target) { Remove-Item -LiteralPath $target -Force -ErrorAction Stop }
    Write-Host 'The previous portable EXE is in use; writing the update as deadTorrent-0.15.0-portable-updated.exe.'
  }
}
$sed = Join-Path $stageFull 'deadTorrent-portable.sed'
$sedContents = @"
[Version]
Class=IEXPRESS
SEDVersion=3
[Options]
PackagePurpose=InstallApp
ShowInstallProgramWindow=0
HideExtractAnimation=0
UseLongFileName=1
InsideCompressed=0
CAB_FixedSize=0
CAB_ResvCodeSigning=0
RebootMode=N
InstallPrompt=
DisplayLicense=
FinishMessage=
TargetName=$target
FriendlyName=deadTorrent Portable
AppLaunched=powershell.exe -NoLogo -NoProfile -WindowStyle Hidden -ExecutionPolicy Bypass -STA -File launch.ps1
PostInstallCmd=<None>
AdminQuietInstCmd=
UserQuietInstCmd=
SourceFiles=SourceFiles
[SourceFiles]
SourceFiles0=$stageFull\
[SourceFiles0]
%FILE0%=deadTorrent.exe
%FILE1%=deadtorrent-logo.png
%FILE2%=MicrosoftEdgeWebView2Setup.exe
%FILE3%=launch.ps1
[Strings]
FILE0=deadTorrent.exe
FILE1=deadtorrent-logo.png
FILE2=MicrosoftEdgeWebView2Setup.exe
FILE3=launch.ps1
"@
Set-Content -LiteralPath $sed -Value $sedContents -Encoding ASCII
& "$env:WINDIR\System32\iexpress.exe" /N /Q $sed
if ($LASTEXITCODE -ne 0) { throw "IExpress failed with exit code $LASTEXITCODE" }
$deadline = [DateTime]::UtcNow.AddMinutes(3)
$lastSize = -1
$stableSizeChecks = 0
while ([DateTime]::UtcNow -lt $deadline) {
  if (Test-Path -LiteralPath $target -PathType Leaf) {
    $size = (Get-Item -LiteralPath $target).Length
    if ($size -gt 1MB -and $size -eq $lastSize) { $stableSizeChecks++ } else { $stableSizeChecks = 0 }
    if ($stableSizeChecks -ge 3) { break }
    $lastSize = $size
  }
  Start-Sleep -Seconds 1
}
if (-not (Test-Path -LiteralPath $target -PathType Leaf) -or (Get-Item -LiteralPath $target).Length -le 1MB) { throw 'IExpress finished without producing a complete portable EXE.' }

Write-Host "Portable executable created: $target"
Write-Host "Size: $([Math]::Round((Get-Item -LiteralPath $target).Length / 1MB, 1)) MiB"

if ($stageFull.StartsWith($tempRoot, [System.StringComparison]::OrdinalIgnoreCase) -and (Test-Path -LiteralPath $stageFull)) {
  Remove-Item -LiteralPath $stageFull -Recurse -Force
}
