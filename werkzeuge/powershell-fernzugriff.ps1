<#
.SYNOPSIS
    Richtet den PowerShell-Fernzugriff (WinRM) ein, den Remotes! Commander für die
    Verbindungsart »PowerShell« braucht. Unter Windows ist er ab Werk gesperrt.

.DESCRIPTION
    Es gibt zwei Seiten, das Skript kann beide:

      -Ziel      auf dem PC ausführen, AUF den zugegriffen werden soll.
                 Schaltet den Fernzugriff ein und öffnet die Firewall dafür –
                 nur für das eigene Netz, nicht für das Internet.

      -Zugreifer auf dem PC ausführen, VON dem aus zugegriffen wird (dort läuft
                 Remotes! Commander). Trägt den Ziel-PC als vertrauenswürdig ein;
                 das ist nötig, sobald über eine IP-Adresse oder ohne Domäne
                 verbunden wird.

      -Zurueck   macht die jeweilige Einrichtung wieder rückgängig
                 (zusammen mit -Ziel oder -Zugreifer).

      -Pruefen   zeigt nur den Zustand, ändert nichts.

    Das Skript muss als Administrator laufen. Es zeigt vorher, was es tut.

.EXAMPLE
    # Auf dem Ziel-PC (z. B. test-vm), als Administrator:
    .\powershell-fernzugriff.ps1 -Ziel

.EXAMPLE
    # Auf dem eigenen PC, als Administrator – einmal je Ziel:
    .\powershell-fernzugriff.ps1 -Zugreifer -Adresse 198.51.100.85

.EXAMPLE
    # Danach zum Probieren vom eigenen PC aus:
    Enter-PSSession -ComputerName 198.51.100.85 -Credential test-vm\user

.NOTES
    Lokale Konten: Für ein lokales Administratorkonto auf dem Ziel-PC (kein
    Microsoft-Konto, keine Domäne) lässt Windows den Fernzugriff mit vollen Rechten
    erst zu, wenn -LokaleAdmins angegeben wird. Das lockert eine Schutzeinstellung
    (LocalAccountTokenFilterPolicy) und gilt dann für alle Fernzugriffe mit lokalen
    Administratorkonten auf diesem PC – nur setzen, wenn es gebraucht wird.
#>
[CmdletBinding(DefaultParameterSetName = 'Pruefen')]
param(
    [Parameter(ParameterSetName = 'Ziel', Mandatory)] [switch]$Ziel,
    [Parameter(ParameterSetName = 'Zugreifer', Mandatory)] [switch]$Zugreifer,
    [Parameter(ParameterSetName = 'Pruefen')] [switch]$Pruefen,

    # -Zugreifer: Adresse oder Name des Ziel-PCs, wie er im Host eingetragen ist.
    [Parameter(ParameterSetName = 'Zugreifer')] [string]$Adresse,

    # -Ziel: auch lokale Administratorkonten dürfen mit vollen Rechten zugreifen.
    [Parameter(ParameterSetName = 'Ziel')] [switch]$LokaleAdmins,

    # -Ziel: von wo der Zugriff erlaubt ist. Vorgabe: nur das eigene Netz.
    [Parameter(ParameterSetName = 'Ziel')] [string]$ErlaubtVon = 'LocalSubnet',

    [switch]$Zurueck
)

$ErrorActionPreference = 'Stop'
$Regel = 'Remotes Commander - PowerShell-Fernzugriff (WinRM)'

function Schritt($text) { Write-Host "  -> $text" -ForegroundColor Cyan }
function Gut($text)     { Write-Host "  ok $text" -ForegroundColor Green }
function Achtung($text) { Write-Host "  !  $text" -ForegroundColor Yellow }

function Ist-Administrator {
    $wer = [Security.Principal.WindowsIdentity]::GetCurrent()
    (New-Object Security.Principal.WindowsPrincipal $wer).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
}

function Vertraute-Hosts {
    try { (Get-Item WSMan:\localhost\Client\TrustedHosts -ErrorAction Stop).Value } catch { '' }
}

