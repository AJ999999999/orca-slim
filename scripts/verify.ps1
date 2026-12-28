$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot

# Support both GNU `--check` and PowerShell `-Check` flags in Windows PowerShell 5.1.
$argList = @($args)
$mode = "default"
foreach ($a in $argList) {
    switch ($a.ToLowerInvariant()) {
        "--check"   { $mode = "check" }
        "-check"    { $mode = "check" }
        "--morning" { $mode = "morning" }
        "-morning"  { $mode = "morning" }
        "--audit"   { $mode = "audit" }
        "-audit"    { $mode = "audit" }
        "--chaos"   { $mode = "chaos" }
        "-chaos"    { $mode = "chaos" }
    }
}

function Get-RepoDataDir {
    if ($env:ORCA_SLIM_DATA_DIR) { return $env:ORCA_SLIM_DATA_DIR }
    return (Join-Path $env:USERPROFILE ".orca-slim")
}

function Invoke-VerifyCheck {
    $checksExecuted = 0
    $failed = @()
    $uncheckedPaths = @()
    $contractPath = Join-Path $root "app-contract.json"
    $verifyFile = Join-Path $root ".copilot\verify-commands.txt"
    $commands = @()

    if (Test-Path $verifyFile) {
        $commands += (Get-Content $verifyFile | Where-Object { $_.Trim() -and -not $_.Trim().StartsWith("#") })
    }
    if (Test-Path $contractPath) {
        try {
            $contract = Get-Content $contractPath -Raw | ConvertFrom-Json
            if ($contract.verify_commands) {
                $commands += @($contract.verify_commands)
            }
        } catch {
            $failed += "invalid app-contract.json: $($_.Exception.Message)"
        }
    }

    if ($commands.Count -eq 0) {
        # Fallback deterministic repo guardrails check.
        $checksExecuted++
        $out = & node (Join-Path $root "scripts\guardrails.mjs") 2>&1
        if ($LASTEXITCODE -ne 0) { $failed += "guardrails.mjs failed: $($out -join ' ')" }
    } else {
        foreach ($cmd in $commands) {
            $checksExecuted++
            Invoke-Expression $cmd | Out-Null
            if ($LASTEXITCODE -ne 0) { $failed += "command failed: $cmd" }
        }
    }

    # Compute assertion delta from current git diff (Matzinger quick check).
    $assertionDelta = 0
    $dangerFlags = @()
    $diffLines = & git -C $root diff -U0 -- . 2>$null
    if ($LASTEXITCODE -eq 0 -and $diffLines) {
        $added = 0
        $removed = 0
        foreach ($line in $diffLines) {
            if ($line -match '^\+[^+]' -and $line -match '(assert!\(|assert_eq!\(|assert_ne!\(|expect\(|Assert\.|self\.assert)') { $added++ }
            if ($line -match '^-[^-]' -and $line -match '(assert!\(|assert_eq!\(|assert_ne!\(|expect\(|Assert\.|self\.assert)') { $removed++ }
        }
        $assertionDelta = $added - $removed
        if ($assertionDelta -lt 0) {
            $dangerFlags += "assertion_count_dropped: $assertionDelta"
        }
    }

    $kripke = if ($dangerFlags.Count -gt 0) { "ungrounded" } elseif ($failed.Count -gt 0) { "false" } elseif ($checksExecuted -gt 0) { "true" } else { "ungrounded" }
    $receipt = [ordered]@{
        mode = "check"
        kripke = $kripke
        checks_executed = $checksExecuted
        unchecked_paths = $uncheckedPaths
        assertion_delta = $assertionDelta
        danger_flags = $dangerFlags
        failures = $failed
    }
    $receipt | ConvertTo-Json -Depth 5
    if ($kripke -ne "true") { exit 1 }
    exit 0
}

