open Azul

type sheet = { total_rows : int }

let key : sheet RefAny.key = RefAny.key "sheet"

let row_count = 1_000_000
let visible_rows = 48
let col_width = 92
let row_head_width = 52
let row_height = 22

let col_labels =
  [ "A"; "B"; "C"; "D"; "E"; "F"; "G"; "H"; "I"; "J"; "K"; "L" ]

let col_titles =
  [ "Order"; "Product"; "Region"; "Qty"; "Unit"; "Net"; "Tax";
    "Total"; "Q1"; "Q2"; "Q3"; "Q4" ]

let products =
  [ "Widget"; "Gasket"; "Flange"; "Bearing";
    "Bracket"; "Spindle"; "Coupler"; "Sleeve" ]

let regions = [ "North"; "South"; "East"; "West"; "Central" ]

let sheet_width =
  row_head_width + (List.length col_labels * col_width)

let css style dom = Dom.with_css dom style

let children kids dom = List.fold_left Dom.with_child dom kids

let hash2 row col =
  let mixed = (row * 2654435761) lxor (col * 40503) in
  let h = mixed land 0xFFFFFFFF in
  let h = h lxor (h lsr 13) in
  let h = (h * 1274126177) land 0xFFFFFFFF in
  h lxor (h lsr 16)

let cell_text row col =
  let h = hash2 row col in
  let pick items = List.nth items (h mod List.length items) in
  match col with
  | 0 -> Printf.sprintf "SO-%06d" (100000 + row)
  | 1 -> pick products
  | 2 -> pick regions
  | 3 -> string_of_int (h mod 90 + 10)
  | _ -> Printf.sprintf "%d.%02d" (h mod 900 + 10) (h mod 100)

let cell text style =
  Dom.create_div () |> css style |> children [ Dom.p text ]

let head_cell text =
  cell text
    (Printf.sprintf
       "box-sizing:border-box;\
        width:%dpx;min-width:%dpx;height:24px;line-height:24px;\
        border-right:1px solid #9aa2ae;background:#d3d8e0;"
       row_head_width row_head_width)

let title_cell label title =
  cell
    (Printf.sprintf "%s   %s" label title)
    (Printf.sprintf
       "box-sizing:border-box;\
        width:%dpx;min-width:%dpx;height:24px;line-height:24px;\
        padding-left:6px;font-size:11px;font-weight:bold;\
        color:#33404f;overflow:hidden;\
        border-right:1px solid #9aa2ae;"
       col_width col_width)

let column_header () =
  Dom.create_div ()
  |> css
       "display:flex;flex-direction:row;background:#dfe3ea;\
        border-bottom:1px solid #9aa2ae;"
  |> children
       (head_cell ""
        :: List.map2 title_cell col_labels col_titles)

let row_number row =
  cell
    (string_of_int (row + 1))
    (Printf.sprintf
       "box-sizing:border-box;\
        width:%dpx;min-width:%dpx;height:%dpx;line-height:%dpx;\
        text-align:center;font-size:11px;color:#444444;\
        background:#eceff4;border-right:1px solid #b6bcc6;\
        border-bottom:1px solid #d7dbe2;"
       row_head_width row_head_width row_height row_height)

let data_cell row col =
  let align = if col >= 3 then "right" else "left" in
  cell
    (cell_text row col)
    (Printf.sprintf
       "box-sizing:border-box;\
        width:%dpx;min-width:%dpx;height:%dpx;line-height:%dpx;\
        padding-left:6px;padding-right:6px;font-size:12px;\
        color:#1f2933;text-align:%s;overflow:hidden;\
        border-right:1px solid #d7dbe2;\
        border-bottom:1px solid #d7dbe2;"
       col_width col_width row_height row_height align)

let sheet_row row =
  let band = if row mod 2 = 0 then "#ffffff" else "#f6f8fb" in
  let cells =
    List.mapi (fun col _ -> data_cell row col) col_labels
  in
  Dom.create_div ()
  |> css
       (Printf.sprintf
          "display:flex;flex-direction:row;height:%dpx;\
           background:%s;"
          row_height band)
  |> children (row_number row :: cells)

let sheet_rows first count =
  Dom.create_div ()
  |> children (List.init count (fun i -> sheet_row (first + i)))

let rect x y width height =
  LogicalRect.create
    ~origin:(LogicalPosition.create x y)
    ~size:(LogicalSize.create width height)
    ()

let render_rows s info =
  let offset = VirtualViewCallbackInfo.get_scroll_offset info in
  let scroll_y = Float.max 0.0 (LogicalPosition.get_y offset) in
  let first =
    min
      (int_of_float (scroll_y /. float_of_int row_height))
      (s.total_rows - 1)
  in
  let count = min visible_rows (s.total_rows - first) in
  let width = float_of_int sheet_width in
  let height rows = float_of_int (rows * row_height) in
  VirtualViewReturn.with_dom
    (sheet_rows first count)
    (rect 0.0 (height first) width (height count))
    (rect 0.0 0.0 width (height s.total_rows))

let layout s (_ : LayoutCallbackInfo.t) =
  let title =
    cell
      (Printf.sprintf "Sheet1  -  %d rows x %d columns"
         s.total_rows (List.length col_labels))
      "padding:8px 12px;background:#217346;color:white;\
       font-size:13px;font-weight:bold;"
  in
  let viewport =
    let data, render = RefAny.bind key s render_rows in
    Dom.create_virtual_view data render
    |> css
         "display:flex;flex-grow:1;overflow-y:auto;\
          overflow-x:hidden;background:#ffffff;"
  in
  let status =
    cell
      "Ready   -   only the visible band of cells exists in \
       the DOM"
      "padding:4px 12px;background:#f1f3f6;\
       border-top:1px solid #c9ced6;color:#55606e;\
       font-size:11px;"
  in
  let header = column_header () in
  Dom.body ~children:[ title; header; viewport; status ]
  |> css
       "display:flex;flex-direction:column;height:100%;\
        margin:0;padding:0;font-family:sans-serif;\
        background:#ffffff;"

let titled title width height window =
  WindowCreateOptions.update_window_state window (fun state ->
      FullWindowState.set_title state title;
      FullWindowState.update_size state (fun size ->
          let dimensions = LogicalSize.create width height in
          WindowSize.set_dimensions size dimensions))

let () =
  let sheet = { total_rows = row_count } in
  let data = RefAny.upcast key sheet in
  let layout = RefAny.lift key layout in
  let window = WindowCreateOptions.create ~layout () in
  titled "Infinity - 1M row spreadsheet"
    (float_of_int (sheet_width + 18))
    620.0 window;
  let app_config = AppConfig.create () in
  let app = App.create ~data ~app_config () in
  App.run app window