function Zeige-Zustand {
    Write-Host ''
    Write-Host 'Zustand auf diesem PC' -ForegroundColor White
    $dienst = Get-Service WinRM -ErrorAction SilentlyContinue
    if ($dienst) {
        Write-Host ("  Dienst WinRM:        {0}, Start {1}" -f $dienst.Status, $dienst.StartType)
    } else {
        Write-Host '  Dienst WinRM:        nicht vorhanden'
    }
    $hoert = $false
    try { $hoert = [bool](Get-ChildItem WSMan:\localhost\Listener -ErrorAction Stop) } catch { }
    Write-Host ("  Nimmt Zugriffe an:   {0}" -f $(if ($hoert) { 'ja (Port 5985)' } else { 'nein' }))
    $profile = Get-NetConnectionProfile -ErrorAction SilentlyContinue |
        ForEach-Object { "{0}: {1}" -f $_.InterfaceAlias, $_.NetworkCategory }
    Write-Host ("  Netzprofil:          {0}" -f ($profile -join '; '))
    $eigene = Get-NetFirewallRule -DisplayName $Regel -ErrorAction SilentlyContinue
    Write-Host ("  Eigene Firewallregel: {0}" -f $(if ($eigene) { "vorhanden, aktiv: $($eigene.Enabled)" } else { 'keine' }))
    $filter = (Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System' -ErrorAction SilentlyContinue).LocalAccountTokenFilterPolicy
    Write-Host ("  Lokale Admins fern:  {0}" -f $(if ($filter -eq 1) { 'mit vollen Rechten erlaubt' } else { 'eingeschränkt (Windows-Vorgabe)' }))
    $vh = Vertraute-Hosts
    Write-Host ("  Vertraut als Zugreifer: {0}" -f $(if ($vh) { $vh } else { '(niemandem)' }))
    Write-Host ''
}

if ($PSCmdlet.ParameterSetName -eq 'Pruefen') {
    Zeige-Zustand
    Write-Host 'Nichts geändert. Einrichten mit -Ziel (auf dem PC, der erreicht werden soll)'
    Write-Host 'oder -Zugreifer -Adresse <Ziel> (auf dem PC, von dem aus zugegriffen wird).'
    return
}

if (-not (Ist-Administrator)) {
    Write-Host 'Dieses Skript braucht Administratorrechte.' -ForegroundColor Red
    Write-Host 'PowerShell mit Rechtsklick »Als Administrator ausführen« öffnen und noch einmal starten.'
    exit 1
}

# ───────────────────────────────────────────── der PC, der erreicht werden soll
if ($Ziel) {
    if ($Zurueck) {
        Write-Host 'Fernzugriff auf diesem PC wieder abschalten' -ForegroundColor White
        Schritt 'eigene Firewallregel entfernen'
        Get-NetFirewallRule -DisplayName $Regel -ErrorAction SilentlyContinue | Remove-NetFirewallRule
        Schritt 'PowerShell-Fernzugriff abschalten'
        Disable-PSRemoting -Force -WarningAction SilentlyContinue
        Schritt 'Dienst WinRM anhalten und auf »Manuell« stellen'
        Stop-Service WinRM -Force -ErrorAction SilentlyContinue
        Set-Service WinRM -StartupType Manual
        $pfad = 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System'
        if ((Get-ItemProperty $pfad -ErrorAction SilentlyContinue).LocalAccountTokenFilterPolicy -eq 1) {
            Schritt 'Einschränkung für lokale Administratorkonten wieder einschalten'
            Remove-ItemProperty $pfad -Name LocalAccountTokenFilterPolicy -ErrorAction SilentlyContinue
        }
        Gut 'Fernzugriff ist abgeschaltet.'
        Zeige-Zustand
        return
    }

    Write-Host 'PowerShell-Fernzugriff auf diesem PC einschalten' -ForegroundColor White
    Write-Host "  Erlaubt von: $ErlaubtVon   Lokale Administratorkonten: $(if ($LokaleAdmins) { 'ja' } else { 'nein' })"

    Schritt 'Fernzugriff einschalten (Dienst WinRM, Annahme auf Port 5985)'
    # -SkipNetworkProfileCheck: klappt auch, wenn das Netz als »Öffentlich« eingestuft ist.
    # Die Firewall wird gleich darunter trotzdem auf das eigene Netz begrenzt.
    Enable-PSRemoting -Force -SkipNetworkProfileCheck -WarningAction SilentlyContinue | Out-Null
    Set-Service WinRM -StartupType Automatic
    Start-Service WinRM

    Schritt "Firewall: Port 5985 nur für »${ErlaubtVon}« öffnen"
    Get-NetFirewallRule -DisplayName $Regel -ErrorAction SilentlyContinue | Remove-NetFirewallRule
    New-NetFirewallRule -DisplayName $Regel -Direction Inbound -Protocol TCP -LocalPort 5985 `
        -RemoteAddress $ErlaubtVon -Action Allow -Profile Any | Out-Null
    # Windows' eigene Regeln für WinRM würden im privaten Netz jede Adresse zulassen:
    # sie werden ebenfalls auf denselben Bereich begrenzt.
    Get-NetFirewallRule -Name 'WINRM-HTTP-In-TCP*' -ErrorAction SilentlyContinue |
        Set-NetFirewallRule -RemoteAddress $ErlaubtVon -ErrorAction SilentlyContinue

    if ($LokaleAdmins) {
        Schritt 'lokalen Administratorkonten den Fernzugriff mit vollen Rechten erlauben'
        New-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System' `
            -Name LocalAccountTokenFilterPolicy -Value 1 -PropertyType DWord -Force | Out-Null
        Achtung 'Das gilt für alle Fernzugriffe mit lokalen Administratorkonten auf diesem PC.'
    }

    Schritt 'prüfen, ob der PC Zugriffe annimmt'
    try {
        Test-WSMan -ComputerName localhost -ErrorAction Stop | Out-Null
        Gut 'Der Fernzugriff läuft.'
    } catch {
        Achtung "Die Prüfung schlug fehl: $($_.Exception.Message)"
    }

    $name = $env:COMPUTERNAME
    $adressen = (Get-NetIPAddress -AddressFamily IPv4 -ErrorAction SilentlyContinue |
        Where-Object { $_.IPAddress -notlike '127.*' -and $_.IPAddress -notlike '169.254.*' }).IPAddress -join ', '
    Write-Host ''
    Write-Host 'Fertig. Für den anderen PC:' -ForegroundColor White
    Write-Host "  Rechnername: $name      Adresse(n): $adressen"
    Write-Host "  Benutzer im Host eintragen als:  $name\<benutzer>   (Microsoft-Konto: die E-Mail-Adresse)"
    Write-Host '  Auf dem zugreifenden PC einmal ausführen:'
    Write-Host "    .\powershell-fernzugriff.ps1 -Zugreifer -Adresse <eine der Adressen oben>"
    if (-not $LokaleAdmins) {
        Write-Host ''
        Achtung 'Meldet der Zugriff »Zugriff verweigert« mit einem lokalen Administratorkonto,'
        Write-Host '     das Skript hier noch einmal mit -Ziel -LokaleAdmins ausführen.'
    }
    return
}

