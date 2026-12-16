package com.azul

import scala.util.Using

class Counter {
  var count: Int = 5
}

object HelloWorld {
  def main(args: Array[String]): Unit = {
    val model = new Counter
    Using.resource(App.create(model, layout(_, _))) { app =>
      val options = WindowCreateOptions.create()
      app.run(options)
    }
  }

  def layout(data: Counter, info: LayoutCallbackInfo): Dom = {
    val label = Dom.createPWithText(data.count.toString)
      .withCss("font-size: 32px; margin: 0;")
    val button = Button.create("Increase counter")
      .withOnClick(data, onClick(_, _))
      .dom()
      .withCss("flex-grow: 1;")

    Dom.createBody()
      .withChild(label)
      .withChild(button)
  }

  def onClick(data: Counter, info: CallbackInfo): Update = {
    data.count += 1
    Update.RefreshDom
  }
}
