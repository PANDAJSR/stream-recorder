$ErrorActionPreference = "Stop"
$extract = Join-Path $env:RUNNER_TEMP "recorder-dist-test"
Expand-Archive dist/Stream-Recorder-Portable-x64.zip -DestinationPath $extract -Force
$exe = Join-Path $extract "stream-recorder.exe"
$ffmpeg = Get-Command ffmpeg.exe -ErrorAction SilentlyContinue
if (!$ffmpeg) {
    choco install ffmpeg -y --no-progress
    if ($LASTEXITCODE -ne 0) { throw "FFmpeg fixture tool installation failed" }
    $ffmpeg = Get-Command ffmpeg.exe
}
$ffprobe = Get-Command ffprobe.exe
$python = Get-Command python.exe
$env:Path = ($env:Path -split ';' | Where-Object {
    $_ -and !$_.StartsWith($env:GSTREAMER_SDK, [StringComparison]::OrdinalIgnoreCase) -and
    !$_.StartsWith($env:QT_ROOT_DIR, [StringComparison]::OrdinalIgnoreCase)
}) -join ';'
$env:QT_PLUGIN_PATH = ""
$env:QML_IMPORT_PATH = ""
$env:QML2_IMPORT_PATH = ""
$env:QT_QPA_PLATFORM = "windows"
$env:QT_FORCE_STDERR_LOGGING = "1"
$env:GST_REGISTRY = Join-Path $env:RUNNER_TEMP "recorder-gstreamer-registry.bin"
function Run-Recorder([string[]]$Arguments) {
    $out = Join-Path $env:RUNNER_TEMP "recorder-test-stdout.log"
    $err = Join-Path $env:RUNNER_TEMP "recorder-test-stderr.log"
    Write-Host "Running recorder $($Arguments[0])"
    $job = Start-Process -FilePath $exe -ArgumentList $Arguments -WorkingDirectory $extract `
        -RedirectStandardOutput $out -RedirectStandardError $err -PassThru
    if (!$job.WaitForExit(60000)) {
        $job.Kill()
        Get-Content $err,$out -ErrorAction SilentlyContinue
        throw "Packaged recorder $($Arguments[0]) timed out"
    }
    if ($job.ExitCode -ne 0) {
        Get-Content $err,$out -ErrorAction SilentlyContinue
        Get-Content (Join-Path $env:TEMP "stream-recorder-error.log") -ErrorAction SilentlyContinue
        throw "Packaged recorder $($Arguments[0]) exited with $($job.ExitCode)"
    }
}
Run-Recorder @("--smoke-test")
$fixture = Join-Path $env:RUNNER_TEMP "recorder-fixture.flv"
& $ffmpeg.Source -nostdin -hide_banner -loglevel error -y -f lavfi -i "testsrc2=size=320x180:rate=30" -f lavfi -i "sine=frequency=440:sample_rate=48000" -t 20 -c:v libx264 -preset ultrafast -tune zerolatency -g 30 -c:a aac -f flv $fixture
if ($LASTEXITCODE -ne 0) { throw "Could not generate a recording fixture" }
$serverScript = (Resolve-Path packaging/live_fixture.py).Path
$server = Start-Process -FilePath $python.Source -ArgumentList "`"$serverScript`" `"$fixture`" 18976" -PassThru
try {
    Start-Sleep -Seconds 1
    $records = Join-Path $env:RUNNER_TEMP "recorder-test-segments"
    Run-Recorder @("--media-test", "http://127.0.0.1:18976/live/smoke.flv", "`"$records`"")
    $segments = @(Get-ChildItem $records -Filter *.mp4 -Recurse)
    if ($segments.Count -ne 2 -or (Get-ChildItem $records -Filter *.part -Recurse)) {
        throw "Expected two finalized MP4s after split and stop"
    }
    foreach ($segment in $segments) {
        $metadata = & $ffprobe.Source -v error -show_entries stream=codec_name -of json $segment.FullName | ConvertFrom-Json
        if ($LASTEXITCODE -ne 0 -or "h264" -notin $metadata.streams.codec_name -or "aac" -notin $metadata.streams.codec_name) {
            throw "Missing H.264 or AAC in $($segment.Name)"
        }
        $first = & $ffprobe.Source -v error -select_streams v:0 -read_intervals '%+#1' -show_entries packet=flags -of csv=p=0 $segment.FullName
        if ($first -notmatch '^K') { throw "Segment does not begin on a keyframe" }
    }
} finally {
    Stop-Process -Id $server.Id -ErrorAction SilentlyContinue
}
