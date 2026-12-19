$ErrorActionPreference = "Stop"
$base = "https://gstreamer.freedesktop.org/data/pkg/windows/1.26.11/msvc"
$files = [ordered]@{
    "gstreamer-1.0-msvc-x86_64-1.26.11.msi" = "31cbc21fa0950b5c1e79c80959b2799805cb05a7a35953a13a9f790776137605"
    "gstreamer-1.0-devel-msvc-x86_64-1.26.11.msi" = "af0a0720692052aaf5fb0cf2847ef34a87016ef0f914328d516f049e6c86f587"
}
$root = Join-Path $env:RUNNER_TEMP "gstreamer-sdk"
foreach ($entry in $files.GetEnumerator()) {
    $msi = Join-Path $env:RUNNER_TEMP $entry.Key
    curl.exe --fail --silent --show-error --location --retry 5 --retry-all-errors --connect-timeout 20 "$base/$($entry.Key)" --output $msi
    if ($LASTEXITCODE -ne 0) { throw "GStreamer download failed" }
    if ((Get-FileHash $msi -Algorithm SHA256).Hash -ne $entry.Value) {
        throw "Unexpected hash for $($entry.Key)"
    }
    $log = "$msi.log"
    $install = Start-Process msiexec.exe -Wait -PassThru -ArgumentList @(
        "/i", "`"$msi`"", "/qn", "/norestart", "ALLUSERS=1", "ADDLOCAL=ALL",
        "INSTALLDIR=`"$root`"", "/l*v", "`"$log`""
    )
    if ($install.ExitCode -notin @(0, 3010)) {
        Get-Content $log -Tail 70
        throw "GStreamer MSI failed: $($install.ExitCode)"
    }
}
$candidates = @(
    $root, "C:\gstreamer\1.0\msvc_x86_64", "$env:ProgramFiles\gstreamer\1.0\msvc_x86_64",
    [Environment]::GetEnvironmentVariable("GSTREAMER_1_0_ROOT_MSVC_X86_64", "Machine")
) | Where-Object { $_ }
$sdk = $candidates | Where-Object {
    Test-Path (Join-Path $_ "lib/pkgconfig/gstreamer-1.0.pc")
} | Select-Object -First 1
if (!$sdk) { throw "Could not locate the GStreamer development SDK" }
$pkgconfig = Join-Path $sdk "bin/pkg-config.exe"
if (!(Test-Path $pkgconfig)) {
    $installed = Get-Command pkg-config.exe -ErrorAction SilentlyContinue
    if (!$installed) {
        choco install pkgconfiglite -y --no-progress
        if ($LASTEXITCODE -ne 0) { throw "Could not install pkg-config" }
        $installed = Get-Command pkg-config.exe
    }
    $pkgconfig = $installed.Source
}
$env:Path = "$(Join-Path $sdk 'bin');$env:Path"
$env:PKG_CONFIG_PATH = Join-Path $sdk "lib/pkgconfig"
& $pkgconfig --modversion gstreamer-1.0 gstreamer-app-1.0
if ($LASTEXITCODE -ne 0) { throw "pkg-config cannot resolve the GStreamer SDK" }
"GSTREAMER_SDK=$sdk" >> $env:GITHUB_ENV
"PKG_CONFIG=$pkgconfig" >> $env:GITHUB_ENV
"PKG_CONFIG_PATH=$env:PKG_CONFIG_PATH" >> $env:GITHUB_ENV
(Join-Path $sdk "bin") >> $env:GITHUB_PATH
