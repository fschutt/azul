package com.azul;

import com.azul.AzulHostInvoker.CallbackWithData;

public class Opengl {
    static class State {
        float rotationDeg = 0.0f;
        float stepDeg = 15.0f;
    }

    public static void main(String[] args) {
        var model = new State();
        var app = App.create(model, Opengl::layout);
        try (app) {
            app.run(WindowCreateOptions.create());
        }
    }

    private static AzEventFilter.ByValue click() {
        return EventFilterHelpers.hover(
            HoverEventFilter.MouseUp.value);
    }

    private static Dom div(String css) {
        return Dom.createDiv().withCss(css);
    }

    private static Dom text(String text) {
        return Dom.createPWithText(text);
    }

    private static Dom button(
            String label,
            State data,
            CallbackWithData<State> callback) {
        return div("padding:6px 14px;margin-right:8px;"
                + "background:#2d3f5e;color:white;"
                + "border:1px solid #4a6a9e;font-size:12px;"
                + "cursor:pointer;")
            .withChild(text(label))
            .withCallback(click(), data, callback);
    }

    static Update onRotate(State data, CallbackInfo info) {
        data.rotationDeg += data.stepDeg;
        data.rotationDeg %= 360.0f;
        return Update.RefreshDom;
    }

    static Update onFaster(State data, CallbackInfo info) {
        data.stepDeg = Math.min(90.0f, data.stepDeg + 5.0f);
        return Update.RefreshDom;
    }

    static Update onSlower(State data, CallbackInfo info) {
        data.stepDeg = Math.max(5.0f, data.stepDeg - 5.0f);
        return Update.RefreshDom;
    }

    static Dom layout(State data, LayoutCallbackInfo info) {
        var title = div("color:white;font-size:22px;"
                + "margin-bottom:16px;")
            .withChild(text("OpenGL Integration Demo"));

        var quad = div(String.format(
            "width:160px;height:160px;background:#39c0ed;"
            + "border-radius:12px;"
            + "box-shadow:0px 0px 24px rgba(0,0,0,0.6);"
            + "transform:rotate(%.0fdeg);",
            data.rotationDeg));

        var stage = div("flex-grow:1;min-height:280px;"
                + "border-radius:10px;background:#222222;"
                + "display:flex;align-items:center;"
                + "justify-content:center;margin-bottom:16px;")
            .withChild(quad);

        var readout = div("color:#9fb0c4;font-size:12px;")
            .withChild(text(String.format(
                "%.0f deg   step %.0f deg",
                data.rotationDeg,
                data.stepDeg)));

        var controls = div("display:flex;flex-direction:row;"
                + "align-items:center;")
            .withChild(button("Rotate", data, Opengl::onRotate))
            .withChild(button("Faster", data, Opengl::onFaster))
            .withChild(button("Slower", data, Opengl::onSlower))
            .withChild(readout);

        return Dom.createBody()
            .withCss("display:flex;flex-direction:column;"
                + "height:100%;padding:20px;"
                + "background:#16213e;font-family:sans-serif;")
            .withChild(title)
            .withChild(stage)
            .withChild(controls);
    }
}
