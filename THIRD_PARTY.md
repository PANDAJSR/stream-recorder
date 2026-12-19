# Third-party software

- RinUI-rs 0.1.0-alpha.2 (MIT), including RinUI resources and Fluent UI assets. The package includes the upstream notices and license files.
  Source: https://github.com/unDefFtr/rinui-rs/tree/v0.1.0-alpha.2
- Qt 6.12.0, shared libraries under LGPL-3.0 (among applicable licensing options). Source, license texts and build instructions: https://download.qt.io/official_releases/qt/6.12/6.12.0/single/
- GStreamer 1.26.11, shared libraries and plugins from the official MSVC distribution. GStreamer source, build instructions and license information: https://gitlab.freedesktop.org/gstreamer/gstreamer/-/tree/1.26.11
  Distribution and component notices: https://gstreamer.freedesktop.org/data/pkg/windows/1.26.11/msvc/

The application loads Qt and GStreamer dynamically. You can replace their shared libraries with ABI-compatible builds.
