#!/bin/sh
# Provision a dedicated, reusable Windows/SQL Server test VM on macOS.
# Windows automation: https://github.com/KuroStrike/winserver-mac
# CU11 build and digest: https://support.microsoft.com/kb/5129223
set -eu
umask 077

usage() {
    cat <<'USAGE'
Usage: install-windows-server-2025-evaluation-x64-sql-server-with-macos-qemu.sh [--help]

Run to create, resume or start the same VM. This performs an unattended
installation under the Microsoft Windows Server evaluation and SQL Server
Developer terms. Windows Server Evaluation lasts 180 days.

Mac prerequisites:
  brew install qemu kurostrike/tap/winserver sqlcmd
  (winserver handles unattended Windows Setup; SQL provisioning runs over SSH.)

Defaults: Windows Server 2025 Standard Evaluation x64 (Desktop Experience),
4 vCPUs, 8 GiB RAM, 80 GiB growing disk, SQL Server 2025 Enterprise Developer
CU11, TCP 127.0.0.1:11433. Allow several hours for an initial emulated install.
The VM and private credentials live in ~/.mssql-rust-qemu. After setup:
  . ~/.mssql-rust-qemu/test.env
  WINSERVER_HOME=~/.mssql-rust-qemu/windows winserver stop mssql2025

Optional environment variables:
  WINDOWS_ISO    Local Microsoft English Windows Server 2025 Evaluation x64 ISO
  SQL_ISO        Local Microsoft SQLServer2025-x64-ENU-EntDev.iso
  SQL_CU         Local Microsoft SQLServer2025-KB5129223-x64.exe
  SQL_PORT       Mac loopback port (default 11433)
  VM_HOME        Dedicated absolute state directory (default ~/.mssql-rust-qemu)

By default Windows media is fetched by winserver. SQL media is downloaded
inside Windows and cached there. For identical input media across clean
installs, retain the three Microsoft downloads and supply their local paths.
USAGE
}

die() { printf '%s\n' "$*" >&2; exit 1; }

case $# in
    0) ;;
    1) case $1 in --help|-h) usage; exit 0 ;; *) die "Unknown argument: $1 (see --help)" ;; esac ;;
    *) die "See --help for usage." ;;
esac
[ "$(uname -s)" = Darwin ] || die "This installer requires macOS."
for program in winserver qemu-system-x86_64 qemu-img sqlcmd ssh scp ssh-keygen openssl; do
    command -v "$program" >/dev/null || die "Missing $program. See --help for prerequisites."
done
# winserver base64-encodes the unattend passwords and needs base64's output on
# one line. Homebrew's old `base64` formula wraps it at 72 columns with CRLF,
# which Windows Setup can't decode: Setup fails in the oobeSystem pass
# ("Failed to decode password", 0x8030000b) and `winserver wait` times out.
# Run winserver with the system tools first on its PATH, and check.
winserver() { env PATH="/usr/bin:/bin:$PATH" winserver "$@"; }
[ "$(head -c 78 /dev/zero | env PATH="/usr/bin:/bin:$PATH" base64 | wc -l | tr -d ' ')" = 1 ] ||
    die "base64 wraps its output, so winserver's unattend passwords would be unreadable to Windows Setup."
