package com.azul;

public class Infinity {
    private static final int TOTAL_ROWS = 1000000;
    private static final int ROW_HEIGHT = 22;
    private static final int VISIBLE_ROWS = 48;
    private static final int COL_WIDTH = 92;
    private static final int ROW_HEAD_WIDTH = 52;
    private static final long MASK = 0xFFFFFFFFL;

    private static final String[] COL_LABELS = {
        "A", "B", "C", "D", "E", "F",
        "G", "H", "I", "J", "K", "L"
    };
    private static final String[] COL_TITLES = {
        "Order", "Product", "Region", "Qty", "Unit", "Net",
        "Tax", "Total", "Q1", "Q2", "Q3", "Q4"
    };
    private static final String[] PRODUCTS = {
        "Widget", "Gasket", "Flange", "Bearing",
        "Bracket", "Spindle", "Coupler", "Sleeve"
    };
    private static final String[] REGIONS = {
        "North", "South", "East", "West", "Central"
    };

    private static final float SHEET_WIDTH =
        ROW_HEAD_WIDTH + COL_LABELS.length * COL_WIDTH;

    private static final String CORNER_CSS =
        "box-sizing:border-box;"
        + "width:%dpx;min-width:%dpx;height:24px;"
        + "line-height:24px;border-right:1px solid #9aa2ae;"
        + "background:#d3d8e0;";
    private static final String HEADER_CSS =
        "box-sizing:border-box;"
        + "width:%dpx;min-width:%dpx;height:24px;"
        + "line-height:24px;padding-left:6px;font-size:11px;"
        + "font-weight:bold;color:#33404f;overflow:hidden;"
        + "border-right:1px solid #9aa2ae;";
    private static final String ROW_HEAD_CSS =
        "box-sizing:border-box;"
        + "width:%dpx;min-width:%dpx;height:%dpx;"
        + "line-height:%dpx;text-align:center;font-size:11px;"
        + "color:#444444;background:#eceff4;"
        + "border-right:1px solid #b6bcc6;"
        + "border-bottom:1px solid #d7dbe2;";
    private static final String CELL_CSS =
        "box-sizing:border-box;"
        + "width:%dpx;min-width:%dpx;height:%dpx;"
        + "line-height:%dpx;padding-left:6px;"
        + "padding-right:6px;font-size:12px;color:#1f2933;"
        + "text-align:%s;overflow:hidden;"
        + "border-right:1px solid #d7dbe2;"
        + "border-bottom:1px solid #d7dbe2;";
    private static final String VIEW_CSS =
        "display:flex;flex-grow:1;overflow-y:auto;"
        + "overflow-x:hidden;background:#ffffff;";
    private static final String STATUS_CSS =
        "padding:4px 12px;background:#f1f3f6;"
        + "border-top:1px solid #c9ced6;"
        + "color:#55606e;font-size:11px;";

    static class State {
        int totalRows = TOTAL_ROWS;
    }

    public static void main(String[] args) {
        var app = App.create(new State(), Infinity::layout);
        try (app) {
            app.run(windowOptions());
        }
    }

    private static WindowCreateOptions windowOptions() {
        var options = WindowCreateOptions.create();
        options.editWindowState(window -> {
            window.setTitle("Infinity - 1M row spreadsheet");
            window.editSize(size -> {
                size.dimensions.width = SHEET_WIDTH + 18.0f;
                size.dimensions.height = 620.0f;
            });
        });
        return options;
    }

    private static long hash2(int row, int col) {
        long h = (row * 2654435761L ^ col * 40503L) & MASK;
        h ^= h >> 13;
        h = (h * 1274126177L) & MASK;
        return h ^ (h >> 16);
    }

    private static String cellText(int row, int col) {
        long h = hash2(row, col);
        if (col == 0) {
            return String.format("SO-%06d", 100000 + row);
        }
        if (col == 1) {
            return PRODUCTS[(int) (h % PRODUCTS.length)];
        }
        if (col == 2) {
            return REGIONS[(int) (h % REGIONS.length)];
        }
        if (col == 3) {
            return String.valueOf(h % 90 + 10);
        }
        return String.format("%d.%02d", h % 900 + 10, h % 100);
    }

