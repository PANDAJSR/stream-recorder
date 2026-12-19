$ErrorActionPreference = "Stop"
$out = New-Item -ItemType Directory -Force "dist/portable"
Copy-Item target/release/stream-recorder.exe,LICENSE,THIRD_PARTY.md,README.md $out
$exe = Join-Path $out.FullName "stream-recorder.exe"
$registry = Join-Path $env:USERPROFILE ".cargo/registry/src"
$rinui = Get-ChildItem "$registry/*/rinui-host-0.1.0-alpha.2" -Directory | Select-Object -First 1
if (!$rinui) { throw "RinUI crate source is missing" }
Copy-Item "$($rinui.FullName)/vendor/LICENSE.*" $out
Copy-Item "$($rinui.FullName)/LICENSE" (Join-Path $out.FullName "LICENSE.RinUI-rs")
$qt = $env:QT_ROOT_DIR
& "$qt/bin/windeployqt.exe" --release --qmldir qml --qmldir "$($rinui.FullName)/vendor/RinUI" $exe
if ($LASTEXITCODE -ne 0) { throw "windeployqt failed" }
$qtLicenses = New-Item -ItemType Directory -Force "$($out.FullName)/qt-licenses"
foreach ($name in @("LGPL-3.0-only", "GPL-3.0-only")) {
    Invoke-WebRequest "https://raw.githubusercontent.com/qt/qtbase/v6.12.0/LICENSES/$name.txt" -OutFile (Join-Path $qtLicenses "$name.txt")
}
$gst = $env:GSTREAMER_SDK
Copy-Item "$gst/bin/*.dll" $out
$plugins = New-Item -ItemType Directory -Force "$($out.FullName)/gst-plugins"
Copy-Item "$gst/lib/gstreamer-1.0/*.dll" $plugins
$scanner = Get-ChildItem $gst -Filter gst-plugin-scanner.exe -Recurse | Select-Object -First 1
if (!$scanner) { throw "GStreamer plugin scanner is missing" }
Copy-Item $scanner.FullName $out
$gstNotices = Join-Path $gst "share/licenses"
if (Test-Path $gstNotices) { Copy-Item $gstNotices (Join-Path $out.FullName "gst-licenses") -Recurse }
foreach ($file in @("platforms/qwindows.dll", "Qt6Core.dll", "gst-plugin-scanner.exe")) {
    if (!(Test-Path (Join-Path $out.FullName $file))) { throw "Missing $file" }
}
Compress-Archive -Path "$($out.FullName)/*" -DestinationPath dist/Stream-Recorder-Portable-x64.zip -Force
$iscc = "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe"
if (!(Test-Path $iscc)) {
    choco install innosetup -y --no-progress
    if ($LASTEXITCODE -ne 0) { throw "Inno Setup installation failed" }
}
& $iscc packaging/setup.iss
if ($LASTEXITCODE -ne 0) { throw "Could not build Windows installer" }