# ─────────────────────────────────────────── der PC, von dem aus zugegriffen wird
if ($Zugreifer) {
    if (-not $Adresse) {
        Write-Host 'Es fehlt -Adresse <Adresse oder Name des Ziel-PCs>.' -ForegroundColor Red
        exit 1
    }
    $Adresse = $Adresse.Trim()

    # Die Liste der vertrauten Ziele liegt im WinRM-Dienst: er muss dafür laufen.
    $dienst = Get-Service WinRM
    $lief = $dienst.Status -eq 'Running'
    if (-not $lief) {
        Schritt 'Dienst WinRM kurz starten (nur um die Liste zu ändern)'
        Start-Service WinRM
    }
    $liste = @((Vertraute-Hosts) -split ',' | ForEach-Object { $_.Trim() } | Where-Object { $_ })

    if ($Zurueck) {
        Write-Host "»${Adresse}« aus den vertrauten Zielen nehmen" -ForegroundColor White
        $neu = @($liste | Where-Object { $_ -ne $Adresse })
        Set-Item WSMan:\localhost\Client\TrustedHosts -Value ($neu -join ',') -Force
        Gut "Vertraute Ziele jetzt: $(if ($neu) { $neu -join ', ' } else { '(keine)' })"
    } elseif ($liste -contains '*') {
        Gut 'Dieser PC vertraut bereits jedem Ziel (*). Nichts zu tun.'
    } elseif ($liste -contains $Adresse) {
        Gut "»${Adresse}« ist bereits als vertrautes Ziel eingetragen."
    } else {
        Write-Host "»${Adresse}« als vertrautes Ziel eintragen" -ForegroundColor White
        # Nur diese eine Adresse wird ergänzt, vorhandene Einträge bleiben. Kein »*«.
        Set-Item WSMan:\localhost\Client\TrustedHosts -Value (($liste + $Adresse) -join ',') -Force
        Gut "Vertraute Ziele jetzt: $(Vertraute-Hosts)"
    }
    if (-not $lief) {
        Schritt 'Dienst WinRM wieder anhalten (zum Verbinden wird er hier nicht gebraucht)'
        Stop-Service WinRM -Force
    }

    if (-not $Zurueck) {
        Schritt "prüfen, ob $Adresse auf Port 5985 antwortet"
        $offen = $false
        try { $offen = (Test-NetConnection $Adresse -Port 5985 -WarningAction SilentlyContinue).TcpTestSucceeded } catch { }
        if ($offen) {
            Gut 'Der Ziel-PC antwortet. In Remotes! Commander am Host »PowerShell« einschalten und verbinden.'
        } else {
            Achtung 'Der Ziel-PC antwortet nicht auf Port 5985. Dort dieses Skript mit -Ziel ausführen;'
            Write-Host '     liegt der Ziel-PC in einem anderen Netz, dort zusätzlich -ErlaubtVon <dieses Netz> angeben.'
        }
    }
    return
}
