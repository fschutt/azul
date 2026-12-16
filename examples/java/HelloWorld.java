package com.azul;

class Counter {
    public int count = 5;
}

public class HelloWorld {
    public static void main(String[] args) {
        var model = new Counter();
        var app = App.create(model, HelloWorld::layout);
        try (app) {
            app.run(WindowCreateOptions.create());
        }
    }

    static Dom layout(Counter data, LayoutCallbackInfo info) {
        var text = String.valueOf(data.count);
        var label = Dom.createPWithText(text)
            .withCss("font-size: 32px; margin: 0;");
        var button = Button.create("Increase counter")
            .withOnClick(data, HelloWorld::onClick)
            .dom()
            .withCss("flex-grow: 1;");

        return Dom.createBody()
            .withChild(label)
            .withChild(button);
    }

    static Update onClick(Counter data, CallbackInfo info) {
        data.count++;
        return Update.RefreshDom;
    }
}
