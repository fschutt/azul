import azul;
import std.file : readText;
import std.path : buildPath, dirName;

enum docPath = buildPath(
    __FILE_FULL_PATH__.dirName,
    "..",
    "assets",
    "spreadsheet.xhtml");

Dom errorDom(string message)
{
    auto heading = Dom.div()
        .withCss(
            "font-size:20px;font-weight:bold;color:#a61b1b;" ~
            "margin-bottom:8px;")
        .withChild(Dom.pWithText("XHTML load failed"));

    auto detail = Dom.div()
        .withCss("font-size:13px;color:#5f2120;")
        .withChild(Dom.pWithText(message));

    return Dom.body()
        .withCss(
            "display:flex;flex-direction:column;padding:24px;" ~
            "background:#fdf2f2;")
        .withChild(heading)
        .withChild(detail);
}

Dom layout(Object data, LayoutCallbackInfo info)
{
    try
    {
        auto parsed = Xml.fromStr(readText(docPath));
        return Dom.fromParsedXml(parsed);
    }
    catch (Exception error)
    {
        return errorDom(error.msg);
    }
}

void main()
{
    auto window = WindowCreateOptions(&layout);
    auto app = App(new Object, AppConfig());
    app.run(window);
}
