# Detached update helper. Builds the new version while the launcher keeps running; only after a
# successful build does it wait for the launcher to exit, install, and relaunch. Any failure
# leaves the installed version untouched.
param([int]$LauncherPid, [string]$Src, [string]$Exe, [string]$Dir)
$ErrorActionPreference = 'Continue'
$log = Join-Path $Dir 'update.log'
$statusFile = Join-Path $Dir 'update.status'
function Status($s) { Set-Content -Path $statusFile -Value $s -Encoding ascii }
function Log($m) { Add-Content -Path $log -Value $m -Encoding utf8 }
function Step($title, $cmd) {
  Log ""; Log "> $title"
  # A batch file avoids PowerShell's argument quoting for cmd.exe; output streams live into the log.
  $bat = Join-Path $Dir 'update-step.cmd'
  Set-Content -Path $bat -Encoding ascii -Value @("@echo off", "cd /d `"$Src`"", "call $cmd >> `"$log`" 2>&1", "exit /b %errorlevel%")
  & cmd.exe /d /c $bat
  if ($LASTEXITCODE -ne 0) { throw "$title failed (exit code $LASTEXITCODE)" }
}
try {
  Remove-Item (Join-Path $Dir 'update.go') -ErrorAction SilentlyContinue
  Set-Content -Path $log -Value "Update started $(Get-Date) (PowerShell $($PSVersionTable.PSVersion))" -Encoding utf8
  Status 'building'
  $branch = (git -C $Src rev-parse --abbrev-ref HEAD).Trim()
  if ($branch -ne 'master') { throw "Source folder is on '$branch', not master. Switch it to master and retry." }
  Step 'git pull' 'git pull --ff-only origin master'
  $env:APP_RUNNER_SHA = (git -C $Src rev-parse HEAD).Trim()
  Log "Building commit $($env:APP_RUNNER_SHA)"
  Step 'npm ci' 'npm ci'
  Step 'build installer' 'npm run tauri build'
  $installer = Get-ChildItem -Path $Src -Recurse -Filter '*-setup.exe' -ErrorAction SilentlyContinue |
    Where-Object { $_.FullName -like '*bundle*nsis*' } | Sort-Object LastWriteTime -Descending | Select-Object -First 1
  if (-not $installer) { throw 'Build finished but no installer was found.' }
  Log "Built $($installer.Name)"
  Status 'ready'
  # Install only after the launcher's restart button writes update.go. If the launcher quits any
  # other way (including "Later" followed by a normal quit), do nothing.
  $go = Join-Path $Dir 'update.go'
  while (-not (Test-Path $go)) {
    if (-not (Get-Process -Id $LauncherPid -ErrorAction SilentlyContinue)) { Status 'cancelled'; exit 0 }
    Start-Sleep -Milliseconds 500
  }
  Remove-Item $go -ErrorAction SilentlyContinue
  Wait-Process -Id $LauncherPid -ErrorAction SilentlyContinue
  Status 'installing'
  Log "Installing..."
  $p = Start-Process -FilePath $installer.FullName -ArgumentList '/S' -Wait -PassThru
  if ($p.ExitCode -ne 0) { throw "Installer exited with code $($p.ExitCode)" }
  Status 'done'
  Start-Process -FilePath $Exe
} catch {
  Log "ERROR: $_"
  Status 'failed'
  # If the launcher already exited, bring the old version back.
  if (-not (Get-Process -Id $LauncherPid -ErrorAction SilentlyContinue)) { Start-Process -FilePath $Exe }
}
