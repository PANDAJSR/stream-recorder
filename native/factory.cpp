#include "factory.h"
#include "stream-recorder/src/ui.cxxqt.h"

std::unique_ptr<recorder::Backend> recorder::make_backend()
{
    return std::make_unique<Backend>();
}
