param(
    [Parameter(Mandatory)][string]$Exe,
    [string]$Arguments = "",
    [int]$Seconds = 20,
    [int]$Warmup = 3
)

$ErrorActionPreference = "Stop"
$log = New-TemporaryFile
$start = @{ FilePath = $Exe; PassThru = $true; RedirectStandardOutput = $log.FullName }
if ($Arguments) { $start.ArgumentList = $Arguments }
$p = Start-Process @start
$began = Get-Date
$samples = @()
$gpu = @{}
$gpuMem = @()
$gpuSamples = 0
$firstCpu = $null
$firstAt = $null

while (-not $p.HasExited -and ((Get-Date) - $began).TotalSeconds -lt $Seconds) {
    $paths = "\GPU Engine(pid_$($p.Id)_*)\Utilization Percentage", "\GPU Process Memory(pid_$($p.Id)_*)\Dedicated Usage"
    $counters = Get-Counter -Counter $paths -SampleInterval 1 -MaxSamples 1 -ErrorAction SilentlyContinue
    $p.Refresh()
    if ($p.HasExited) { break }
    $elapsed = ((Get-Date) - $began).TotalSeconds
    if ($elapsed -lt $Warmup) { continue }
    if ($null -eq $firstCpu) { $firstCpu = $p.TotalProcessorTime.TotalSeconds; $firstAt = Get-Date }
    $samples += [pscustomobject]@{ Private = $p.PrivateMemorySize64; WorkingSet = $p.WorkingSet64; Cpu = $p.TotalProcessorTime.TotalSeconds; At = Get-Date }
    if ($counters) {
        $gpuSamples++
        $dedicated = 0
        foreach ($s in $counters.CounterSamples) {
            if ($s.Path -like "*gpu process memory*") { $dedicated += $s.CookedValue; continue }
            $type = ($s.InstanceName -split "engtype_")[1]
            $gpu[$type] = $gpu[$type] + $s.CookedValue
        }
        $gpuMem += $dedicated
    }
}
if (-not $p.HasExited) { Stop-Process -Id $p.Id -Force }
$p.WaitForExit()

if ($samples.Count -lt 2) { throw "too few samples: the process ended during the warm-up" }
$last = $samples[-1]
$cpu = ($last.Cpu - $firstCpu) / ($last.At - $firstAt).TotalSeconds * 100
$mb = 1MB
[pscustomobject]@{
    cpu_percent_of_one_core = [math]::Round($cpu, 1)
    private_mb_avg = [math]::Round(($samples.Private | Measure-Object -Average).Average / $mb, 1)
    private_mb_peak = [math]::Round(($samples.Private | Measure-Object -Maximum).Maximum / $mb, 1)
    working_set_mb_peak = [math]::Round(($samples.WorkingSet | Measure-Object -Maximum).Maximum / $mb, 1)
    gpu_dedicated_mb_avg = if ($gpuMem.Count) { [math]::Round(($gpuMem | Measure-Object -Average).Average / $mb, 1) } else { 0 }
    gpu_percent = ($gpu.Keys | Sort-Object | ForEach-Object { "{0}={1:N2}" -f $_, ($gpu[$_] / [math]::Max($gpuSamples, 1)) }) -join " "
    samples = $samples.Count
    selftest = (Get-Content $log.FullName | Select-String "encoded:|captured frames|encoder:") -join " | "
} | ConvertTo-Json -Compress
Remove-Item $log.FullName
