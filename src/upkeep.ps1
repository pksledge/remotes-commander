$ErrorActionPreference='SilentlyContinue';$ProgressPreference='SilentlyContinue'
'rc2=1'
$o=Get-CimInstance Win32_OperatingSystem
'os='+$o.Caption
'up='+[int64]((Get-Date)-$o.LastBootUpTime).TotalSeconds
Get-CimInstance Win32_LogicalDisk -Filter 'DriveType=3 AND Size>0'|%{$u=$_.Size-$_.FreeSpace;'df {0} {1} {2} {3} {4}% {0}' -f $_.DeviceID,[int64]($_.Size/1KB),[int64]($u/1KB),[int64]($_.FreeSpace/1KB),[math]::Ceiling(100*$u/$_.Size)}
try{$s=(New-Object -ComObject Microsoft.Update.Session).CreateUpdateSearcher();$s.Online=$false;$r=$s.Search('IsInstalled=0 and IsHidden=0').Updates;$n=0;$k=0;foreach($x in $r){$n++;foreach($c in $x.Categories){if($c.CategoryID -eq '0fa1201d-4330-4fa8-8ae9-b877473b6441'){$k++;break}}};"updates=$n";"security=$k"}catch{}
$b=(Test-Path 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\WindowsUpdate\Auto Update\RebootRequired') -or (Test-Path 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Component Based Servicing\RebootPending')
'reboot='+[int]$b
'end=1'
