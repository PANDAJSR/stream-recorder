fn main() {
    println!("cargo:rerun-if-changed=qml/Main.qml");
    println!("cargo:rerun-if-changed=qml/PreviewTile.qml");
    println!("cargo:rerun-if-changed=native/factory.h");
    cxx_qt_build::CxxQtBuilder::new()
        .qt_module("Quick")
        .include_dir("native")
        .file("src/ui.rs")
        .cpp_file("native/factory.cpp")
        .qrc("qml/app.qrc")
        .build();
}
