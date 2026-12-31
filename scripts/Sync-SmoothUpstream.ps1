<#
.SYNOPSIS
    Automatically syncs upstream fursonek/smooth releases, rebases local custom patches in an isolated
    git worktree, runs tests + release build, and silently hot-swaps the installed smooth.exe.

.NOTES
    Fail-closed by design: any rebase conflict, test failure, or build error aborts cleanly without
    touching the main repo branch or the currently running Smooth executable.
#>
[CmdletBinding()]
param(
    [string]$RepoDir = (Split-Path -Parent $PSScriptRoot),
    [string]$CustomBranch = 'feat/local-fixes',
    [string]$InstallDir = (Join-Path $env:LOCALAPPDATA 'Programs\Smooth'),
    [switch]$PushFork,
    [switch]$ForceRebuild,
    [switch]$RegisterTask,
    [switch]$UnregisterTask
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$TaskName = 'Smooth-Upstream-AutoSync'
$LogPath = Join-Path $RepoDir 'scripts\sync.log'

function Write-Log {
    param([string]$Message)
    $stamp = Get-Date -Format 'yyyy-MM-dd HH:mm:ss'
    $line = "[$stamp] $Message"
    Add-Content -Path $LogPath -Value $line -Encoding UTF8
    Write-Host $line
}

function Send-Toast {
    param([string]$Title, [string]$Body)
    try {
        [Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null
        [Windows.Data.Xml.Dom.XmlDocument, Windows.Data.Xml.Dom.XmlDocument, ContentType = WindowsRuntime] | Out-Null
        $escTitle = [System.Security.SecurityElement]::Escape($Title)
        $escBody = [System.Security.SecurityElement]::Escape($Body)
        $xml = New-Object Windows.Data.Xml.Dom.XmlDocument
        $xml.LoadXml("<toast><visual><binding template='ToastGeneric'><text>$escTitle</text><text>$escBody</text></binding></visual></toast>")
        $toast = [Windows.UI.Notifications.ToastNotification]::new($xml)
        [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier('{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\WindowsPowerShell\v1.0\powershell.exe').Show($toast)
    } catch {
        Write-Log "Toast notification skipped: $($_.Exception.Message)"
    }
}

if ($UnregisterTask) {
    Unregister-ScheduledTask -TaskName $TaskName -Confirm:$false -ErrorAction SilentlyContinue
    Write-Host "Removed scheduled task: $TaskName"
    return
}

if ($RegisterTask) {
    $pwsh = (Get-Command pwsh.exe -ErrorAction SilentlyContinue).Source
    if (-not $pwsh) { $pwsh = "$env:SystemRoot\System32\WindowsPowerShell\v1.0\powershell.exe" }
    $scriptPath = $MyInvocation.MyCommand.Path
    $argList = "-NoProfile -NonInteractive -ExecutionPolicy Bypass -File `"$scriptPath`" -RepoDir `"$RepoDir`" -CustomBranch `"$CustomBranch`" -InstallDir `"$InstallDir`""
    if ($PushFork) { $argList += ' -PushFork' }

    $pyw = (Get-Command pythonw.exe -ErrorAction SilentlyContinue).Source
    $hiddenWrapper = Join-Path $InstallDir 'Run-Hidden.pyw'
    if ($pyw -and (Test-Path $hiddenWrapper)) {
        $action = New-ScheduledTaskAction -Execute $pyw -Argument "`"$hiddenWrapper`" `"$pwsh`" $argList" -WorkingDirectory $RepoDir
    } else {
        $action = New-ScheduledTaskAction -Execute $pwsh -Argument "-WindowStyle Hidden $argList" -WorkingDirectory $RepoDir
    }
    $tLogon = New-ScheduledTaskTrigger -AtLogOn -User $env:USERNAME
    $tLogon.Delay = 'PT5M'
    $tDaily = New-ScheduledTaskTrigger -Daily -At '21:00'
    $settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -StartWhenAvailable -ExecutionTimeLimit (New-TimeSpan -Minutes 30) -MultipleInstances IgnoreNew
    Register-ScheduledTask -TaskName $TaskName -Action $action -Trigger @($tLogon, $tDaily) -Settings $settings -Description 'Sync fursonek/smooth upstream releases, rebase custom patches, and silently update local Smooth.' -Force | Out-Null
    Write-Host "Registered scheduled task: $TaskName (logon +5m & daily 21:00)"
    return
}

# Ensure cargo is on PATH even in non-interactive scheduled tasks
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
$cargoBin = Join-Path $cargoHome 'bin'
if ((Test-Path $cargoBin) -and ($env:PATH -notlike "*$cargoBin*")) {
    $env:PATH = "$cargoBin;$env:PATH"
}

Set-Location $RepoDir
Write-Log '=== Starting Smooth upstream sync check ==='

# 1. Fetch upstream refs and tags (fail softly if offline)
$fetchOut = & git fetch upstream --tags --prune 2>&1
if ($LASTEXITCODE -ne 0) {
    Write-Log "Fetch failed (offline or network error), skipping: $fetchOut"
    return
}

# 2. Find latest semantic release tag (vX.Y.Z)
$tags = & git tag -l 'v*' | Where-Object { $_ -match '^v\d+\.\d+\.\d+$' }
if (-not $tags) {
    Write-Log 'No upstream semver tags found; aborting.'
    return
}
$latestTag = $tags | Sort-Object { [version]($_ -replace '^v', '') } | Select-Object -Last 1
$latestCommit = (& git rev-parse "$latestTag^{commit}").Trim()

# Check if latestTag is already merged/rebased into CustomBranch
& git merge-base --is-ancestor $latestCommit $CustomBranch 2>$null
$alreadySynced = ($LASTEXITCODE -eq 0)

if ($alreadySynced -and -not $ForceRebuild) {
    Write-Log "Already up to date with upstream $latestTag ($($latestCommit.Substring(0,7)))."
    return
}

Write-Log "New upstream release detected: $latestTag ($($latestCommit.Substring(0,7))). Preparing isolated worktree..."

# Find previous upstream base of CustomBranch
$oldBase = (& git merge-base $CustomBranch upstream/main).Trim()
if (-not $oldBase) {
    Write-Log 'Could not determine merge-base with upstream/main.'
    exit 1
}

$wtDir = Join-Path $env:TEMP ("smooth-sync-wt-" + [guid]::NewGuid().ToString('N').Substring(0, 8))
$tempBranch = "sync-candidate-$($latestTag -replace '[^0-9A-Za-z._-]', '_')"

try {
    & git branch -D $tempBranch 2>$null | Out-Null
    & git worktree add -b $tempBranch $wtDir $CustomBranch 2>&1 | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "Failed to create worktree at $wtDir" }

    Push-Location $wtDir
    try {
        if (-not $alreadySynced) {
            Write-Log "Rebasing $CustomBranch commits ($($oldBase.Substring(0,7))..HEAD) onto $latestTag..."
            $rebaseOut = & git rebase --onto $latestCommit $oldBase $tempBranch 2>&1
            if ($LASTEXITCODE -ne 0) {
                $conflicts = & git diff --name-only --diff-filter=U 2>&1
                & git rebase --abort 2>$null | Out-Null
                Write-Log "CONFLICT while rebasing onto ${latestTag}: $conflicts"
                Write-Log ($rebaseOut -join "`n")
                Send-Toast 'Smooth 自动同步遇到冲突' "上游已发布 $latestTag，自动合入时存在代码冲突（$conflicts），已安全保留当前运行版本。"
                exit 2
            }
            Write-Log "Rebase onto $latestTag succeeded cleanly."
        }

        Write-Log 'Running workspace tests (fast profile)...'
        $testOut = & cargo test --profile fast --workspace 2>&1
        if ($LASTEXITCODE -ne 0) {
            Write-Log "Tests failed after rebasing onto ${latestTag}:"
            Write-Log (($testOut | Select-Object -Last 40) -join "`n")
            Send-Toast 'Smooth 自动更新测试失败' "上游 $latestTag 合入后单元测试未通过，已保留当前运行版本。"
            exit 3
        }

        Write-Log 'Building release binary...'
        $buildOut = & cargo build --release --bin smooth 2>&1
        if ($LASTEXITCODE -ne 0) {
            Write-Log "Release build failed:"
            Write-Log (($buildOut | Select-Object -Last 40) -join "`n")
            Send-Toast 'Smooth 自动更新构建失败' "上游 $latestTag Release 构建失败，已保留当前运行版本。"
            exit 4
        }

        $builtExe = Join-Path $wtDir 'target\release\smooth.exe'
        if (-not (Test-Path $builtExe)) { throw "Built binary missing: $builtExe" }

        $newHead = (& git rev-parse HEAD).Trim()
    } finally {
        Pop-Location
    }

    # Update local branches only when repo working tree is clean on CustomBranch
    $dirty = & git status --porcelain
    if (-not $dirty) {
        $curBranch = (& git rev-parse --abbrev-ref HEAD).Trim()
        if ($curBranch -eq $CustomBranch) {
            & git reset --hard $newHead | Out-Null
        } else {
            & git branch -f $CustomBranch $newHead | Out-Null
        }
        & git branch -f main upstream/main 2>$null | Out-Null
        Write-Log "Updated local branch $CustomBranch -> $($newHead.Substring(0,7))."

        if ($PushFork) {
            & git push origin main 2>&1 | Out-Null
            & git push origin $CustomBranch --force-with-lease 2>&1 | Out-Null
            Write-Log "Pushed main and $CustomBranch to origin."
        }
    } else {
        Write-Log 'Main working tree has uncommitted changes; skipping branch fast-forward, still updating binary.'
    }

    # Hot-swap installed smooth.exe silently
    New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
    $targetExe = Join-Path $InstallDir 'smooth.exe'
    $prevExe = Join-Path $InstallDir 'smooth.prev.exe'

    $wasRunning = [bool](Get-Process -Name smooth -ErrorAction SilentlyContinue)
    if ($wasRunning) {
        Write-Log 'Stopping running Smooth cleanly (--quit)...'
        if (Test-Path $targetExe) {
            & $targetExe --quit
        } else {
            & $builtExe --quit
        }
        for ($i = 0; $i -lt 50; $i++) {
            $procs = Get-Process -Name smooth -ErrorAction SilentlyContinue
            $unlocked = $true
            if (Test-Path $targetExe) {
                try {
                    $fs = [System.IO.File]::Open($targetExe, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Write, [System.IO.FileShare]::None)
                    $fs.Close()
                } catch {
                    $unlocked = $false
                }
            }
            if (-not $procs -and $unlocked) { break }
            Start-Sleep -Milliseconds 250
        }
    }

    if (Test-Path $targetExe) {
        Copy-Item -Path $targetExe -Destination $prevExe -Force
    }
    Copy-Item -Path $builtExe -Destination $targetExe -Force
    Write-Log "Installed updated smooth.exe ($latestTag + custom patches) -> $targetExe"

    # Keep Smooth's built-in updater disabled so upstream binaries never overwrite custom patches
    $cfgPath = Join-Path $env:LOCALAPPDATA 'Smooth\config.toml'
    if (Test-Path $cfgPath) {
        $cfgText = Get-Content -Path $cfgPath -Raw -Encoding UTF8
        if ($cfgText -match '(?m)^updates\s*=\s*true\b') {
            $cfgText = [regex]::Replace($cfgText, '(?m)^updates\s*=\s*true\b', 'updates = false')
            Set-Content -Path $cfgPath -Value $cfgText -Encoding UTF8 -NoNewline
        }
    }

    if ($wasRunning) {
        Write-Log 'Relaunching Smooth silently...'
        if (Get-ScheduledTask -TaskName 'Smooth-Autostart' -ErrorAction SilentlyContinue) {
            Start-ScheduledTask -TaskName 'Smooth-Autostart'
        } else {
            $p = Start-Process -FilePath $targetExe -WorkingDirectory $InstallDir -PassThru
            if ($p) { try { $p.PriorityClass = [System.Diagnostics.ProcessPriorityClass]::Normal } catch {} }
        }
    }

    Send-Toast 'Smooth 已静默更新' "已同步上游 $latestTag 并自动合入本地定制补丁。"
    Write-Log "=== Sync complete ($latestTag) ==="
} finally {
    Set-Location $RepoDir
    if (Test-Path $wtDir) {
        & git worktree remove --force $wtDir 2>$null | Out-Null
    }
    & git branch -D $tempBranch 2>$null | Out-Null
}
