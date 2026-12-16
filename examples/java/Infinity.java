package com.azul;

import com.azul.AzulHostInvoker.CallbackWithData;

public class Infinity {
    private static final int TOTAL_ROWS = 1000000;
    private static final int ROW_HEIGHT = 22;
    private static final int VISIBLE_ROWS = 60;
    private static final int PAGE = 25;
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

    private static final String CORNER_CSS =
        "width:%dpx;min-width:%dpx;height:24px;"
        + "line-height:24px;border-right:1px solid #9aa2ae;"
        + "background:#d3d8e0;";
    private static final String HEADER_CSS =
        "width:%dpx;min-width:%dpx;height:24px;"
        + "line-height:24px;padding-left:6px;font-size:11px;"
        + "font-weight:bold;color:#33404f;overflow:hidden;"
        + "border-right:1px solid #9aa2ae;";
    private static final String ROW_HEAD_CSS =
        "width:%dpx;min-width:%dpx;height:%dpx;"
        + "line-height:%dpx;text-align:center;font-size:11px;"
        + "color:#444444;background:#eceff4;"
        + "border-right:1px solid #b6bcc6;"
        + "border-bottom:1px solid #d7dbe2;";
    private static final String CELL_CSS =
        "width:%dpx;min-width:%dpx;height:%dpx;"
        + "line-height:%dpx;padding-left:6px;"
        + "padding-right:6px;font-size:12px;color:#1f2933;"
        + "text-align:%s;overflow:hidden;"
        + "border-right:1px solid #d7dbe2;"
        + "border-bottom:1px solid #d7dbe2;";

    static class State {
        int totalRows = TOTAL_ROWS;
        int firstRow = 0;
    }

    public static void main(String[] args) {
        var model = new State();
        var app = App.create(model, Infinity::layout);
        try (app) {
            app.run(WindowCreateOptions.create());
        }
    }

    private static AzEventFilter.ByValue scroll() {
        return EventFilterHelpers.hover(
            HoverEventFilter.Scroll.value);
    }

    private static AzEventFilter.ByValue click() {
        return EventFilterHelpers.hover(
            HoverEventFilter.MouseUp.value);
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

    private static Dom sheetRows(State data) {
        var grid = Dom.createDiv();
        int end = data.firstRow + VISIBLE_ROWS;
        end = Math.min(end, data.totalRows);
        for (int row = data.firstRow; row < end; row++) {
            grid.addChild(sheetRow(row));
        }
        return grid;
    }

    private static Update scrollBy(State data, int rows) {
        int last = data.totalRows - VISIBLE_ROWS;
        int first = Math.min(last, data.firstRow + rows);
        first = Math.max(0, first);
        if (first == data.firstRow) {
            return Update.DoNothing;
        }
        data.firstRow = first;
        return Update.RefreshDom;
    }

    static Update onScroll(State data, CallbackInfo info) {
        var delta = info.getScrollDelta(
            AzDomId.createDefault(), NodeId.create(0));
        if (delta.isEmpty()) {
            return Update.DoNothing;
        }
        int rows = delta.get().y > 0 ? -PAGE : PAGE;
        return scrollBy(data, rows);
    }

    static Update onNext(State data, CallbackInfo info) {
        return scrollBy(data, PAGE);
    }

    static Update onPrev(State data, CallbackInfo info) {
        return scrollBy(data, -PAGE);
    }

    private static Dom pager(
            String label,
            State data,
            CallbackWithData<State> callback) {
        return div("padding:2px 10px;margin-right:6px;"
                + "background:#ffffff;color:#33404f;"
                + "border:1px solid #b6bcc6;font-size:11px;"
                + "cursor:pointer;")
            .withChild(text(label))
            .withCallback(click(), data, callback);
    }

    static Dom layout(State data, LayoutCallbackInfo info) {
        var title = div("padding:8px 12px;background:#217346;"
                + "color:white;font-size:13px;"
                + "font-weight:bold;")
            .withChild(text(String.format(
                "Sheet1  -  %d rows x %d columns",
                data.totalRows,
                COL_LABELS.length)));

        var viewport = div("flex-grow:1;overflow-y:auto;"
                + "overflow-x:hidden;background:#ffffff;")
            .withCallback(scroll(), data, Infinity::onScroll)
            .withChild(sheetRows(data));

        var prev = pager("Prev", data, Infinity::onPrev);
        var next = pager("Next", data, Infinity::onNext);
        var status = div("display:flex;flex-direction:row;"
                + "align-items:center;padding:4px 12px;"
                + "background:#f1f3f6;"
                + "border-top:1px solid #c9ced6;"
                + "color:#55606e;font-size:11px;")
            .withChild(prev)
            .withChild(next)
            .withChild(text(String.format(
                "rows %d - %d of %d",
                data.firstRow + 1,
                data.firstRow + VISIBLE_ROWS,
                data.totalRows)));

        return Dom.createBody()
            .withCss("display:flex;flex-direction:column;"
                + "height:100%;margin:0;padding:0;"
                + "font-family:sans-serif;background:#ffffff;")
            .withChild(title)
            .withChild(columnHeader())
            .withChild(viewport)
            .withChild(status);
    }
}
