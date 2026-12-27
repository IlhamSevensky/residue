# What listening costs: at rest, for other programs, in rights and in lateness.
param([Parameter(Mandatory)][string]$Part, [string]$Exe = 'dist\probe.exe', [string]$Out = 'out')
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true') { throw 'Only on a GitHub runner.' }
$Exe = (Resolve-Path $Exe).Path
$Out = (New-Item -ItemType Directory -Force $Out).FullName
$sid = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
$stop = "$Out\stop"
function Watch($mode, $secs, $file) {
  Remove-Item $stop -ErrorAction SilentlyContinue
  $p = Start-Process $Exe "watch $mode $sid $secs `"$file`" `"$stop`"" -PassThru -NoNewWindow
  $null = $p.Handle; Start-Sleep -Milliseconds 1500; $p
}
"$((Get-CimInstance Win32_OperatingSystem).Caption) $([Environment]::OSVersion.Version), $env:NUMBER_OF_PROCESSORS processors" | Tee-Object "$Out\machine.txt"
switch ($Part) {
  'idle' {
    foreach ($m in 'none', 'light', 'light-fast', 'lean', 'full', 'ring') { (Watch $m 100 "$Out\idle.txt").WaitForExit() }
  }
  'busy' {
    $modes = 'none', 'light', 'lean', 'full', 'ring'
    & $Exe work $env:RUNNER_TEMP | Out-Null
    $rows = foreach ($i in 1..9) {
      foreach ($m in $modes | Sort-Object { Get-Random }) {
        $p = Watch $m 600 "$Out\busy.txt"
        $r = & $Exe work $env:RUNNER_TEMP
        New-Item $stop -Force | Out-Null; $p.WaitForExit()
        "$i,$m,$r"
      }
    }
    @('round,mode,write,read,delete,registry,programs') + $rows | Set-Content "$Out\work.csv"
    Get-Content "$Out\work.csv"
  }
  'late' {
    $d = (New-Item -ItemType Directory -Force "$env:RUNNER_TEMP\late").FullName
    Copy-Item $Exe "$d\zephyr-setup.exe"
    foreach ($m in 'light', 'light-fast') {
      foreach ($i in 1..8) {
        Remove-Item "$d\late-files" -Recurse -Force -ErrorAction SilentlyContinue
        $p = Start-Process $Exe "auto $m $sid zephyr-setup 20 `"$Out\late.txt`"" -PassThru -NoNewWindow
        $null = $p.Handle; Start-Sleep -Milliseconds (2000 + (Get-Random 1000))
        & "$d\zephyr-setup.exe" late $d
        $p.WaitForExit()
      }
    }
    Get-Content "$Out\late.txt"
  }
  'rights' {
    $dir = (New-Item -ItemType Directory -Force 'C:\probe').FullName
    icacls $dir /grant '*S-1-1-0:(OI)(CI)F' | Out-Null
    Copy-Item $Exe "$dir\probe.exe"
    $theirs = "$env:USERPROFILE\Downloads\zephyr-setup.exe"
    New-Item -ItemType Directory -Force (Split-Path $theirs) | Out-Null; Copy-Item $Exe $theirs
    icacls $theirs; whoami /user
    $cases = @(
      @{ name = 'system'; user = 'LocalSystem' },
      @{ name = 'localservice'; user = 'NT AUTHORITY\LocalService' },
      @{ name = 'virtual'; user = 'NT SERVICE\probe' },
      @{ name = 'virtual in Performance Log Users'; user = 'NT SERVICE\probe'; group = $true },
      @{ name = 'system, few privileges, write restricted'; user = 'LocalSystem'; few = $true }
    )
    foreach ($c in $cases) {
      foreach ($m in 'light', 'lean', 'full') {
        "=== $($c.name), $m" | Tee-Object -Append "$Out\rights.txt"
        sc.exe create probe binPath= "C:\probe\probe.exe service $m $sid 14 C:\probe\rights.txt `"$theirs`"" obj= $c.user start= demand
        if ($c.few) { sc.exe privs probe SeChangeNotifyPrivilege/SeSystemProfilePrivilege; sc.exe sidtype probe restricted }
        if ($c.group) { net localgroup 'Performance Log Users' 'NT SERVICE\probe' /add }
        Remove-Item C:\probe\rights.txt -ErrorAction SilentlyContinue
        sc.exe start probe | Select-Object -Last 3
        Start-Sleep 4
        1..20 | ForEach-Object { cmd.exe /c exit; Set-Content "$env:RUNNER_TEMP\r$_.txt" x }
        for ($i = 0; $i -lt 40 -and (sc.exe query probe | Out-String) -notmatch 'STOPPED'; $i++) { Start-Sleep 1 }
        (Get-Content C:\probe\rights.txt -ErrorAction SilentlyContinue) + '' | Tee-Object -Append "$Out\rights.txt"
        if ($c.group) { net localgroup 'Performance Log Users' 'NT SERVICE\probe' /delete }
        sc.exe delete probe | Out-Null; Start-Sleep 1
      }
    }
  }
}
Get-ChildItem $Out -File | Where-Object Name -match '^(idle|busy)' | ForEach-Object { "--- $($_.Name)"; Get-Content $_.FullName }
