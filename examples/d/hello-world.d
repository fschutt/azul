module hello_world;

import azul;
import std.conv : to;

final class Counter
{
    int count = 5;
}

Update onClick(Counter counter, CallbackInfo info)
{
    counter.count += 1;
    return Update.refreshDom;
}

Dom layout(Counter counter, LayoutCallbackInfo info)
{
    auto label = Dom.pWithText(counter.count.to!string)
        .withCss("font-size: 32px; margin: 0;");

    auto button = Button("Increase counter")
        .withOnClick(counter, &onClick)
        .dom()
        .withCss("flex-grow: 1;");

    return Dom.body()
        .withChild(label)
        .withChild(button);
}

void main()
{
    auto window = WindowCreateOptions(&layout);
    auto app = App(new Counter, AppConfig());
    app.run(window);
}
