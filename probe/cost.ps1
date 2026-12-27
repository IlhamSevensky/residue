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
  'real' {
    # The whole way once: a setup starts, the limited service notices it and listens.
    $dir = (New-Item -ItemType Directory -Force 'C:\probe').FullName
    icacls $dir /grant '*S-1-1-0:(OI)(CI)F' | Out-Null
    $svc = ((sc.exe showsid probe) -match 'S-1-5-80-[\d-]+' | Out-String) -replace '(?s).*?(S-1-5-80-[\d-]+).*', '$1'
    Copy-Item $Exe "$dir\probe.exe"; & $Exe grant add $svc | Out-Null
    $d = (New-Item -ItemType Directory -Force "$env:USERPROFILE\Downloads\late").FullName; Copy-Item $Exe "$d\zephyr-setup.exe"
    foreach ($type in 'unrestricted', 'restricted') { foreach ($i in 1..3) {
      "=== virtual account, $type, $i"
      sc.exe create probe binPath= "C:\probe\probe.exe service real $sid 12 C:\probe\rights.txt C:\x own-session" obj= 'NT SERVICE\probe' start= demand | Out-Null
      sc.exe privs probe SeChangeNotifyPrivilege | Out-Null; sc.exe sidtype probe $type | Out-Null
      Remove-Item C:\probe\rights.txt, "$d\late-files" -Recurse -Force -ErrorAction SilentlyContinue
      Remove-Item 'HKCU:\Software\Zephyr late', 'HKLM:\SOFTWARE\Zephyr late' -Recurse -Force -ErrorAction SilentlyContinue
      sc.exe start probe | Out-Null; Start-Sleep 4
      & "$d\zephyr-setup.exe" late $d
      for ($k = 0; $k -lt 30 -and (sc.exe query probe | Out-String) -notmatch 'STOPPED'; $k++) { Start-Sleep 1 }
      Get-Content C:\probe\rights.txt -ErrorAction SilentlyContinue | Where-Object { $_ -match 'late|seen|listen|mode' }
      sc.exe delete probe | Out-Null; Start-Sleep 1
    } }
  }
  'idle2' {
    # At rest: only what the plan would use, with other times between hand-overs.
    foreach ($m in 'none', 'light', 'light-fast', 'light-20') { (Watch $m 55 "$Out\idle.txt").WaitForExit() }
  }
  'busy2' {
    & $Exe work $env:RUNNER_TEMP | Out-Null
    $rows = foreach ($i in 1..11) {
      foreach ($m in 'none', 'one', 'back' | Sort-Object { Get-Random }) {
        $p = Watch $m 600 "$Out\busy.txt"
        $r = & $Exe work $env:RUNNER_TEMP
        New-Item $stop -Force | Out-Null; $p.WaitForExit()
        "$i,$m,$r"
      }
    }
    $rows
  }
  'plan' {
    # The way the plan has it: an account of its own, no rights but listening.
    $dir = (New-Item -ItemType Directory -Force 'C:\probe').FullName
    $own = (New-Item -ItemType Directory -Force 'C:\ProgramData\Residue probe').FullName
    $svc = ((sc.exe showsid probe) -match 'S-1-5-80-[\d-]+' | Out-String) -replace '(?s).*?(S-1-5-80-[\d-]+).*', '$1'
    icacls $own /inheritance:r /grant '*S-1-5-32-544:(OI)(CI)F' '*S-1-5-18:(OI)(CI)F' "*$($svc):(OI)(CI)M" | Out-Null
    icacls $dir /grant "*$($svc):(OI)(CI)F" | Out-Null
    Copy-Item $Exe "$dir\probe.exe"
    $theirs = "$env:USERPROFILE\Downloads\zephyr-setup.exe"; New-Item -ItemType Directory -Force (Split-Path $theirs) | Out-Null; Copy-Item $Exe $theirs
    & $Exe grant add $svc
    foreach ($type in 'restricted', 'unrestricted') {
      "=== virtual account, $type"
      sc.exe create probe binPath= "C:\probe\probe.exe service one $sid 70 C:\probe\rights.txt `"$theirs`" own-session" obj= 'NT SERVICE\probe' start= demand
      sc.exe privs probe SeChangeNotifyPrivilege; sc.exe sidtype probe $type; sc.exe failure probe reset= 86400 actions= restart/1000/restart/1000/`"`"/0
      Remove-Item C:\probe\rights.txt -ErrorAction SilentlyContinue
      sc.exe start probe | Select-Object -Last 3
      Start-Sleep 60
      1..20 | ForEach-Object { cmd.exe /c exit; Set-Content "$env:RUNNER_TEMP\p-$type-$_.txt" x; New-Item "HKCU:\Software\Residue probe $type\$_" -Force | Out-Null }
      for ($i = 0; $i -lt 40 -and (sc.exe query probe | Out-String) -notmatch 'STOPPED'; $i++) { Start-Sleep 1 }
      Get-Content C:\probe\rights.txt -ErrorAction SilentlyContinue
      # Ended by force: does Windows start it again, and does it take its session over?
      sc.exe start probe | Out-Null; Start-Sleep 3
      $one = (Get-Process probe).Id; Stop-Process -Id $one -Force; Start-Sleep 4
      $two = (Get-Process probe -ErrorAction SilentlyContinue).Id
      "ended $one, running now: $two; $((logman query -ets | Select-String 'Residue') -join '; ')"
      sc.exe stop probe | Out-Null; Start-Sleep 2
      "after stop: $((Get-Process probe -ErrorAction SilentlyContinue).Id); $((logman query -ets | Select-String 'Residue') -join '; ')"
      sc.exe delete probe | Out-Null; Start-Sleep 1
    }
    & $Exe grant undo
  }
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
    $svc = ((sc.exe showsid probe) -match 'S-1-5-80-[\d-]+' | Out-String) -replace '(?s).*?(S-1-5-80-[\d-]+).*', '$1'
    "service SID: $svc"
    & $Exe grant show | Tee-Object "$Out\before.txt"
    $cases = @(
      @{ name = 'A system, few privileges'; user = 'LocalSystem'; privs = 'SeChangeNotifyPrivilege' },
      @{ name = 'B system, write restricted'; user = 'LocalSystem'; sid = 'restricted' },
      @{ name = 'C localservice, own session'; user = 'NT AUTHORITY\LocalService'; own = $true; sid = 'unrestricted' },
      @{ name = 'D localservice, own session, rights for the service'; user = 'NT AUTHORITY\LocalService'; own = $true; sid = 'unrestricted'; grant = $true; privs = 'SeChangeNotifyPrivilege' },
      @{ name = 'E virtual, own session, rights for the service'; user = 'NT SERVICE\probe'; own = $true; sid = 'unrestricted'; grant = $true; privs = 'SeChangeNotifyPrivilege' },
      @{ name = 'F localservice, write restricted, rights for the service'; user = 'NT AUTHORITY\LocalService'; own = $true; sid = 'restricted'; grant = $true; privs = 'SeChangeNotifyPrivilege' },
      @{ name = 'G system, write restricted, rights for the service'; user = 'LocalSystem'; own = $true; sid = 'restricted'; grant = $true; privs = 'SeChangeNotifyPrivilege' },
      @{ name = 'H system again, to see that nothing broke'; user = 'LocalSystem' }
    )
    foreach ($c in $cases) {
      foreach ($m in 'full') {
        "=== $($c.name), $m" | Tee-Object -Append "$Out\rights.txt"
        sc.exe create probe binPath= "C:\probe\probe.exe service $m $sid 14 C:\probe\rights.txt `"$theirs`" $($c.own ? 'own-session' : '')" obj= $c.user start= demand
        if ($c.privs) { sc.exe privs probe $c.privs }
        if ($c.sid) { sc.exe sidtype probe $c.sid }
        if ($c.grant -and !$granted) { $granted = $true; & $Exe grant add $svc | Tee-Object "$Out\after.txt" }
        icacls $dir /grant "*$($svc):(OI)(CI)F" | Out-Null
        Remove-Item C:\probe\rights.txt -ErrorAction SilentlyContinue
        sc.exe start probe | Select-Object -Last 3
        Start-Sleep 4
        1..20 | ForEach-Object { cmd.exe /c exit; Set-Content "$env:RUNNER_TEMP\$m-$($c.name[0])-$_.txt" x }
        for ($i = 0; $i -lt 40 -and (sc.exe query probe | Out-String) -notmatch 'STOPPED'; $i++) { Start-Sleep 1 }
        (Get-Content C:\probe\rights.txt -ErrorAction SilentlyContinue) + '' | Tee-Object -Append "$Out\rights.txt"
        sc.exe delete probe | Out-Null; Start-Sleep 1
      }
    }
    # Another program that listens, as the administrator, still can.
    & $Exe watch full $sid 3 "$Out\rights-admin.txt" "$Out\nothing"; Get-Content "$Out\rights-admin.txt"
  }
}
Get-ChildItem $Out -File | Where-Object Name -match '^(idle|busy)' | ForEach-Object { "--- $($_.Name)"; Get-Content $_.FullName }
