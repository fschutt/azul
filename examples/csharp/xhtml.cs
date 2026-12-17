using System;
using System.IO;
using System.Runtime.CompilerServices;
using Azul;

const string HeadingStyle =
    "font-size:20px;font-weight:bold;" +
    "color:#a61b1b;margin-bottom:8px;";
const string DetailStyle = "font-size:13px;color:#5f2120;";
const string PageStyle =
    "display:flex;flex-direction:column;" +
    "padding:24px;background:#fdf2f2;";

using var app = App.Create(new Viewer(), AppConfig.Create());
app.Run(WindowCreateOptions.Create<Viewer>(Layout));

static string DocPath([CallerFilePath] string path = "") =>
    Path.GetFullPath(
        Path.Combine(path, "../../assets/spreadsheet.xhtml"));

static Dom ErrorDom(string message)
{
    var heading = Dom.CreateDiv()
        .WithCss(HeadingStyle)
        .WithChild(Dom.CreatePWithText("XHTML load failed"));
    var detail = Dom.CreateDiv()
        .WithCss(DetailStyle)
        .WithChild(Dom.CreatePWithText(message));
    return Dom.CreateBody()
        .WithCss(PageStyle)
        .WithChild(heading)
        .WithChild(detail);
}

static Dom Layout(Viewer data, LayoutCallbackInfo info)
{
    try
    {
        var src = File.ReadAllText(DocPath());
        return Dom.CreateFromParsedXml(Xml.FromStr(src));
    }
    catch (IOException error)
    {
        return ErrorDom(error.Message);
    }
    catch (InvalidOperationException error)
    {
        return ErrorDom(error.Message);
    }
}

class Viewer;