    private static Dom div(String css) {
        return Dom.createDiv().withCss(css);
    }

    private static Dom text(String text) {
        return Dom.createPWithText(text);
    }

    private static Dom cell(String text, String css) {
        return div(css).withChild(text(text));
    }

    private static Dom columnHeader() {
        var header = div("display:flex;flex-direction:row;"
            + "background:#dfe3ea;"
            + "border-bottom:1px solid #9aa2ae;");
        var corner = String.format(
            CORNER_CSS, ROW_HEAD_WIDTH, ROW_HEAD_WIDTH);
        header.addChild(cell("", corner));
        var css = String.format(
            HEADER_CSS, COL_WIDTH, COL_WIDTH);
        for (int col = 0; col < COL_LABELS.length; col++) {
            var label = COL_LABELS[col];
            var title = label + "   " + COL_TITLES[col];
            header.addChild(cell(title, css));
        }
        return header;
    }

    private static Dom sheetRow(int row) {
        var band = row % 2 == 0 ? "#ffffff" : "#f6f8fb";
        var line = div(String.format(
            "display:flex;flex-direction:row;"
            + "height:%dpx;background:%s;",
            ROW_HEIGHT,
            band));
        var head = String.format(
            ROW_HEAD_CSS,
            ROW_HEAD_WIDTH,
            ROW_HEAD_WIDTH,
            ROW_HEIGHT,
            ROW_HEIGHT);
        line.addChild(cell(String.valueOf(row + 1), head));
        for (int col = 0; col < COL_LABELS.length; col++) {
            var align = col >= 3 ? "right" : "left";
            var css = String.format(
                CELL_CSS,
                COL_WIDTH,
                COL_WIDTH,
                ROW_HEIGHT,
                ROW_HEIGHT,
                align);
            line.addChild(cell(cellText(row, col), css));
        }
        return line;
    }

    private static LogicalRect rect(
            float x,
            float y,
            float width,
            float height) {
        return LogicalRect.create(
            AzLogicalPosition.create(x, y),
            AzLogicalSize.create(width, height));
    }

    static VirtualViewReturn renderRows(
            State data,
            VirtualViewCallbackInfo info) {
        int total = data.totalRows;
        float scrollY = Math.max(
            0.0f, info.getScrollOffset().y);
        int row = (int) (scrollY / ROW_HEIGHT);
        int first = Math.min(row, total - 1);
        int count = Math.min(VISIBLE_ROWS, total - first);

        var container = Dom.createDiv();
        for (int i = 0; i < count; i++) {
            container.addChild(sheetRow(first + i));
        }

        return VirtualViewReturn.withDom(
            container,
            rect(0.0f,
                first * ROW_HEIGHT,
                SHEET_WIDTH,
                count * ROW_HEIGHT),
            rect(0.0f,
                0.0f,
                SHEET_WIDTH,
                total * ROW_HEIGHT));
    }

    static Dom layout(State data, LayoutCallbackInfo info) {
        var title = div("padding:8px 12px;background:#217346;"
                + "color:white;font-size:13px;"
                + "font-weight:bold;")
            .withChild(text(String.format(
                "Sheet1  -  %d rows x %d columns",
                data.totalRows,
                COL_LABELS.length)));

        var view = Dom.createVirtualView(
                data, Infinity::renderRows)
            .withCss(VIEW_CSS);

        var status = div(STATUS_CSS)
            .withChild(text("Ready   -   only the visible band "
                + "of cells exists in the DOM"));

        return Dom.createBody()
            .withCss("display:flex;flex-direction:column;"
                + "height:100%;margin:0;padding:0;"
                + "font-family:sans-serif;background:#ffffff;")
            .withChild(title)
            .withChild(columnHeader())
            .withChild(view)
            .withChild(status);
    }
}
