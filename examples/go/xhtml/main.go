package main

import (
	"os"
	"path/filepath"
	"runtime"

	azul "azul.rs/ui/go"
)

const headingStyle = "font-size:20px;font-weight:bold;" +
	"color:#a61b1b;margin-bottom:8px;"

const detailStyle = "font-size:13px;color:#5f2120;"

const pageStyle = "display:flex;flex-direction:column;" +
	"padding:24px;background:#fdf2f2;"

type viewer struct{}

func documentPath() string {
	_, file, _, _ := runtime.Caller(0)
	dir := filepath.Dir(file)
	return filepath.Join(dir, "../../assets/spreadsheet.xhtml")
}

func errorDom(message string) *azul.Dom {
	heading := azul.DomCreateDiv().
		WithCss(azul.Str(headingStyle)).
		WithChild(azul.DomCreatePWithText(
			azul.Str("XHTML load failed"),
		))
	detail := azul.DomCreateDiv().
		WithCss(azul.Str(detailStyle)).
		WithChild(azul.DomCreatePWithText(azul.Str(message)))
	return azul.DomCreateBody().
		WithCss(azul.Str(pageStyle)).
		WithChild(heading).
		WithChild(detail)
}

func layout(
	_ *viewer,
	_ *azul.LayoutCallbackInfo,
) *azul.Dom {
	src, err := os.ReadFile(documentPath())
	if err != nil {
		return errorDom(err.Error())
	}

	parsed, err := azul.XmlFromStr(azul.Str(string(src)))
	if err != nil {
		return errorDom(err.Error())
	}
	return azul.DomCreateFromParsedXml(parsed)
}

func main() {
	if err := azul.LoadLibrary(""); err != nil {
		panic(err)
	}

	app := azul.AppCreate(&viewer{}, azul.AppConfigCreate())
	window := azul.WindowCreateOptionsCreate(azul.Bind(layout))
	app.Run(window)
}
