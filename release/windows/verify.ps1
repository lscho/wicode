param([string]$Target = 'x86_64-pc-windows-msvc')
$ErrorActionPreference = 'Stop'
$platform = switch ($Target) {
    'x86_64-pc-windows-msvc'  { 'windows-x64' }
    'aarch64-pc-windows-msvc' { 'windows-arm64' }
    default { throw "unsupported Windows target: $Target" }
}
$root = (Resolve-Path "$PSScriptRoot/../..").Path
$version = (& node "$PSScriptRoot/../common/version.mjs").Trim()
if ($LASTEXITCODE -ne 0) { throw 'cannot read the VERSION file' }
$bundle = "$root/target/$Target/release/bundle"
$work = Join-Path $env:RUNNER_TEMP 'wicode-installer-verification'
New-Item -ItemType Directory -Force $work | Out-Null
$update = "$root/crates/winc-app/src/updates/installer/update.ps1"
# The NSIS installer changes the user's Path and the MSI changes the machine's.
function Get-CommandPath([string]$Kind) {
    $scope = if ($Kind -eq 'nsis') { 'User' } else { 'Machine' }
    @([Environment]::GetEnvironmentVariable('Path', $scope) -split ';' | ForEach-Object { $_.TrimEnd('\') })
}
# File associations and the file manager take the icon from the executable itself.
$shell = Add-Type -Name Shell -Namespace WiCodeVerify -PassThru -MemberDefinition '[DllImport("shell32.dll", CharSet = CharSet.Unicode)] public static extern uint ExtractIconEx(string file, int index, IntPtr large, IntPtr small, uint count);'
if ($shell::ExtractIconEx("$root/target/$Target/release/wicode.exe", -1, [IntPtr]::Zero, [IntPtr]::Zero, 0) -lt 1) { throw 'wicode.exe has no embedded icon' }
foreach ($kind in @('nsis', 'msi')) {
    $directory = Join-Path $work "$kind installation with spaces"
    $suffix = if ($kind -eq 'nsis') { '-setup.exe' } else { '.msi' }
    # msiexec cannot open a package path written with forward slashes (error 1619).
    $setup = (Resolve-Path "$bundle/$kind/WiCode-$version-$platform$suffix").Path
    $classes = if ($kind -eq 'nsis') { 'HKCU:\Software\Classes' } else { 'HKLM:\Software\Classes' }
    $appPath = "$(if ($kind -eq 'nsis') { 'HKCU:' } else { 'HKLM:' })\Software\Microsoft\Windows\CurrentVersion\App Paths\wicode.exe"
    # An earlier NSIS version listed wicode in each type's OpenWithProgids; installing must remove it.
    # `New-Item -Force` also creates missing parent keys, but it would recreate an existing key and
    # drop other programs' entries, so it runs only when the key is missing.
    # The Start menu and Windows' app lists show the name WiCode. The NSIS shortcut goes in the user's
    # Start menu, the MSI one in a WiCode folder of the machine's; an existing lowercase shortcut must
    # not keep its name.
    $menu = if ($kind -eq 'nsis') { [Environment]::GetFolderPath('Programs') } else { Join-Path ([Environment]::GetFolderPath('CommonPrograms')) 'WiCode' }
    if ($kind -eq 'nsis') {
        Set-Content -LiteralPath (Join-Path $menu 'wicode.lnk') -Value ''
        $listing = "$classes\.json\OpenWithProgids"
        if (-not (Test-Path -LiteralPath $listing)) { New-Item -Force -Path $listing | Out-Null }
        New-ItemProperty -Force -LiteralPath $listing -Name 'wicode.JSON' -Value '' | Out-Null
        # An earlier version also added the context menu to each type; installing must remove it.
        New-Item -Force -Path "$classes\SystemFileAssociations\.json\shell\wicode\command" | Out-Null
    }
    $backup = $null
    try {
        if ($kind -eq 'nsis') {
            $process = Start-Process -FilePath $setup -ArgumentList "/S /D=$directory" -Wait -PassThru
        } else {
            $process = Start-Process msiexec.exe -ArgumentList "/i `"$setup`" /qn /norestart INSTALLFOLDER=`"$directory`"" -Wait -PassThru
        }
        if ($process.ExitCode -notin @(0, 1641, 3010)) { throw "$kind installation failed: $($process.ExitCode)" }
        foreach ($file in @('wicode.exe', 'wicode-pty.exe', 'conpty.dll', 'OpenConsole.exe', 'wicode-installation', 'wicode-watch', 'bin/wicode', 'bin/wicode.cmd')) {
            if (-not (Test-Path "$directory/$file")) { throw "${kind}: missing $file" }
        }
        # The remote servers are downloaded when a host needs one, not installed.
        if (Test-Path "$directory/wicode-server-*") { throw "${kind}: remote servers are installed" }
        if ((Get-Content "$directory/bin/wicode" -Raw) -match "`r") { throw "${kind}: bin/wicode has CRLF line endings" }
        if ((Get-CommandPath $kind) -notcontains "$directory\bin") { throw "${kind}: bin is not on the Path" }
        if ((Get-Content "$directory/wicode-installation" -Raw).Trim() -ne $kind) { throw 'incorrect installation marker' }
        # Each type's ProgID shows the document icon of its group.
        foreach ($pair in @(@('JSON', 'json'), @('MD', 'markdown'), @('RS', 'rust'), @('SQL', 'code'), @('TEX', 'markup'), @('PDF', 'text'), @('WICODE-PROJECT', 'project'))) {
            $icon = (Get-ItemProperty -LiteralPath "$classes\wicode.$($pair[0])\DefaultIcon").'(default)'
            if ($icon -ne "$directory\icons\$($pair[1]).ico") { throw "${kind}: wrong icon for $($pair[0]): $icon" }
            if (-not (Test-Path -LiteralPath $icon)) { throw "${kind}: missing $icon" }
        }
        # .wicode-project is WiCode's own type and opens with it by default.
        $project = (Get-ItemProperty -LiteralPath "$classes\.wicode-project").'(default)'
        if ($project -ne 'wicode.WICODE-PROJECT') { throw "${kind}: .wicode-project does not open with wicode: $project" }
        $command = (Get-ItemProperty -LiteralPath "$classes\wicode.JSON\shell\open\command").'(default)'
        if ($command -ne "`"$directory\wicode.exe`" `"%1`"") { throw "${kind}: wrong open command: $command" }
        if ($null -eq (Get-ItemProperty -LiteralPath "$classes\Applications\wicode.exe\SupportedTypes").'.json') { throw "${kind}: json is not a supported type" }
        if ((Get-ItemProperty -LiteralPath "$classes\Applications\wicode.exe").FriendlyAppName -cne 'WiCode') { throw "${kind}: the application is not named WiCode" }
        # Files chosen to open with wicode.exe show the plain document icon, not the program icon.
        $icon = (Get-ItemProperty -LiteralPath "$classes\Applications\wicode.exe\DefaultIcon").'(default)'
        if ($icon -ne "$directory\icons\file.ico") { throw "${kind}: wrong icon for files opened with wicode: $icon" }
        # A new installation does not add the Explorer context menu, and no version adds it per type.
        if (Test-Path -LiteralPath "$classes\SystemFileAssociations\.json\shell\wicode") { throw "${kind}: the context menu is still added per type" }
        if (Test-Path -LiteralPath "$classes\*\shell\wicode") { throw "${kind}: the context menu is added by default" }
        # The wicode: URL scheme hands the whole link to wicode.exe.
        if ($null -eq (Get-ItemProperty -LiteralPath "$classes\wicode").'URL Protocol') { throw "${kind}: wicode is not a URL scheme" }
        $command = (Get-ItemProperty -LiteralPath "$classes\wicode\shell\open\command").'(default)'
        if ($command -ne "`"$directory\wicode.exe`" `"%1`"") { throw "${kind}: wrong URL scheme command: $command" }
        $exe = (Get-ItemProperty -LiteralPath $appPath).'(default)'
        if ($exe -ne "$directory\wicode.exe") { throw "${kind}: wrong App Paths target: $exe" }
        if ($null -ne (Get-ItemProperty -LiteralPath $appPath).Path) { throw "${kind}: App Paths sets Path" }
        $link = Get-ChildItem -LiteralPath $menu -Filter 'wicode.lnk'
        if (@($link).Count -ne 1 -or $link.Name -cne 'WiCode.lnk') { throw "${kind}: the Start menu shortcut is not named WiCode" }
        if ($kind -eq 'msi' -and (Get-Item -LiteralPath $menu).Name -cne 'WiCode') { throw 'msi: the Start menu folder is not named WiCode' }
        if ($kind -eq 'nsis' -and (Get-ItemProperty -LiteralPath 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\wicode').DisplayName -cne 'WiCode') { throw 'nsis: the installed app is not listed as WiCode' }
        # A new installation lists wicode under the types it opens. For types Windows runs on
        # double-click (BAT, CMD) a listed handler would replace running the script with a question,
        # so those are never listed or registered.
        $listed = { param($type) $null -ne (Get-ItemProperty -LiteralPath "$classes\.$type\OpenWithProgids" -ErrorAction SilentlyContinue)."wicode.$type" }
        foreach ($type in @('json', 'txt')) {
            if (-not (& $listed $type)) { throw "${kind}: wicode is not listed under .$type" }
        }
        foreach ($type in @('bat', 'cmd')) {
            if (& $listed $type) { throw "${kind}: wicode is listed under .$type" }
            if (Test-Path -LiteralPath "$classes\wicode.$type") { throw "${kind}: $type must not be registered" }
        }
        $inMenu = { Test-Path -LiteralPath "$classes\*\shell\wicode" }
        if ($kind -eq 'nsis') {
            # Both are the user's choice: once made it survives a later silent installation, which is
            # how updates run, until the other value is passed.
            $steps = @(
                @('/FILETYPES=0', $false, $false), @('', $false, $false), @('/FILETYPES=1', $true, $false), @('', $true, $false),
                @('/CONTEXTMENU=1', $true, $true), @('', $true, $true), @('/CONTEXTMENU=0', $true, $false), @('', $true, $false)
            )
            foreach ($step in $steps) {
                $process = Start-Process -FilePath $setup -ArgumentList "/S $($step[0]) /D=$directory" -Wait -PassThru
                if ($process.ExitCode -ne 0) { throw "nsis installation with '$($step[0])' failed: $($process.ExitCode)" }
                if ((& $listed 'json') -ne $step[1]) { throw "nsis: after '$($step[0])' the json listing is not $($step[1])" }
                if ((& $inMenu) -ne $step[2]) { throw "nsis: after '$($step[0])' the context menu is not $($step[2])" }
            }
            # An installation from before the choices were recorded keeps what it had: the context
            # menu, which was always added, and no listing.
            Remove-ItemProperty -LiteralPath 'HKCU:\Software\lscho\wicode' -Name 'ContextMenu', 'FileTypes'
            $process = Start-Process -FilePath $setup -ArgumentList "/S /D=$directory" -Wait -PassThru
            if ($process.ExitCode -ne 0) { throw "nsis installation over an earlier version failed: $($process.ExitCode)" }
            if ((& $listed 'json') -or -not (& $inMenu)) { throw 'nsis: an earlier installation did not keep its context menu and listing' }
            # A running WiCode keeps wicode.exe and wicode-pty.exe open; here only the terminal helper runs,
            # until its input closes. The installer then replaces neither and fails, and it waits for
            # a helper that exits within a few seconds, as after WiCode quits.
            $marked = @{}
            foreach ($file in @('wicode.exe', 'wicode-pty.exe')) {
                [IO.File]::AppendAllText("$directory/$file", "`0")
                $marked[$file] = (Get-FileHash "$directory/$file").Hash
            }
            $start = New-Object Diagnostics.ProcessStartInfo "$directory\wicode-pty.exe"
            $start.UseShellExecute = $false
            $start.RedirectStandardInput = $true
            $start.RedirectStandardOutput = $true
            $helper = [Diagnostics.Process]::Start($start)
            # Bounded: a silent installation that asked to close WiCode would wait for an answer.
            $process = [Diagnostics.Process]::Start($setup, "/S /D=$directory")
            if (-not $process.WaitForExit(60000)) {
                $process.Kill()
                $helper.StandardInput.Close()
                throw 'nsis: the installation over a running terminal helper did not end'
            }
            if ($process.ExitCode -eq 0) { throw 'nsis: installed over a running terminal helper' }
            foreach ($file in @('wicode.exe', 'wicode-pty.exe')) {
                if ((Get-FileHash "$directory/$file").Hash -ne $marked[$file]) { throw "nsis: changed $file while WiCode was running" }
            }
            $process = [Diagnostics.Process]::Start($setup, "/S /D=$directory")
            Start-Sleep -Seconds 2
            $helper.StandardInput.Close()
            $process.WaitForExit()
            if ($process.ExitCode -ne 0) { throw "nsis installation after the terminal helper exited failed: $($process.ExitCode)" }
            foreach ($file in @('wicode.exe', 'wicode-pty.exe')) {
                if ((Get-FileHash "$directory/$file").Hash -ne (Get-FileHash "$root/target/$Target/release/$file").Hash) { throw "nsis: $file was not replaced after WiCode quit" }
            }
        } else {
            $process = Start-Process msiexec.exe -ArgumentList "/i `"$setup`" /qn /norestart ADDLOCAL=ContextMenu INSTALLFOLDER=`"$directory`"" -Wait -PassThru
            if ($process.ExitCode -notin @(0, 1641, 3010)) { throw "msi: adding the context menu failed: $($process.ExitCode)" }
        }
        # Explorer context menu, once chosen: one entry for every file opens the file, folders and
        # their empty space open the folder. The label follows the installer's language.
        foreach ($verb in @(@('*', '%1'), @('Directory', '%V'), @('Directory\Background', '%V'))) {
            $key = "$classes\$($verb[0])\shell\wicode"
            if (-not (Get-ItemProperty -LiteralPath $key -ErrorAction SilentlyContinue).'(default)') { throw "${kind}: no context menu label under $($verb[0])" }
            $command = (Get-ItemProperty -LiteralPath "$key\command").'(default)'
            if ($command -ne "`"$directory\wicode.exe`" `"$($verb[1])`"") { throw "${kind}: wrong context menu command under $($verb[0]): $command" }
        }
        # A short-lived parent exercises the updater's wait before reinstalling.
        $parent = Start-Process powershell.exe -ArgumentList '-NoProfile -Command "Start-Sleep -Seconds 2"' -PassThru -WindowStyle Hidden
        # The updater is started the way the application starts it: `-Command` with the script
        # inlined, and its parameters in `WINC_UPDATE_*` environment variables. Passing them as
        # `-File` arguments would reach a script that no longer declares `param`, leaving every
        # parameter empty.
        # The updater deletes $Setup after running, while a same-version MSI maintenance install
        # must receive the original package path/filename (otherwise msiexec fails with 1603).
        # Back up $setup first and restore it in `finally` so uninstall and asset collection keep it.
        $backup = Join-Path $work "backup-$kind$suffix"
        Copy-Item -LiteralPath $setup -Destination $backup -Force
        $env:WINC_UPDATE_PARENT = "$($parent.Id)"
        $env:WINC_UPDATE_SETUP = $setup
        $env:WINC_UPDATE_SHA256 = (Get-FileHash -LiteralPath $setup -Algorithm SHA256).Hash
        $env:WINC_UPDATE_EXE = "$directory/wicode.exe"
        $env:WINC_UPDATE_KIND = $kind
        $env:WINC_UPDATE_RELAUNCH = '0'
        # The updater counts an NSIS installation that leaves wicode.exe unchanged as failed, since
        # that is how a file still in use shows. Reinstalling the same build must therefore replace
        # something, so the installed executables first differ from the package. Running the same
        # MSI again is a maintenance installation that replaces no files, so it stays as installed.
        if ($kind -eq 'nsis') {
            foreach ($file in @('wicode.exe', 'wicode-pty.exe')) {
                [IO.File]::AppendAllText("$directory/$file", "`0")
            }
        }
        $log = Join-Path (Split-Path -Parent $setup) 'install-error.log'
        Remove-Item -LiteralPath $log -ErrorAction SilentlyContinue
        & powershell.exe -NoProfile -NonInteractive -Command (Get-Content -LiteralPath $update -Raw)
        $status = $LASTEXITCODE
        Remove-Item Env:WINC_UPDATE_* -ErrorAction SilentlyContinue
        if ($status -ne 0) {
            if (Test-Path -LiteralPath $log) { Get-Content -LiteralPath $log | Write-Host }
            throw "$kind updater failed"
        }
        foreach ($file in @('wicode.exe', 'wicode-pty.exe')) {
            if ((Get-FileHash "$directory/$file").Hash -ne (Get-FileHash "$root/target/$Target/release/$file").Hash) {
                throw "$kind update changed $file"
            }
        }
    } finally {
        if ($backup -and (Test-Path -LiteralPath $backup)) {
            if (-not (Test-Path -LiteralPath $setup)) {
                Copy-Item -LiteralPath $backup -Destination $setup -Force
            }
            Remove-Item -LiteralPath $backup -Force -ErrorAction SilentlyContinue
        }
        if ($kind -eq 'nsis' -and (Test-Path "$directory/uninstall.exe")) {
            $uninstall = Start-Process "$directory/uninstall.exe" -ArgumentList '/S' -Wait -PassThru
        } elseif ($kind -eq 'msi') {
            $uninstall = Start-Process msiexec.exe -ArgumentList "/x `"$setup`" /qn /norestart" -Wait -PassThru
        }
    }
    foreach ($file in @('conpty.dll', 'OpenConsole.exe')) {
        if (Test-Path "$directory/$file") { throw "${kind}: uninstall left $file behind" }
    }
    if ((Get-CommandPath $kind) -contains "$directory\bin") { throw "${kind}: uninstall left bin on the Path" }
    if (Test-Path -LiteralPath "$classes\wicode.JSON") { throw "${kind}: uninstall left the file type behind" }
    if (Test-Path "$directory/icons") { throw "${kind}: uninstall left the icons behind" }
    if (Test-Path -LiteralPath "$classes\Applications\wicode.exe") { throw "${kind}: uninstall left the application behind" }
    foreach ($key in @('*', 'SystemFileAssociations\.json', 'Directory', 'Directory\Background')) {
        if (Test-Path -LiteralPath "$classes\$key\shell\wicode") { throw "${kind}: uninstall left the context menu under $key" }
    }
    if (Test-Path -LiteralPath "$classes\wicode") { throw "${kind}: uninstall left the URL scheme behind" }
    if (Test-Path -LiteralPath $appPath) { throw "${kind}: uninstall left the App Paths entry behind" }
    if (Test-Path -LiteralPath (Join-Path $menu 'WiCode.lnk')) { throw "${kind}: uninstall left the Start menu shortcut behind" }
}
Expand-Archive "$bundle/portable/WiCode-$version-$platform-portable.zip" "$work/portable" -Force
if ((Test-Path "$work/portable/wicode-installation") -or -not (Test-Path "$work/portable/wicode-pty.exe") -or -not (Test-Path "$work/portable/conpty.dll") -or -not (Test-Path "$work/portable/OpenConsole.exe") -or -not (Test-Path "$work/portable/bin/wicode") -or -not (Test-Path "$work/portable/wicode-watch") -or (Test-Path "$work/portable/wicode-server-*") -or -not (Test-Path "$work/portable/data/README.txt")) { throw 'invalid portable layout' }
