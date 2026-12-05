param(
    [Parameter(Mandatory)][string]$Exe,
    [string]$Arguments = "",
    [int]$Seconds = 20,
    [int]$Warmup = 8,
    [switch]$Motion,
    [switch]$Hardware
)

$ErrorActionPreference = "Stop"
Add-Type -Name Native -Namespace Bench -MemberDefinition @'
[DllImport("kernel32.dll")] public static extern IntPtr OpenThread(int access, bool inherit, int id);
[DllImport("kernel32.dll")] public static extern bool CloseHandle(IntPtr handle);
[DllImport("kernel32.dll", CharSet = CharSet.Unicode)] public static extern int GetThreadDescription(IntPtr thread, out IntPtr description);
[DllImport("ntdll.dll")] public static extern int NtQueryInformationThread(IntPtr thread, int kind, out IntPtr info, int length, IntPtr returned);
'@

if ($Hardware) {
    $cpu = Get-CimInstance Win32_Processor | Select-Object -First 1
    $gpus = Get-CimInstance Win32_VideoController | Where-Object { $_.Name -notlike "*Virtual*" -and $_.Name -notlike "*Basic*" }
    $ram = Get-CimInstance Win32_PhysicalMemory
    $os = Get-CimInstance Win32_OperatingSystem
    [pscustomobject]@{
        cpu = "{0} ({1} cores, {2} threads)" -f $cpu.Name.Trim(), $cpu.NumberOfCores, $cpu.NumberOfLogicalProcessors
        gpu = ($gpus | ForEach-Object { "{0} (driver {1})" -f $_.Name, $_.DriverVersion }) -join "; "
        ram = "{0} GB at {1} MT/s" -f [math]::Round(($ram.Capacity | Measure-Object -Sum).Sum / 1GB), ($ram.ConfiguredClockSpeed | Measure-Object -Maximum).Maximum
        os = "{0} {1}" -f $os.Caption, $os.BuildNumber
    } | ConvertTo-Json -Compress
    return
}

function Thread-Times($process) {
    $modules = $process.Modules | ForEach-Object { [pscustomobject]@{ Name = $_.ModuleName; Start = $_.BaseAddress.ToInt64(); End = $_.BaseAddress.ToInt64() + $_.ModuleMemorySize } }
    $times = @{}
    foreach ($t in $process.Threads) {
        $name = ""
        $handle = [Bench.Native]::OpenThread(0x1040, $false, $t.Id)
        if ($handle -ne [IntPtr]::Zero) {
            $text = [IntPtr]::Zero
            if ([Bench.Native]::GetThreadDescription($handle, [ref]$text) -ge 0) { $name = [Runtime.InteropServices.Marshal]::PtrToStringUni($text) }
            if (-not $name) {
                $address = [IntPtr]::Zero
                [void][Bench.Native]::NtQueryInformationThread($handle, 9, [ref]$address, 8, [IntPtr]::Zero)
                $at = $address.ToInt64()
                $name = ($modules | Where-Object { $at -ge $_.Start -and $at -lt $_.End } | Select-Object -First 1).Name
            }
            [void][Bench.Native]::CloseHandle($handle)
        }
        try { $times[$t.Id] = [pscustomobject]@{ Name = $name; Seconds = $t.TotalProcessorTime.TotalSeconds } } catch {}
    }
    $times
}

$mover = $null
if ($Motion) {
    $script = 'Add-Type -AssemblyName System.Windows.Forms; $f = New-Object Windows.Forms.Form; $f.FormBorderStyle = "None"; $f.TopMost = $true; $f.ShowInTaskbar = $false; $f.StartPosition = "Manual"; $b = [Windows.Forms.Screen]::PrimaryScreen.Bounds; $f.Location = New-Object Drawing.Point(($b.Right - 320), ($b.Bottom - 360)); $f.Size = New-Object Drawing.Size(300, 300); $t = New-Object Windows.Forms.Timer; $t.Interval = 16; $i = 0; $t.Add_Tick({ $script:i++; $f.BackColor = [Drawing.Color]::FromArgb(($i * 7) % 256, ($i * 3) % 256, ($i * 11) % 256) }); $t.Start(); [Windows.Forms.Application]::Run($f)'
    $mover = Start-Process powershell -ArgumentList "-NoProfile", "-WindowStyle", "Hidden", "-Command", $script -PassThru
    Start-Sleep 1
}

