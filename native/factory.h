#pragma once
#include <memory>
#include "rust/cxx.h"

class QQmlApplicationEngine;

namespace recorder {
class Backend;
struct PreviewSource;
std::unique_ptr<Backend> make_backend();
void install_preview_provider(QQmlApplicationEngine& engine, rust::Box<PreviewSource> source);
}
