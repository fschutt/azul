open Azul

type sheet = { total_rows : int; mutable first_row : int }

let key : sheet RefAny.key = RefAny.key "sheet"

let row_count = 1_000_000
let visible_rows = 60
let page = 25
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

let scroll =
  EventFilter.hover
    (HoverEventFilter.to_int HoverEventFilter.Scroll)

let click =
  EventFilter.hover
    (HoverEventFilter.to_int HoverEventFilter.MouseUp)

let css style dom = Dom.with_css dom style

let children kids dom = List.fold_left Dom.with_child dom kids

let on_event filter s callback dom =
  let data, f = RefAny.bind key s callback in
  Dom.with_callback dom filter data f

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
       "width:%dpx;min-width:%dpx;height:24px;line-height:24px;\
        border-right:1px solid #9aa2ae;background:#d3d8e0;"
       row_head_width row_head_width)

let title_cell label title =
  cell
    (Printf.sprintf "%s   %s" label title)
    (Printf.sprintf
       "width:%dpx;min-width:%dpx;height:24px;line-height:24px;\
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
       "width:%dpx;min-width:%dpx;height:%dpx;line-height:%dpx;\
        text-align:center;font-size:11px;color:#444444;\
        background:#eceff4;border-right:1px solid #b6bcc6;\
        border-bottom:1px solid #d7dbe2;"
       row_head_width row_head_width row_height row_height)

let data_cell row col =
  let align = if col >= 3 then "right" else "left" in
  cell
    (cell_text row col)
    (Printf.sprintf
       "width:%dpx;min-width:%dpx;height:%dpx;line-height:%dpx;\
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

let sheet_rows s =
  let last = min (s.first_row + visible_rows) s.total_rows in
  let rows =
    List.init (last - s.first_row)
      (fun i -> sheet_row (s.first_row + i))
  in
  Dom.create_div () |> children rows

let scroll_by s rows =
  let limit = s.total_rows - visible_rows in
  let next = max 0 (min limit (s.first_row + rows)) in
  if next = s.first_row then Update.DoNothing
  else begin
    s.first_row <- next;
    Update.RefreshDom
  end

let on_scroll s info =
  let delta =
    CallbackInfo.get_scroll_delta info (DomId.create_default ())
      (NodeId.create (Unsigned.Size_t.of_int 0))
  in
  match delta with
  | None -> Update.DoNothing
  | Some position ->
      let up = LogicalPosition.get_y position > 0.0 in
      scroll_by s (if up then -page else page)

let on_page_down s _ = scroll_by s page
let on_page_up s _ = scroll_by s (-page)

let pager_button text s callback =
  Dom.create_div ()
  |> css
       "padding:2px 10px;margin-right:6px;background:#ffffff;\
        color:#33404f;border:1px solid #b6bcc6;\
        font-size:11px;cursor:pointer;"
  |> children [ Dom.p text ]
  |> on_event click s callback

let layout s (_ : LayoutCallbackInfo.t) =
  let title =
    Dom.create_div ()
    |> css
         "padding:8px 12px;background:#217346;color:white;\
          font-size:13px;font-weight:bold;"
    |> children
         [ Dom.p
             (Printf.sprintf "Sheet1  -  %d rows x %d columns"
                s.total_rows (List.length col_labels)) ]
  in
  let viewport =
    Dom.create_div ()
    |> css
         "flex-grow:1;overflow-y:auto;overflow-x:hidden;\
          background:#ffffff;"
    |> on_event scroll s on_scroll
    |> children [ sheet_rows s ]
  in
  let status =
    Dom.create_div ()
    |> css
         "display:flex;flex-direction:row;align-items:center;\
          padding:4px 12px;background:#f1f3f6;\
          border-top:1px solid #c9ced6;color:#55606e;\
          font-size:11px;"
    |> children
         [ pager_button "Prev" s on_page_up;
           pager_button "Next" s on_page_down;
           Dom.p
             (Printf.sprintf "rows %d - %d of %d"
                (s.first_row + 1) (s.first_row + visible_rows)
                s.total_rows) ]
  in
  let header = column_header () in
  Dom.body ~children:[ title; header; viewport; status ]
  |> css
       "display:flex;flex-direction:column;height:100%;\
        margin:0;padding:0;font-family:sans-serif;\
        background:#ffffff;"

let () =
  let sheet = { total_rows = row_count; first_row = 0 } in
  let data = RefAny.upcast key sheet in
  let layout = RefAny.lift key layout in
  let window = WindowCreateOptions.create ~layout () in
  let app_config = AppConfig.create () in
  let app = App.create ~data ~app_config () in
  App.run app window
