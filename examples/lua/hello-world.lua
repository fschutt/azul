local azul = require('azul')

local model = { counter = 5 }

local function on_click(data, _info)
  data.counter = data.counter + 1
  return azul.Update.RefreshDom
end

local function layout(data, _info)
  local text = tostring(data.counter)
  local label = azul.Dom.create_p_with_text(text)
    :with_css('font-size: 32px; margin: 0;')

  local button = azul.Button.create('Increase counter')
    :with_on_click(data, on_click)
    :dom()
    :with_css('flex-grow: 1;')

  return azul.Dom.create_body()
    :add_child(label)
    :add_child(button)
end

local window = azul.WindowCreateOptions.create(layout)
local app = azul.App.create(model, azul.AppConfig.create())
app:run(window)
