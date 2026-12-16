require "azul"

class Counter
  property count = 5
end

def on_click(counter, info)
  counter.count += 1
  Azul::Update::RefreshDom
end

def layout(counter, info)
  label = Azul::Dom.p_with_text(counter.count.to_s)
    .with_css("font-size: 32px; margin: 0;")

  button = Azul::Button.new("Increase counter")
    .with_on_click(
      counter,
      ->on_click(Counter, Azul::CallbackInfo)
    )
    .dom
    .with_css("flex-grow: 1;")

  Azul::Dom.body
    .with_child(label)
    .with_child(button)
end

window = Azul::WindowCreateOptions.new(
  ->layout(Counter, Azul::LayoutCallbackInfo)
)
app = Azul::App.new(Counter.new, Azul::AppConfig.new)
app.run(window)
