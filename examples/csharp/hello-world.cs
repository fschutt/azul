using Azul;

var model = new DataModel(5);
using var app = App.Create(model, AppConfig.Create());
app.Run(WindowCreateOptions.Create<DataModel>(Layout));

static Update OnClick(DataModel data, CallbackInfo info)
{
    data.Counter += 1;
    return Update.RefreshDom;
}

static Dom Layout(DataModel data, LayoutCallbackInfo info)
{
    var label = Dom.CreatePWithText(data.Counter.ToString())
        .WithCss("font-size: 32px; margin: 0;");

    var button = Button.Create("Increase counter")
        .OnClick(data, OnClick)
        .Dom()
        .WithCss("flex-grow: 1;");

    return Dom.CreateBody()
        .WithChild(label)
        .WithChild(button);
}

class DataModel(uint counter)
{
    public uint Counter = counter;
}
