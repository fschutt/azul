package com.azul

class Counter {
    var count: Int = 5
}

fun layout(data: Counter, info: LayoutCallbackInfo): Dom {
    val label = Dom.createPWithText(data.count.toString())
        .withCss("font-size: 32px; margin: 0;")
    val button = Button.create("Increase counter")
        .withOnClick(data, ::onClick)
        .dom()
        .withCss("flex-grow: 1;")

    return Dom.createBody()
        .withChild(label)
        .withChild(button)
}

fun onClick(data: Counter, info: CallbackInfo): Update {
    data.count++
    return Update.RefreshDom
}

fun main() {
    App.create(Counter(), ::layout).use { app ->
        val options = WindowCreateOptions.create()
        app.run(options)
    }
}
