require 'azul'
include Azul

DataModel = Struct.new(:counter)

def on_click(model, _info)
  return Update::DoNothing if model.nil?

  model.counter += 1
  Update::RefreshDom
end

def layout(model, _info)
  return Dom.create_body if model.nil?

  label = Dom.create_p_with_text(model.counter.to_s)
    .with_css('font-size: 32px; margin: 0;')

  button = Button.create('Increase counter')
    .on_click(model, method(:on_click))
    .dom
    .with_css('flex-grow: 1;')

  Dom.create_body
    .with_child(label)
    .with_child(button)
end

model = DataModel.new(5)
data = RefAny.wrap(model)
window = WindowCreateOptions.create_with_layout(method(:layout))
app = App.create(data, AppConfig.create)
app.run(window)