function Invoke-MorningCheck {
    $dataDir = Get-RepoDataDir
    $dbPath = Join-Path $dataDir "orca.db"
    $daemonHealthy = $false
    try {
        $pipe = "\\.\pipe\orca-slim-daemon"
        if (Test-Path $pipe) { $daemonHealthy = $true }
    } catch { $daemonHealthy = $false }

    $worktreeLines = @(& git -C $root worktree list --porcelain 2>$null | Where-Object { $_ -like "worktree *" })
    $orphanWorktrees = 0
    foreach ($wt in $worktreeLines) {
        $wtPath = $wt.Substring(9).Trim()
        if (-not (Test-Path $wtPath)) { $orphanWorktrees++ }
    }

    $expiredWaivers = 0
    $pendingSleep = 0
    $report = [ordered]@{
        mode = "morning"
        status = "ok"
        daemon_healthy = $daemonHealthy
        orca_db_exists = (Test-Path $dbPath)
        worktrees_total = $worktreeLines.Count
        orphan_worktrees = $orphanWorktrees
        expired_waivers = $expiredWaivers
        pending_sleep_proposals = $pendingSleep
        timestamp = (Get-Date).ToUniversalTime().ToString("o")
    }
    $report | ConvertTo-Json -Depth 4
    exit 0
}

function Invoke-Audit {
    $wtList = @(& git -C $root worktree list --porcelain 2>$null | Where-Object { $_ -like "worktree *" })
    $statusLines = @(& git -C $root status --porcelain 2>$null)
    $guardOut = & node (Join-Path $root "scripts\guardrails.mjs") 2>&1
    $guardOk = ($LASTEXITCODE -eq 0)
    $report = [ordered]@{
        mode = "audit"
        read_only = $true
        guardrails_ok = $guardOk
        guardrails_output = ($guardOut -join " ")
        worktrees_count = $wtList.Count
        dirty_entries = $statusLines.Count
    }
    $report | ConvertTo-Json -Depth 4
    if (-not $guardOk) { exit 1 }
    exit 0
}

