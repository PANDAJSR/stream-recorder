#include "factory.h"
#include "stream-recorder/src/ui.cxxqt.h"

#include <QQmlApplicationEngine>
#include <QQuickImageProvider>
#include <utility>

namespace {
class PreviewProvider final : public QQuickImageProvider {
public:
    explicit PreviewProvider(rust::Box<recorder::PreviewSource> source)
        : QQuickImageProvider(QQuickImageProvider::Image), source_(std::move(source))
    {
    }

    QImage requestImage(const QString& id, QSize* size, const QSize&) override
    {
        bool valid = false;
        const auto slot = id.section('/', 0, 0).toUInt(&valid);
        QImage image = valid ? source_->preview_image(slot) : QImage{};
        if (size) {
            *size = image.size();
        }
        return image;
    }

private:
    rust::Box<recorder::PreviewSource> source_;
};
} // namespace

std::unique_ptr<recorder::Backend> recorder::make_backend()
{
    return std::make_unique<Backend>();
}

void recorder::install_preview_provider(QQmlApplicationEngine& engine, rust::Box<PreviewSource> source)
{
    engine.addImageProvider(QStringLiteral("preview"), new PreviewProvider(std::move(source)));
}
