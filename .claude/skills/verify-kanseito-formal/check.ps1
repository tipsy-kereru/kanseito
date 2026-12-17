# verify-kanseito-formal: Lean 증명 → 공리 → fixture 결정성·커밋본 일치 → Rust conformance.
# 사용: pwsh -File .claude/skills/verify-kanseito-formal/check.ps1   (저장소 루트 어디서든)
# 하나라도 실패하면 "FAIL: <단계>"를 찍고 exit 1, 모두 통과하면 "PASS"와 exit 0.
$ErrorActionPreference = 'Stop'
$Root = (git rev-parse --show-toplevel).Trim()
function Fail([string]$m) { Write-Host "FAIL: $m"; Pop-Location; exit 1 }

Push-Location (Join-Path $Root 'formal')

# 1. 모든 증명 검사. sorry 경고가 있으면 증명이 빠진 것이다.
$build = lake build 2>&1 | Out-String
Write-Host $build
if ($LASTEXITCODE -ne 0) { Fail 'lake build' }
if ($build -match 'sorry') { Fail 'lake build 출력에 sorry' }

# 2. 모든 theorem의 공리가 표준 공리(propext, Quot.sound, Classical.choice) 안인지.
$names = Select-String -Path 'Kanseito/*.lean' -Pattern '^theorem\s+(\S+)' |
    ForEach-Object { $_.Matches[0].Groups[1].Value }
if ($names.Count -eq 0) { Fail 'theorem을 찾지 못함' }
$ax = Join-Path ([IO.Path]::GetTempPath()) 'kanseito-axioms.lean'
(@('import Kanseito', 'open Kanseito') + ($names | ForEach-Object { "#print axioms $_" })) |
    Set-Content -Encoding utf8 $ax
$out = lake env lean $ax 2>&1 | Out-String
Write-Host $out
if ($LASTEXITCODE -ne 0) { Fail 'lake env lean (axioms)' }
$lines = @($out -split "`n" | Where-Object { $_ -match 'depends on axioms|does not depend on any axioms' })
if ($lines.Count -ne $names.Count) { Fail "axioms 결과 $($lines.Count)줄 != theorem $($names.Count)개" }
foreach ($l in $lines) {
    if ($l -match '\[(.*)\]') {
        foreach ($a in $Matches[1] -split ',\s*') {
            if ($a -notin @('propext', 'Quot.sound', 'Classical.choice')) { Fail "비표준 공리 $a : $l" }
        }
    }
}
Write-Host "axioms: theorem $($names.Count)개 모두 표준 공리"

# 3. fixture 생성이 결정적이고 커밋본과 같은지.
$hashes = foreach ($i in 1, 2) {
    lake exe gen-traces | Out-Host
    if ($LASTEXITCODE -ne 0) { Fail "gen-traces 실행 $i" }
    (Get-FileHash 'fixtures/traces.json' -Algorithm SHA256).Hash
}
Write-Host "gen-traces SHA-256: $($hashes -join ' / ')"
if ($hashes[0] -ne $hashes[1]) { Fail 'gen-traces가 비결정적' }
# mode.json(NET-02 모드 전환 fixture)도 두 번 생성해 같고 비어 있지 않아야 한다.
$modeHashes = foreach ($i in 1, 2) {
    Remove-Item 'fixtures/mode.json' -ErrorAction SilentlyContinue
    lake exe gen-traces | Out-Host
    if ($LASTEXITCODE -ne 0) { Fail "gen-traces 실행 $i (mode.json)" }
    if (-not (Test-Path 'fixtures/mode.json') -or (Get-Item 'fixtures/mode.json').Length -eq 0) { Fail 'fixtures/mode.json이 없거나 비어 있음' }
    (Get-FileHash 'fixtures/mode.json' -Algorithm SHA256).Hash
}
Write-Host "mode.json SHA-256: $($modeHashes -join ' / ')"
if ($modeHashes[0] -ne $modeHashes[1]) { Fail 'mode.json이 비결정적' }
git diff --quiet -- 'fixtures/traces.json'
if ($LASTEXITCODE -ne 0) { Fail 'fixtures/traces.json이 커밋본과 다름(의도한 모델 변경이면 커밋 후 다시 실행)' }
Pop-Location

# 4. Rust가 fixture의 모든 trace·시나리오·loadChecks를 Lean과 같게 재생하는지.
Push-Location $Root
cargo test --test conformance -- --nocapture
if ($LASTEXITCODE -ne 0) { Fail 'cargo test --test conformance' }
Pop-Location
Write-Host 'PASS'
