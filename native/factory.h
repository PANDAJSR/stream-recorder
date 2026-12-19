#pragma once
#include <memory>

namespace recorder {
class Backend;
std::unique_ptr<Backend> make_backend();
}
