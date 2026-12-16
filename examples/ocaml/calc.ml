open Azul

type operation = Add | Subtract | Multiply | Divide

type calculator = {
  mutable display : string;
  mutable current_value : float;
  mutable pending : (operation * float) option;
  mutable clear_on_next_input : bool;
}

let key : calculator RefAny.key = RefAny.key "calculator"

let calc_style =
  "height:100%;display:flex;flex-direction:column;\
   font-family:sans-serif;"

let display_style =
  "background-color:#2d2d2d;color:white;font-size:48px;\
   text-align:right;padding:20px;display:flex;\
   align-items:center;justify-content:flex-end;min-height:80px;"

let buttons_style =
  "flex-grow:1;display:grid;\
   grid-template-columns:1fr 1fr 1fr 1fr;\
   grid-template-rows:1fr 1fr 1fr 1fr 1fr;gap:1px;\
   background-color:#666666;"

let button_style =
  "background-color:#d1d1d6;color:#1d1d1f;font-size:24px;\
   display:flex;align-items:center;justify-content:center;"

let operator_style =
  "background-color:#ff9f0a;color:white;font-size:24px;\
   display:flex;align-items:center;justify-content:center;"

let zero_style =
  "background-color:#d1d1d6;color:#1d1d1f;font-size:24px;\
   display:flex;align-items:center;justify-content:flex-start;\
   padding-left:28px;grid-column:span 2;"

let click =
  EventFilter.hover
    (HoverEventFilter.to_int HoverEventFilter.MouseUp)

let integer_text x = string_of_int (int_of_float x)

let float_text x =
  let text digits = Printf.sprintf "%.*g" digits x in
  let exact digits = float_of_string (text digits) = x in
  let digits =
    Option.value ~default:17
      (List.find_opt exact [ 15; 16; 17 ])
  in
  let shortest = text digits in
  let marked c = c = '.' || c = 'e' || c = 'n' in
  if Stdlib.String.exists marked shortest then shortest
  else shortest ^ ".0"

let number_text x =
  if Float.is_integer x && Float.abs x < 1e15 then
    integer_text x
  else float_text x

let has_dot text = Stdlib.String.contains text '.'

let input_digit digit calc =
  if calc.clear_on_next_input then begin
    calc.display <- "";
    calc.clear_on_next_input <- false
  end;
  if calc.display = "0" && digit <> "." then
    calc.display <- digit
  else if not (digit = "." && has_dot calc.display) then
    calc.display <- calc.display ^ digit;
  calc.current_value <-
    Option.value ~default:0.0 (float_of_string_opt calc.display)

let apply op left right =
  match op with
  | Add -> left +. right
  | Subtract -> left -. right
  | Multiply -> left *. right
  | Divide -> left /. right

let calculate calc =
  match calc.pending with
  | None -> ()
  | Some (Divide, _) when calc.current_value = 0.0 ->
      calc.display <- "Error";
      calc.pending <- None;
      calc.clear_on_next_input <- true
  | Some (op, left) ->
      let result = apply op left calc.current_value in
      calc.current_value <- result;
      calc.display <- number_text result;
      calc.pending <- None;
      calc.clear_on_next_input <- true

let set_operation op calc =
  calculate calc;
  calc.pending <- Some (op, calc.current_value);
  calc.clear_on_next_input <- true

let clear calc =
  calc.display <- "0";
  calc.current_value <- 0.0;
  calc.pending <- None;
  calc.clear_on_next_input <- false

let invert_sign calc =
  calc.current_value <- -.calc.current_value;
  calc.display <-
    (if Float.is_integer calc.current_value then
       integer_text calc.current_value
     else float_text calc.current_value)

let percent calc =
  calc.current_value <- calc.current_value /. 100.0;
  calc.display <- number_text calc.current_value

let press action (calc : calculator) (_ : CallbackInfo.t) =
  action calc;
  Update.RefreshDom

let css style dom = Dom.with_css dom style

let children kids dom = List.fold_left Dom.with_child dom kids

let button calc (label, action, style) =
  let data, f = RefAny.bind key calc (press action) in
  let dom =
    Dom.create_div () |> css style |> children [ Dom.p label ]
  in
  Dom.with_callback dom click data f

let keys =
  [ ("C", clear, button_style);
    ("+/-", invert_sign, button_style);
    ("%", percent, button_style);
    ("÷", set_operation Divide, operator_style);
    ("7", input_digit "7", button_style);
    ("8", input_digit "8", button_style);
    ("9", input_digit "9", button_style);
    ("×", set_operation Multiply, operator_style);
    ("4", input_digit "4", button_style);
    ("5", input_digit "5", button_style);
    ("6", input_digit "6", button_style);
    ("-", set_operation Subtract, operator_style);
    ("1", input_digit "1", button_style);
    ("2", input_digit "2", button_style);
    ("3", input_digit "3", button_style);
    ("+", set_operation Add, operator_style);
    ("0", input_digit "0", zero_style);
    (".", input_digit ".", button_style);
    ("=", calculate, operator_style) ]

let layout calc (_ : LayoutCallbackInfo.t) =
  let screen =
    Dom.create_div ()
    |> css display_style
    |> children [ Dom.p calc.display ]
  in
  let pad =
    Dom.create_div ()
    |> css buttons_style
    |> children (List.map (button calc) keys)
  in
  Dom.create_div ()
  |> css calc_style
  |> children [ screen; pad ]

let () =
  let calc =
    { display = "0";
      current_value = 0.0;
      pending = None;
      clear_on_next_input = false }
  in
  let data = RefAny.upcast key calc in
  let layout = RefAny.lift key layout in
  let window = WindowCreateOptions.create ~layout () in
  let app_config = AppConfig.create () in
  let app = App.create ~data ~app_config () in
  App.run app window
