#include "azul17.hpp"
#include <filesystem>
#include <fstream>
#include <sstream>
#include <string>
#include <string_view>

using namespace azul;
using namespace std::string_view_literals;

struct NoState {};

static std::filesystem::path document_path() {
    return std::filesystem::absolute(__FILE__).parent_path()
        / ".." / ".." / "assets"
        / "spreadsheet.xhtml";
}

static Dom error_dom(String message) {
    Dom heading = Dom::create_div()
        .with_css("font-size:20px;font-weight:bold;"
                  "color:#a61b1b;margin-bottom:8px;"sv)
        .with_child(Dom::create_p_with_text(
            "XHTML load failed"sv));
    Dom detail = Dom::create_div()
        .with_css("font-size:13px;color:#5f2120;"sv)
        .with_child(Dom::create_p_with_text(
            std::move(message)));
    return Dom::create_body()
        .with_css("display:flex;flex-direction:column;"
                  "padding:24px;background:#fdf2f2;"sv)
        .with_child(std::move(heading))
        .with_child(std::move(detail));
}

ffi::Dom layout(ffi::RefAny data, ffi::LayoutCallbackInfo) {
    RefAny data_wrapper(data);
    std::filesystem::path path = document_path();
    std::ifstream file(path, std::ios::binary);
    if (!file) return error_dom("cannot open " + path.string());

    std::ostringstream source;
    source << file.rdbuf();

    ResultXmlXmlError parsed = Xml::from_str(source.str());
    if (!parsed.isOk()) return error_dom(parsed.toDbgString());
    Xml xml = std::move(parsed).unwrap();
    return Dom::create_from_parsed_xml(std::move(xml));
}

int main() {
    RefAny data = RefAny::create(NoState());

    WindowCreateOptions window =
        WindowCreateOptions::create(layout);
    App app = App::create(std::move(data), AppConfig::create());
    app.run(std::move(window));
    return 0;
}