state=${VM_HOME:-"$HOME/.mssql-rust-qemu"}
case $state in /*) ;; *) die "VM_HOME must be an absolute path." ;; esac
port=${SQL_PORT:-11433}
case $port in ''|*[!0-9]*|0*) die "Invalid SQL_PORT: $port" ;; esac
[ "$port" -le 65535 ] || die "SQL_PORT must be in 1..65535."
for file in "${WINDOWS_ISO:-}" "${SQL_ISO:-}" "${SQL_CU:-}"; do
    [ -z "$file" ] || { [ -f "$file" ] && [ -r "$file" ]; } || die "Cannot read $file"
done
mkdir -p "$state"
export WINSERVER_HOME="$state/windows"
vm=mssql2025
lock=$state/install.lock
mkdir "$lock" 2>/dev/null || die "Install lock exists: $lock. If a previous installer was killed, confirm it has exited before removing the empty lock directory."
trap 'rmdir "$lock"' 0
trap 'exit 1' HUP INT TERM

# Separate the VM's login key and its host key database from the user's SSH setup.
key=$state/admin-key
password=$state/sa-password
if [ -d "$WINSERVER_HOME/vms/$vm" ]; then
    [ -s "$key" ] && [ -s "$password" ] ||
        die "The existing VM is missing local credentials. Restore them from its original state directory."
fi
if [ ! -f "$key" ]; then
    ssh-keygen -q -t ed25519 -N '' -f "$key"
fi
if [ ! -s "$password" ]; then
    random=$(openssl rand -hex 24)
    printf 'Aa1!%s' "$random" > "$password.new"
    mv "$password.new" "$password"
fi

if [ ! -d "$WINSERVER_HOME/vms/$vm" ]; then
    set -- create "$vm" --arch x64 --backend qemu --edition standard --desktop \
        --memory 8G --cpus 4 --disk 80G --ssh-key "$key.pub" --no-start
    if [ -n "${WINDOWS_ISO:-}" ]; then
        set -- "$@" --iso "$WINDOWS_ISO"
    else
        winserver fetch x64
    fi
    winserver "$@"
fi
info=$(winserver info "$vm")
field() { printf '%s\n' "$info" | awk -v name="$1" '$1 == name {print $2}'; }
[ "$(field Backend)/$(field Architecture)" = qemu/x64 ] || die "Existing VM is not QEMU x64."
case $(field State) in
    stopped) winserver start "$vm" --headless ;;
    running) ;;
    *) die "Unknown state from winserver info $vm." ;;
esac
winserver wait "$vm" --timeout 480

# winserver info prints "Ports  RDP <port>, SSH <port>, WinRM <port>".
info=$(winserver info "$vm")
ssh_port=$(printf '%s\n' "$info" | awk '$1 == "Ports" && $4 == "SSH" {gsub(/,/, "", $5); print $5}')
case $ssh_port in ''|*[!0-9]*) die "Cannot read the SSH port from winserver info." ;; esac
remote=Administrator@127.0.0.1
guest_ssh() {
    ssh -i "$key" -p "$ssh_port" -o IdentitiesOnly=yes -o BatchMode=yes \
        -o StrictHostKeyChecking=accept-new -o "UserKnownHostsFile=\"$state/known_hosts\"" \
        -o ConnectTimeout=10 "$@"
}
upload() {
    scp -q -i "$key" -P "$ssh_port" -o IdentitiesOnly=yes -o BatchMode=yes \
        -o StrictHostKeyChecking=yes -o "UserKnownHostsFile=\"$state/known_hosts\"" \
        "$1" "$remote:mssql-test/$2"
}
guest_ssh "$remote" 'powershell.exe -NoProfile -Command "New-Item -Force -Type Directory mssql-test | Out-Null"'
# Upload via a temporary name so an interrupted transfer is never used as media.
if [ -n "${SQL_ISO:-}" ]; then
    upload "$SQL_ISO" developer.iso.part
    guest_ssh "$remote" 'powershell.exe -NoProfile -Command "Move-Item -Force mssql-test/developer.iso.part mssql-test/developer.iso"'
fi
if [ -n "${SQL_CU:-}" ]; then
    upload "$SQL_CU" cu11.exe.part
    guest_ssh "$remote" 'powershell.exe -NoProfile -Command "Move-Item -Force mssql-test/cu11.exe.part mssql-test/cu11.exe"'
fi

cat > "$state/provision.ps1" <<'POWERSHELL'
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
try {
    $os = Get-CimInstance Win32_OperatingSystem
    $edition = (Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion').EditionID
    if ($os.Caption -notlike '*Windows Server 2025*' -or $edition -ne 'ServerStandardEval' -or
        $env:PROCESSOR_ARCHITECTURE -ne 'AMD64') { throw "Unexpected guest: $($os.Caption) $edition" }
    Set-Location $PSScriptRoot
    $boot = $os.LastBootUpTime.Ticks
    if (Test-Path .\restart-required) {
        if ((Get-Content .\restart-required) -eq "$boot") { exit 0 }
        Remove-Item .\restart-required
    }
    $target = '17.0.5065.9'
    $cuHash = '7BA23981F036D7E57ECB57EFC9C4C8F09CC53BC93D0949DEC057DF8C34EF9EB6'
    function Fetch($url, $path) {
        Write-Host "Downloading $path"
        & curl.exe --fail --location --retry 3 --output "$path.part" $url
        if ($LASTEXITCODE) { throw "Download failed: $url" }
        Move-Item -Force "$path.part" $path
    }
    function RunSetup($exe, $arguments) {
        $p = Start-Process -FilePath $exe -ArgumentList $arguments -Wait -PassThru
        if ($p.ExitCode -eq 3010) {
            Set-Content .\restart-required "$boot"
            exit 0
        }
        if ($p.ExitCode -ne 0) { throw "Setup exit $($p.ExitCode). See C:\Program Files\Microsoft SQL Server\170\Setup Bootstrap\Log\Summary.txt" }
    }
    if (-not (Get-Service MSSQLSERVER -ErrorAction SilentlyContinue)) {
        $iso = Join-Path $PSScriptRoot 'developer.iso'
        if (-not (Test-Path $iso)) {
            $download = 'C:\SqlDevMedia'
            New-Item -Force -Type Directory $download | Out-Null
            Fetch 'https://go.microsoft.com/fwlink/?linkid=2344711&clcid=0x409' 'developer.exe'
            $signature = Get-AuthenticodeSignature .\developer.exe
            if ($signature.Status -ne 'Valid' -or $signature.SignerCertificate.Subject -notmatch 'O=Microsoft Corporation,') {
                throw 'Could not authenticate the Microsoft SQL Developer media downloader.'
            }
            # This downloader (SQL2025-SSEI-EntDev 17.x) exits -1 at once, with no
            # log, if given /IACCEPTSQLSERVERLICENSETERMS; the license is accepted
            # by the setup.exe run below. English is its default and the ISO name.
            RunSetup "$PSScriptRoot\developer.exe" "/ACTION=Download /MEDIATYPE=ISO /MEDIAPATH=$download /QUIET"
            Move-Item "$download\SQLServer2025-x64-ENU-EntDev.iso" $iso
        }
        $disc = Get-DiskImage -ImagePath $iso
        if (-not $disc.Attached) { $disc = Mount-DiskImage -ImagePath $iso -PassThru }
        try {
            $letter = ($disc | Get-Volume).DriveLetter
            $sa = (Get-Content -Raw .\sa-password).Trim()
            $admin = [Security.Principal.WindowsIdentity]::GetCurrent().Name
            Write-Host 'Installing SQL Server Database Engine'
            RunSetup "${letter}:\setup.exe" @('/Q','/ACTION=Install','/FEATURES=SQLENGINE',
                '/INSTANCENAME=MSSQLSERVER','/UPDATEENABLED=False','/TCPENABLED=1',
                '/SQLSVCSTARTUPTYPE=Automatic','/SECURITYMODE=SQL',"/SAPWD=$sa",
                "/SQLSYSADMINACCOUNTS=`"$admin`"",'/IACCEPTSQLSERVERLICENSETERMS','/SUPPRESSPRIVACYSTATEMENTNOTICE')
        } finally { Dismount-DiskImage -ImagePath $iso | Out-Null }
    }
    $instance = (Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Microsoft SQL Server\Instance Names\SQL').MSSQLSERVER
    $version = (Get-ItemProperty "HKLM:\SOFTWARE\Microsoft\Microsoft SQL Server\$instance\Setup").PatchLevel
    if ([version]$version -gt [version]$target) { throw "Existing build $version exceeds pinned build $target." }
    if ($version -ne $target) {
        if (-not (Test-Path .\cu11.exe)) {
            # The Microsoft Update Catalog serves signed, content-addressed downloads.
            $id = '3cf009e6-175d-4b51-935c-51916325e141'
            $ids = ConvertTo-Json -Compress -InputObject @(@{updateID=$id;uidInfo=$id;size=0})
            $reply = Invoke-WebRequest -UseBasicParsing -Method Post -Body @{updateIDs=$ids} -Uri 'https://www.catalog.update.microsoft.com/DownloadDialog.aspx'
            $url = [regex]::Match($reply.Content, 'https://[a-zA-Z0-9.-]+\.(?:windowsupdate|microsoft)\.com/[^''"\s]*kb5129223[^''"\s]*\.exe', 'IgnoreCase').Value
            if (-not $url) { throw 'CU11 download unavailable. Set SQL_CU to the Microsoft KB5129223 x64 executable and rerun.' }
            Fetch $url 'cu11.exe'
        }
        if ((Get-FileHash .\cu11.exe -Algorithm SHA256).Hash -ne $cuHash) {
            Remove-Item .\cu11.exe
            throw 'CU11 SHA-256 mismatch. Supply the KB5129223 package with SQL_CU.'
        }
        Write-Host 'Installing CU11 (KB5129223)'
        RunSetup "$PSScriptRoot\cu11.exe" '/quiet /action=patch /instancename=MSSQLSERVER /IAcceptSQLServerLicenseTerms'
    }
    Start-Service MSSQLSERVER
} catch {
    [Console]::Error.WriteLine($_.Exception.Message)
    exit 1
} finally {
    Remove-Item "$PSScriptRoot\sa-password" -Force -ErrorAction SilentlyContinue
}
exit 0
POWERSHELL

upload "$state/provision.ps1" provision.ps1
boot_id() {
    guest_ssh "$remote" 'powershell.exe -NoProfile -Command "(Get-CimInstance Win32_OperatingSystem).LastBootUpTime.Ticks"' | tr -d '\r'
}
reboots=0
while :; do
    boot=$(boot_id)
    case $boot in ''|*[!0-9]*) die "Could not read the Windows boot time." ;; esac
    upload "$password" sa-password
    guest_ssh "$remote" 'powershell.exe -NoProfile -ExecutionPolicy RemoteSigned -File mssql-test/provision.ps1' ||
        die "Windows SQL provisioning failed. Rerun to resume."
    restart=$(guest_ssh "$remote" 'powershell.exe -NoProfile -Command "Test-Path mssql-test/restart-required"')
    case $(printf '%s' "$restart" | tr -d '\r') in
        False) break ;;
        True) ;;
        *) die "Could not determine whether SQL Setup requires a reboot." ;;
    esac
    [ "$reboots" -lt 2 ] || die "SQL Setup repeatedly requested a reboot."
    reboots=$((reboots + 1))
    guest_ssh "$remote" 'shutdown.exe /r /t 5'
    attempts=0
    while [ "$attempts" -lt 120 ]; do
        sleep 10
        next_boot=$(boot_id 2>/dev/null) || next_boot=
        case $next_boot in ''|*[!0-9]*) ;; *) [ "$next_boot" = "$boot" ] || break ;; esac
        attempts=$((attempts + 1))
    done
    [ "$attempts" -lt 120 ] || die "Timed out waiting for Windows to restart."
done

# The forwarded connection terminates on guest loopback. No Windows firewall
# change is necessary. Key the master socket by port to allow a port override.
control=$state/tunnel-$port
if ! guest_ssh -S "$control" -O check "$remote" >/dev/null 2>&1; then
    guest_ssh -M -S "$control" -fNT -o ExitOnForwardFailure=yes \
        -o ServerAliveInterval=15 -o ServerAliveCountMax=3 \
        -L "127.0.0.1:$port:127.0.0.1:1433" "$remote"
fi

SQLCMDPASSWORD=$(cat "$password")
export SQLCMDPASSWORD
query="IF CONVERT(varchar(40), SERVERPROPERTY('ProductVersion')) <> '17.0.5065.9'
 OR CONVERT(varchar(100), SERVERPROPERTY('Edition')) NOT LIKE '%Developer%'
 THROW 50000, 'Expected SQL Server 2025 Developer CU11', 1;
SELECT @@VERSION;"
attempts=0
until sqlcmd -S "tcp:127.0.0.1,$port" -U sa -C -b -l 5 -t 15 -Q "$query" >"$state/sql-check.log" 2>&1; do
    attempts=$((attempts + 1))
    if [ "$attempts" -ge 30 ]; then
        cat "$state/sql-check.log" >&2
        die "SQL login/build check failed through the loopback tunnel."
    fi
    sleep 5
done
cat "$state/sql-check.log"
printf "export MSSQL_TEST_CONNECTION_STRING='server=tcp:127.0.0.1,%s;user=sa;password=%s;TrustServerCertificate=true'\n" \
    "$port" "$SQLCMDPASSWORD" >"$state/test.env.new"
mv "$state/test.env.new" "$state/test.env"
printf 'SQL Server is ready on 127.0.0.1:%s. Source the private environment file: %s/test.env\n' "$port" "$state"
