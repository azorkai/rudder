<#
.SYNOPSIS
  Measure RAM and CPU of rudder (or of any other app such as Lens or Freelens) on Windows.

.EXAMPLE
  # Start rudder yourself, connect to a cluster, open the pod list, then:
  ./scripts/measure.ps1 -Process rudder

.EXAMPLE
  # Compare: same cluster, same view, then sum every process of the other app.
  ./scripts/measure.ps1 -Process Lens
  ./scripts/measure.ps1 -Process Freelens

.NOTES
  CPU is reported as "% of one core" (100 = one core fully busy) and as % of the whole machine.
  Memory: working set (what Task Manager shows), summed over all processes with that name
  (Electron apps run many), plus the peak seen during the window.
#>
param(
    [Parameter(Mandatory = $true)][string]$Process,
    [int]$Warmup = 20,
    [int]$Window = 60
)

$ErrorActionPreference = "Stop"
$cores = [Environment]::ProcessorCount

function Get-Procs { Get-Process -Name $Process -ErrorAction SilentlyContinue }

Write-Host "measuring '$Process' processes, warming up $Warmup s..."
Start-Sleep -Seconds $Warmup

$p0 = Get-Procs
if (-not $p0) { throw "no process named '$Process' is running" }
$cpu0 = ($p0 | ForEach-Object { $_.TotalProcessorTime.TotalSeconds } | Measure-Object -Sum).Sum
$t0 = Get-Date
$peak = 0
$samples = @()
while (((Get-Date) - $t0).TotalSeconds -lt $Window) {
    Start-Sleep -Seconds 2
    $ps = Get-Procs
    $ws = ($ps | Measure-Object -Property WorkingSet64 -Sum).Sum
    $samples += $ws
    if ($ws -gt $peak) { $peak = $ws }
}
$p1 = Get-Procs
$cpu1 = ($p1 | ForEach-Object { $_.TotalProcessorTime.TotalSeconds } | Measure-Object -Sum).Sum
$elapsed = ((Get-Date) - $t0).TotalSeconds
$avg = ($samples | Measure-Object -Average).Average
$priv = ($p1 | Measure-Object -Property PrivateMemorySize64 -Sum).Sum
$cpuPct = [math]::Max(0, ($cpu1 - $cpu0) / $elapsed * 100)

"{0,-28} {1}" -f "processes", @($p1).Count
"{0,-28} {1:N0} MB" -f "working set (avg)", ($avg / 1MB)
"{0,-28} {1:N0} MB" -f "working set (peak)", ($peak / 1MB)
"{0,-28} {1:N0} MB" -f "private bytes", ($priv / 1MB)
"{0,-28} {1:N1} % of one core" -f "CPU", $cpuPct
"{0,-28} {1:N1} % of the machine" -f "CPU", ($cpuPct / $cores)
