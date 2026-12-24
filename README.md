# Stream Recorder

在 Windows 上查看和独立录制局域网 SRS 推流。适用于每路 Osmo 素材和 OBS 节目画面（PGM）分开落盘。

## 使用

1. 在 Mac 上启用 SRS 的 HTTP API 和 HTTP-FLV。可用 [示例配置](examples/srs.conf) 启动独立 SRS 6 实例：

   ```sh
   docker run --rm --name stream-recorder-srs \
     -p 1935:1935 -p 1985:1985 -p 18080:8080 \
     --mount "type=bind,source=$PWD/examples/srs.conf,target=/usr/local/srs/conf/recorder.conf,readonly" \
     ossrs/srs:6 ./objs/srs -c conf/recorder.conf
   ```

2. 把 Osmo 设成 `rtmp://Mac-IP:1935/live/osmo`。OBS 用自定义推流服务器 `rtmp://127.0.0.1:1935/live` 和串流密钥 `pgm`，视频编码用 H.264，音频用 AAC，关键帧间隔建议 1–2 秒。
3. 从 [GitHub Releases](https://github.com/PANDAJSR/stream-recorder/releases/latest) 下载 Windows x64 安装包，或解压便携版后启动 `stream-recorder.exe`。
4. 打开顶栏的「选项」，填写 `http://Mac-IP:1985`（SRS API）、`http://Mac-IP:18080`（HTTP-FLV）和本地录制目录，然后点「保存」。顶栏的 − / + 可调整为 1–4 列。每路可独立开始、停止和分割。
5. 「打开上一段」用系统默认播放器打开已完成的 MP4，也可直接在剪辑软件导入该文件。

服务端需要提供 `GET /api/v1/streams/`、`GET /api/v1/vhosts/` 和默认 vhost 的 `/app/name.flv`。应用每两秒刷新在线列表。建议把 SRS API 和录制端留在同一可信局域网。

## 录制行为

- 每路只连接一次 HTTP-FLV。视频墙使用静音的 720p / 最高 30 fps 预览。每路可以暂停或继续预览，暂停时仍可录制、分割和封存。MP4 写入源 H.264/AAC 压缩包，保留源分辨率和帧率。
- 录制期间可以保存新目录。当前段留在原处，下次分割或新录制会使用新目录。
- 开始和分割会等视频关键帧。录制中的文件使用 `.mp4.part`，封装完成后原子改名为 `.mp4`。结束录制时请等待最后一段完成。
- 推流断开时封存当前文件。如果该路仍处于录制状态，恢复后会另起一段。
- 文件名包含 Windows 录制机本地时间，可用于粗略定位。多机位逐帧对齐需要单独的时间码或共同的声画标记。
- 当前支持 SRS 默认 vhost 的 H.264 和可选 AAC 输入。预览和录制不转码生成新 H.264 视频。

## 开发

- Rust stable、Qt 6.12（包含 Qt5Compat 和 ShaderTools）、C++ 编译器、GStreamer 1.22+ 运行时与开发包。
- Windows 使用 MSVC x64 和官方 GStreamer MSVC 开发包。将 Qt 的 `qmake` 放进 PATH 或设置 `QMAKE`，将 GStreamer 的 `lib/pkgconfig` 加进 `PKG_CONFIG_PATH`。
- `cargo build --locked`。Windows 打包和冒烟测试见 [工作流](.github/workflows/windows.yml)。

## 时移分段上传

在「选项」中可以配置自动分段和上传目标。

- 自动分段时长支持 10–30 秒，默认 15 秒
- 云盘 WebDAV 填写运行 SeewoPan WebDAV 代理的地址
- 云盘用户名和密码使用 WebDAV 代理的认证信息
- 云盘目录填写分段文件保存目录，例如 `carnival/segments`
- VPS 地址填写观看端服务的根地址
- 录制器 Token 必须与 VPS 的 `RECORDER_TOKEN` 一致
- 流标识默认是 `pgm`

每个分段会在关键帧处封存为 MP4，录制不会等待上传完成。上传失败的分段会留在本地并在后台重试。上传成功后，录制器从 SeewoPan 直链接口获取公开 URL，再把时间元数据提交到 VPS。

VPS 观看端需要设置 `ADMIN_PASSWORD`、`RECORDER_TOKEN` 和 `TIMESHIFT_DATA_FILE`。管理员页面地址是 `/admin`。
