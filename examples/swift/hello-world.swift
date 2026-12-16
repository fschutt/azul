import Azul

final class Counter {
    var count = 5
}

func onClick(
    _ counter: Counter,
    _ info: CallbackInfo
) -> Update {
    counter.count += 1
    return .refreshDom
}

func layout(
    _ counter: Counter,
    _ info: LayoutCallbackInfo
) -> Dom {
    let label = Dom.pWithText(String(counter.count))
        .withCss("font-size: 32px; margin: 0;")

    let button = Button("Increase counter")
        .withOnClick(counter, onClick: onClick)
        .dom()
        .withCss("flex-grow: 1;")

    return Dom.body()
        .withChild(label)
        .withChild(button)
}

let window = WindowCreateOptions(layout)
let app = App(Counter(), AppConfig())
app.run(window)
