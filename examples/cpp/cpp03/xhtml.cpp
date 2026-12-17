#include "azul03.hpp"
#include <fstream>
#include <sstream>
#include <string>

using namespace azul;

struct NoState {};

AZ_REFLECT(NoState)

static std::string document_path() {
    std::string path = __FILE__;
    size_t slash = path.find_last_of("/\\");
    std::string folder = path.substr(0, slash + 1);
    return folder + "../../assets/spreadsheet.xhtml";
}

static Dom error_dom(String message) {
    Dom heading = Dom::create_div()
        .with_css(String("font-size:20px;font-weight:bold;"
                         "color:#a61b1b;margin-bottom:8px;"))
        .with_child(Dom::create_p_with_text(
            String("XHTML load failed")));
    Dom detail = Dom::create_div()
        .with_css(String("font-size:13px;color:#5f2120;"))
        .with_child(Dom::create_p_with_text(message));
    return Dom::create_body()
        .with_css(String("display:flex;flex-direction:column;"
                         "padding:24px;background:#fdf2f2;"))
        .with_child(heading)
        .with_child(detail);
}

ffi::Dom layout(ffi::RefAny data, ffi::LayoutCallbackInfo) {
    RefAny data_wrapper(data);
    std::string path = document_path();
    std::ifstream file(path.c_str(), std::ios::binary);
    if (!file) {
        std::string reason = "cannot open " + path;
        return error_dom(String(reason.c_str())).release();
    }

    std::ostringstream source;
    source << file.rdbuf();

    ResultXmlXmlError parsed =
        Xml::from_str(String(source.str().c_str()));
    if (!parsed.isOk())
        return error_dom(parsed.toDbgString()).release();
    Xml xml = parsed.unwrap();
    return Dom::create_from_parsed_xml(xml).release();
}

int main() {
    RefAny data = NoState_upcast(NoState());

    WindowCreateOptions window =
        WindowCreateOptions::create(layout);
    App app = App::create(data, AppConfig::create());
    app.run(window);
    return 0;
}
