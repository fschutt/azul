package com.azul;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;

public class Xhtml {
    private static final Path DOC_PATH =
        Path.of("..", "assets", "spreadsheet.xhtml");

    public static void main(String[] args) {
        var app = App.create(new Object(), Xhtml::layout);
        try (app) {
            app.run(WindowCreateOptions.create());
        }
    }

    private static Dom block(String css, String text) {
        return Dom.createDiv()
            .withCss(css)
            .withChild(Dom.createPWithText(text));
    }

    private static Dom errorDom(String message) {
        var heading = block(
            "font-size:20px;font-weight:bold;"
            + "color:#a61b1b;margin-bottom:8px;",
            "XHTML load failed");
        var detail = block(
            "font-size:13px;color:#5f2120;",
            message);
        return Dom.createBody()
            .withCss("display:flex;flex-direction:column;"
                + "padding:24px;background:#fdf2f2;")
            .withChild(heading)
            .withChild(detail);
    }

    static Dom layout(Object data, LayoutCallbackInfo info) {
        try {
            var source = Files.readString(DOC_PATH);
            return Dom.createFromParsedXml(Xml.fromStr(source));
        } catch (IOException | RuntimeException err) {
            return errorDom(err.toString());
        }
    }
}