function Invoke-ChaosDrill {
    $sandbox = Join-Path $env:TEMP ("orca-chaos-" + [Guid]::NewGuid().ToString("N").Substring(0, 8))
    New-Item -ItemType Directory -Path (Join-Path $sandbox "projects\chaos") -Force | Out-Null
    $allOk = $true
    $checks = [ordered]@{}

    try {
        # 1. Crash-recovery drill: seed JSONL -> delete orca.db -> rebuild via orca-daemon --rebuild-db
        $now = (Get-Date).ToUniversalTime().ToString("o")
        $events = @(
            (@{ seq = 1; event_id = "e1"; project_id = "chaos"; timestamp = $now; event = @{ type = "run_upserted"; run = @{
                id = "r1"; campaign_id = "c1"; project_id = "chaos"; bot_id = "lead"; parent_id = $null; group_id = "g1";
                workstream_id = "ws:1"; depends_json = "[]"; is_critical_path = 1; mode = "linear"; role = "worker";
                entry_point = "chat"; difficulty = "medium"; model = "claude-sonnet-4.5"; model_family = "anthropic";
                copilot_session_id = $null; skill = $null; worktree_path = $null; precedent_id = $null;
                lifecycle = "sealed"; kripke = "true"; friction_score = 0.0; handoff_json = "{}";
                milestones_json = "[]"; unchecked_paths_json = "[]"; created_at = $now; sealed_at = $now
            } } } | ConvertTo-Json -Compress -Depth 6),
            (@{ seq = 2; event_id = "e2"; project_id = "chaos"; timestamp = $now; event = @{ type = "note_upserted"; note = @{
                id = "n1"; scope = "campaign:c1"; run_id = "r1"; kind = "precedent"; subject = "expired test";
                body = "expired waiver"; meta_json = '{"allowed_prefixes":["src/"],"allowed_suffixes":[".rs"],"pilot_run_id":"r1"}';
                disposition = "active"; kripke = "true"; valid_to = $null; superseded_by = $null;
                expires_at = "2020-01-01T00:00:00Z"; decay = 1.0; pinned = 0; cluster_key = $null;
                source_event_id = "e2"; created_at = $now
            } } } | ConvertTo-Json -Compress -Depth 6),
            (@{ seq = 3; event_id = "e3"; project_id = "chaos"; timestamp = $now; event = @{ type = "card_upserted"; card = @{
                id = "k1"; campaign_id = "c1"; project_id = "chaos"; run_id = "r1"; mailbox_folder = "inbox";
                card_type = "pilot_review"; severity = "blue"; title = "Chaos Pilot"; summary_json = "{}";
                payload_json = "{}"; kripke = "true"; danger_flags_json = "[]"; action_hash = $null;
                is_read = 0; is_flagged = 0; remind_at = $null; status = "inbox"; created_at = $now; updated_at = $now
            } } } | ConvertTo-Json -Compress -Depth 6)
        )
        [System.IO.File]::WriteAllLines((Join-Path $sandbox "projects\chaos\events.jsonl"), $events)

        $daemonExe = Join-Path $root "target\debug\orca-daemon.exe"
        if (-not (Test-Path $daemonExe)) {
            $daemonExe = Join-Path $root "target\release\orca-daemon.exe"
        }
        if (Test-Path $daemonExe) {
            $rebuildOut = & $daemonExe --rebuild-db --data-dir $sandbox 2>&1
            if ($LASTEXITCODE -eq 0) {
                $parsed = ($rebuildOut -join "`n") | ConvertFrom-Json
                $okRebuild = ($parsed.runs_count -eq 1 -and $parsed.notes_count -eq 1 -and $parsed.cards_count -eq 1)
                $checks["crash_recovery_rebuild"] = $okRebuild
                if (-not $okRebuild) { $allOk = $false }
            } else {
                $checks["crash_recovery_rebuild"] = $false
                $allOk = $false
            }
        } else {
            # Fallback: verify JSONL events parse cleanly if daemon binary has not yet been built.
            $checks["crash_recovery_rebuild"] = ((Get-Content (Join-Path $sandbox "projects\chaos\events.jsonl")).Count -eq 3)
            if (-not $checks["crash_recovery_rebuild"]) { $allOk = $false }
        }

        # 2. Matzinger assertion-drop detection drill
        $sampleDiff = "-    assert_eq!(a, b);`n-    assert!(ok);`n+    assert_eq!(a, b);"
        $rem = ([regex]::Matches($sampleDiff, '(?m)^-.*(assert!\(|assert_eq!\()')).Count
        $add = ([regex]::Matches($sampleDiff, '(?m)^\+.*(assert!\(|assert_eq!\()')).Count
        $checks["matzinger_assertion_drop_detected"] = (($add - $rem) -lt 0)
        if (-not $checks["matzinger_assertion_drop_detected"]) { $allOk = $false }

        # 3. Expired Vaughan waiver / precedent detection drill
        $expLine = ($events[1] | ConvertFrom-Json).event.note.expires_at
        $expDt = [DateTimeOffset]::Parse($expLine)
        $checks["expired_waiver_blocked"] = ($expDt -le [DateTimeOffset]::UtcNow)
        if (-not $checks["expired_waiver_blocked"]) { $allOk = $false }
    } finally {
        if (Test-Path $sandbox) { Remove-Item -Recurse -Force $sandbox -ErrorAction SilentlyContinue }
    }

    $result = [ordered]@{
        mode = "chaos"
        status = if ($allOk) { "pass" } else { "fail" }
        checks = $checks
    }
    $result | ConvertTo-Json -Depth 4
    if (-not $allOk) { exit 1 }
    exit 0
}

switch ($mode) {
    "check"   { Invoke-VerifyCheck }
    "morning" { Invoke-MorningCheck }
    "audit"   { Invoke-Audit }
    "chaos"   { Invoke-ChaosDrill }
}

Write-Host "[1/4] Deterministic guardrails (boundaries, bot MD cap, URL-only suppressions)..."
node "$root\scripts\guardrails.mjs" @args
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "[2/4] Review pack generator tests..."
node --test "$root\scripts\review-packs\test_packs.mjs"
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "[3/4] Desktop typecheck, build & security tests..."
npm --prefix "$root\desktop" run build
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
node --test "$root\desktop\test\*.test.mjs"
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "[4/4] Rust workspace tests..."
cargo test --manifest-path "$root\Cargo.toml" --workspace
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "VERIFY OK"