$log = New-TemporaryFile
$start = @{ FilePath = $Exe; PassThru = $true; RedirectStandardOutput = $log.FullName }
if ($Arguments) { $start.ArgumentList = $Arguments }
$p = Start-Process @start
$cores = [Environment]::ProcessorCount
$began = Get-Date
$samples = @()
$gpu = @{}
$gpuMem = @()
$gpuSamples = 0
$first = $null

while (-not $p.HasExited -and ((Get-Date) - $began).TotalSeconds -lt $Seconds) {
    $paths = "\GPU Engine(pid_$($p.Id)_*)\Utilization Percentage", "\GPU Process Memory(pid_$($p.Id)_*)\Dedicated Usage"
    $counters = Get-Counter -Counter $paths -SampleInterval 1 -MaxSamples 1 -ErrorAction SilentlyContinue
    $p.Refresh()
    if ($p.HasExited) { break }
    if (((Get-Date) - $began).TotalSeconds -lt $Warmup) { continue }
    if ($null -eq $first) { $first = [pscustomobject]@{ Cpu = $p.TotalProcessorTime.TotalSeconds; At = Get-Date; Threads = Thread-Times $p } }
    $samples += [pscustomobject]@{ Private = $p.PrivateMemorySize64; WorkingSet = $p.WorkingSet64 }
    if ($counters) {
        $gpuSamples++
        $busiest = @{}
        $dedicated = 0
        foreach ($s in $counters.CounterSamples) {
            if ($s.Path -like "*gpu process memory*") { $dedicated += $s.CookedValue; continue }
            $type = ($s.InstanceName -split "engtype_")[1]
            $busiest[$type] = [math]::Max([double]$busiest[$type], $s.CookedValue)
        }
        foreach ($type in $busiest.Keys) { $gpu[$type] = $gpu[$type] + $busiest[$type] }
        $gpuMem += $dedicated
    }
}
$last = $null
if (-not $p.HasExited) {
    $p.Refresh()
    $last = [pscustomobject]@{ Cpu = $p.TotalProcessorTime.TotalSeconds; At = Get-Date; Threads = Thread-Times $p }
    Stop-Process -Id $p.Id -Force
}
$p.WaitForExit()
if ($mover) { Stop-Process -Id $mover.Id -Force -ErrorAction SilentlyContinue }
if ($null -eq $last) { $last = [pscustomobject]@{ Cpu = $p.TotalProcessorTime.TotalSeconds; At = $p.ExitTime; Threads = @{} } }
if ($samples.Count -lt 2) { throw "too few samples: the process ended during the warm-up" }

$span = ($last.At - $first.At).TotalSeconds
$oneCore = ($last.Cpu - $first.Cpu) / $span * 100
$threads = foreach ($id in $last.Threads.Keys) {
    $before = if ($first.Threads.ContainsKey($id)) { $first.Threads[$id].Seconds } else { 0 }
    [pscustomobject]@{ Name = $(if ($last.Threads[$id].Name) { $last.Threads[$id].Name } else { "thread $id" }); Percent = ($last.Threads[$id].Seconds - $before) / $span * 100 }
}
$grouped = $threads | Group-Object Name | ForEach-Object { [pscustomobject]@{ Name = $_.Name; Percent = ($_.Group.Percent | Measure-Object -Sum).Sum } } |
    Where-Object Percent -ge 0.01 | Sort-Object Percent -Descending
$mb = 1MB
[pscustomobject]@{
    cpu_one_core = [math]::Round($oneCore, 2)
    cpu_all_cores = [math]::Round($oneCore / $cores, 3)
    threads = ($grouped | ForEach-Object { "{0}={1:N2}" -f $_.Name, $_.Percent }) -join " "
    private_mb = [math]::Round(($samples.Private | Measure-Object -Average).Average / $mb, 1)
    working_set_mb = [math]::Round(($samples.WorkingSet | Measure-Object -Average).Average / $mb, 1)
    vram_mb = if ($gpuMem.Count) { [math]::Round(($gpuMem | Measure-Object -Average).Average / $mb, 1) } else { 0 }
    gpu = ($gpu.Keys | Where-Object { $gpu[$_] -gt 0 } | Sort-Object | ForEach-Object { "{0}={1:N2}" -f $_, ($gpu[$_] / [math]::Max($gpuSamples, 1)) }) -join " "
    seconds = [math]::Round($span, 1)
    selftest = (Get-Content $log.FullName | Select-String "encoded:|encoder:") -join " | "
} | ConvertTo-Json -Compress
Remove-Item $log.FullName
