# Installs or upgrades kuma-dash as a scheduled task that starts with Windows. See README.md.
# Works both as a file and through "| iex", so options are environment variables. Keep this file ASCII.
& {
    $ErrorActionPreference = 'Stop'
    $repo = 'vzeturn/kuma-dash'
    $task = 'kuma-dash'
    $kumaTask = 'uptime-kuma'
    $kumaVersion = '2.5.13'
    $nodeVersion = 'v22.24.0'
    $app = Join-Path $env:ProgramFiles 'kuma-dash'
    $state = Join-Path $env:ProgramData 'kuma-dash'
    $exe = Join-Path $app 'kuma-dash.exe'
    $conf = Join-Path $state 'kuma-dash.env'
    $data = Join-Path $state 'data'
    $node = Join-Path $app 'node'
    $kuma = Join-Path $app 'uptime-kuma'

    $me = New-Object Security.Principal.WindowsPrincipal([Security.Principal.WindowsIdentity]::GetCurrent())
    if (-not $me.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) { throw 'Run PowerShell as administrator' }

    function Stop-Program($name, $path) {
        if (Get-ScheduledTask -TaskName $name -ErrorAction SilentlyContinue) { Stop-ScheduledTask -TaskName $name }
        # Only the installed program, not another copy.
        $running = @(Get-Process -Name ([IO.Path]::GetFileNameWithoutExtension($path)) -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $path })
        foreach ($p in $running) { Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue; [void]$p.WaitForExit(10000) }
    }
    function Start-AtBoot($name, $path, $arguments, $folder) {
        $action = New-ScheduledTaskAction -Execute $path -Argument $arguments -WorkingDirectory $folder
        $settings = New-ScheduledTaskSettingsSet -ExecutionTimeLimit ([TimeSpan]::Zero) -RestartCount 999 `
            -RestartInterval (New-TimeSpan -Minutes 1) -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries
        $account = New-ScheduledTaskPrincipal -UserId 'S-1-5-19' -LogonType ServiceAccount
        Register-ScheduledTask -TaskName $name -Action $action -Trigger (New-ScheduledTaskTrigger -AtStartup) `
            -Settings $settings -Principal $account -Force | Out-Null
        Start-ScheduledTask -TaskName $name
    }
    function Get-File($url, $file) {
        $ProgressPreference = 'SilentlyContinue' # the progress bar makes 5.1 downloads very slow
        Invoke-WebRequest $url -OutFile $file -UseBasicParsing
    }
    # Uptime Kuma with its own copy of Node.js, reachable from this machine only.
    function Install-Kuma($tmp) {
        Write-Host "Installing Uptime Kuma $kumaVersion (several minutes)..."
        Stop-Program $kumaTask (Join-Path $node 'node.exe')
        Remove-Item $node, $kuma -Recurse -Force -ErrorAction SilentlyContinue
        New-Item -ItemType Directory -Force $node, $kuma, (Join-Path $data 'kuma') | Out-Null
        $name = "node-$nodeVersion-win-x64"
        Get-File "https://nodejs.org/dist/$nodeVersion/$name.zip" "$tmp\node.zip"
        Get-File "https://github.com/louislam/uptime-kuma/archive/refs/tags/$kumaVersion.tar.gz" "$tmp\kuma.tar.gz"
        Get-File "https://github.com/louislam/uptime-kuma/releases/download/$kumaVersion/dist.tar.gz" "$tmp\dist.tar.gz"
        # Windows' own tar, not one from Git: that one reads "C:" as a remote host.
        $tar = Join-Path $env:SystemRoot 'System32\tar.exe'
        & $tar -xf "$tmp\node.zip" -C $node --strip-components 1
        if ($LASTEXITCODE) { throw 'Cannot unpack Node.js' }
        & $tar -xf "$tmp\kuma.tar.gz" -C $kuma --strip-components 1
        if ($LASTEXITCODE) { throw 'Cannot unpack Uptime Kuma' }
        & $tar -xf "$tmp\dist.tar.gz" -C $kuma
        if ($LASTEXITCODE) { throw 'Cannot unpack the Uptime Kuma pages' }
        $path = $env:Path
        try {
            $env:Path = "$node;$path"
            Push-Location $kuma
            & "$node\npm.cmd" ci --omit dev --no-audit --no-fund --loglevel error
            if ($LASTEXITCODE) { throw 'npm could not install the Uptime Kuma components' }
        } finally { Pop-Location; $env:Path = $path }
        $db = Join-Path $data 'kuma\db-config.json'
        if (-not (Test-Path $db)) { [IO.File]::WriteAllText($db, '{"type":"sqlite"}') }
        $folder = (Join-Path $data 'kuma').Replace('\', '/') + '/'
        Start-AtBoot $kumaTask (Join-Path $node 'node.exe') "server/server.js --host=127.0.0.1 --port=3001 --data-dir=$folder" $kuma
        [IO.File]::WriteAllText((Join-Path $kuma 'INSTALLED'), $kumaVersion)
    }
    function New-Password {
        $bytes = New-Object byte[] 128
        $rng = [Security.Cryptography.RandomNumberGenerator]::Create()
        $rng.GetBytes($bytes)
        ([Convert]::ToBase64String($bytes) -replace '[^A-Za-z0-9]', '').Substring(0, 20)
    }
    function Protect-Path($path, $service) {
        # SIDs, because group names differ between Windows languages.
        icacls $path /inheritance:r /grant:r $service '*S-1-5-18:(OI)(CI)F' '*S-1-5-32-544:(OI)(CI)F' | Out-Null
        if ($LASTEXITCODE) { throw "Cannot set permissions on $path" }
    }

    if ($env:UNINSTALL -eq '1') {
        Stop-Program $task $exe
        Stop-Program $kumaTask (Join-Path $node 'node.exe')
        if (Test-Path $kuma) { Unregister-ScheduledTask -TaskName $kumaTask -Confirm:$false -ErrorAction SilentlyContinue }
        Unregister-ScheduledTask -TaskName $task -Confirm:$false -ErrorAction SilentlyContinue
        Remove-NetFirewallRule -Name $task -ErrorAction SilentlyContinue
        Remove-Item $app -Recurse -Force -ErrorAction SilentlyContinue
        Write-Host "Removed. Settings and history in $state were kept."
        return
    }

    # The program next to this script (offline package), otherwise the latest release.
    $tmp = Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid())
    New-Item -ItemType Directory $tmp | Out-Null
    try {
        $source = if ($PSScriptRoot) { Join-Path $PSScriptRoot 'kuma-dash.exe' }
        if (-not ($source -and (Test-Path $source))) {
            if (-not (Get-Command gh -ErrorAction SilentlyContinue)) { throw "GitHub CLI (gh) is missing: install it and run 'gh auth login', or use the offline package" }
            gh release download -R $repo -p 'kuma-dash-windows-x64.zip' -D $tmp
            if ($LASTEXITCODE) { throw 'Download failed' }
            Expand-Archive (Join-Path $tmp 'kuma-dash-windows-x64.zip') $tmp
            $source = Join-Path $tmp 'kuma-dash.exe'
        }

        $created = -not (Test-Path $conf)
        if ($created) {
            $url = $env:KUMA_URL; $user = $env:KUMA_USER; $password = $env:KUMA_PASSWORD; $key = $env:KUMA_API_KEY
            if (-not $url) {
                $url = 'http://127.0.0.1:3001'
                $probe = New-Object Net.Sockets.TcpClient
                try { $probe.Connect('127.0.0.1', 3001); Write-Host "Found something at $url; using it as the existing Uptime Kuma." }
                catch { $user = 'kuma-dash'; $password = New-Password } finally { $probe.Close() }
            }
            # An existing Kuma: its account lets the dashboard manage devices, a key alone only shows them.
            if (-not $user -and -not $key) {
                $user = Read-Host 'Uptime Kuma user name'
                $secret = Read-Host 'Uptime Kuma password' -AsSecureString
                $password = (New-Object Net.NetworkCredential('', $secret)).Password
                $key = Read-Host 'API key (only if API keys are in use there, otherwise press Enter)'
            }
        }

        Stop-Program $task $exe
        New-Item -ItemType Directory -Force $app, $state, $data | Out-Null
        Copy-Item $source $exe -Force
        # The service account reads settings and writes only to the data folder.
        Protect-Path $state '*S-1-5-19:(OI)(CI)RX'
        Protect-Path $data '*S-1-5-19:(OI)(CI)M'
        if ($created) {
            $admin = New-Password
            $tv = New-Password
            $bind = if ($env:BIND) { $env:BIND } else { '127.0.0.1:8080' }
            $lines = "KUMA_URL=$url", "KUMA_USER=$user", "KUMA_PASSWORD=$password", "KUMA_API_KEY=$key", "BIND=$bind", "DASH_USERS=admin:${admin}:admin,tv:${tv}:viewer",
                "DB_PATH=$(Join-Path $data 'kuma-dash.db')", '# More settings: see README.md'
            [IO.File]::WriteAllLines($conf, [string[]]$lines)
        }
        # "kuma-dash" is the account of the Uptime Kuma that this script installs. After an uninstall its data is still there.
        $installed = Get-Content (Join-Path $kuma 'INSTALLED') -ErrorAction SilentlyContinue
        if ((Get-Content $conf) -contains 'KUMA_USER=kuma-dash' -and "$installed" -ne $kumaVersion) { Install-Kuma $tmp }
    } finally { Remove-Item $tmp -Recurse -Force -ErrorAction SilentlyContinue }

    $bind = (Get-Content $conf | Where-Object { $_ -match '^BIND=' } | Select-Object -Last 1) -replace '^BIND=', ''
    if (-not $bind) { $bind = '127.0.0.1:8080' }
    $port = ($bind -split ':')[-1]

    Remove-NetFirewallRule -Name $task -ErrorAction SilentlyContinue
    if ($bind -notmatch '^(127\.|\[::1\])') {
        New-NetFirewallRule -Name $task -DisplayName 'kuma-dash' -Direction Inbound -Protocol TCP -LocalPort $port `
            -Program $exe -Profile Domain, Private -Action Allow | Out-Null
    }

    Start-AtBoot $task $exe "--config `"$conf`"" $data

    $up = $false
    for ($i = 0; $i -lt 15 -and -not $up; $i++) {
        Start-Sleep 1
        $client = New-Object Net.Sockets.TcpClient
        try { $client.Connect('127.0.0.1', [int]$port); $up = [bool](Get-Process -Name 'kuma-dash' -ErrorAction SilentlyContinue) } catch { } finally { $client.Close() }
    }
    if (-not $up) { throw "The dashboard did not start. To see why, run: & '$exe' --config '$conf'" }

    Write-Host ''
    Write-Host "Dashboard: http://127.0.0.1:$port   TV: http://127.0.0.1:$port/?tv=1"
    if ($created) {
        Write-Host "Sign in:   admin / $admin"
        Write-Host "TV:        tv / $tv"
        Write-Host "Both are stored in $conf"
        # A new Uptime Kuma needs a minute to prepare its database.
        $basic = [Convert]::ToBase64String([Text.Encoding]::ASCII.GetBytes("admin:$admin"))
        $ok = $false
        for ($i = 0; $i -lt 90 -and -not $ok; $i++) {
            try {
                $r = Invoke-RestMethod "http://127.0.0.1:$port/api/snapshot" -Headers @{ Authorization = "Basic $basic" } -TimeoutSec 10
                $ok = ($r.updated -and -not $r.error) -or $r.error -eq 'No devices yet'
            } catch { }
            if (-not $ok) { Start-Sleep 2 }
        }
        if (-not $ok) { Write-Warning "No connection to Uptime Kuma yet. Check KUMA_* in $conf, then: Stop-ScheduledTask $task; Start-ScheduledTask $task" }
        Write-Host 'Next: sign in and open "Devices & alerts" to add or import devices.'
    } else { Write-Host "Upgraded. Settings and sign-ins were kept" }
}
