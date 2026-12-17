program InfiniteSheet;

{$mode delphi}

uses
  SysUtils, Math, StrUtils, Azul;

const
  RowCount = 1000000;
  RowHeight = 22;
  VisibleRows = 48;
  ColWidth = 92;
  RowHeadWidth = 52;
  SheetWidth = RowHeadWidth + 12 * ColWidth;

  ColLabels: array[0..11] of string = (
    'A', 'B', 'C', 'D', 'E', 'F',
    'G', 'H', 'I', 'J', 'K', 'L');
  ColTitles: array[0..11] of string = (
    'Order', 'Product', 'Region', 'Qty', 'Unit', 'Net',
    'Tax', 'Total', 'Q1', 'Q2', 'Q3', 'Q4');
  Products: array[0..7] of string = (
    'Widget', 'Gasket', 'Flange', 'Bearing',
    'Bracket', 'Spindle', 'Coupler', 'Sleeve');
  Regions: array[0..4] of string = (
    'North', 'South', 'East', 'West', 'Central');

  HeaderCss =
    'display:flex;flex-direction:row;background:#dfe3ea;' +
    'border-bottom:1px solid #9aa2ae;';
  CornerCss =
    'box-sizing:border-box;' +
    'width:%dpx;min-width:%dpx;height:24px;line-height:24px;' +
    'border-right:1px solid #9aa2ae;background:#d3d8e0;';
  HeadCellCss =
    'box-sizing:border-box;' +
    'width:%dpx;min-width:%dpx;height:24px;line-height:24px;' +
    'padding-left:6px;font-size:11px;font-weight:bold;' +
    'color:#33404f;overflow:hidden;' +
    'border-right:1px solid #9aa2ae;';
  RowCss =
    'display:flex;flex-direction:row;height:%dpx;' +
    'background:%s;';
  RowHeadCss =
    'box-sizing:border-box;' +
    'width:%dpx;min-width:%dpx;height:%dpx;line-height:%dpx;' +
    'text-align:center;font-size:11px;color:#444444;' +
    'background:#eceff4;border-right:1px solid #b6bcc6;' +
    'border-bottom:1px solid #d7dbe2;';
  DataCellCss =
    'box-sizing:border-box;' +
    'width:%dpx;min-width:%dpx;height:%dpx;line-height:%dpx;' +
    'padding-left:6px;padding-right:6px;font-size:12px;' +
    'color:#1f2933;text-align:%s;overflow:hidden;' +
    'border-right:1px solid #d7dbe2;' +
    'border-bottom:1px solid #d7dbe2;';
  TitleCss =
    'padding:8px 12px;background:#217346;color:white;' +
    'font-size:13px;font-weight:bold;';
  ViewportCss =
    'display:flex;flex-grow:1;overflow-y:auto;' +
    'overflow-x:hidden;background:#ffffff;';
  StatusCss =
    'padding:4px 12px;background:#f1f3f6;' +
    'border-top:1px solid #c9ced6;color:#55606e;' +
    'font-size:11px;';
  StatusText =
    'Ready   -   only the visible band of cells ' +
    'exists in the DOM';
  BodyCss =
    'display:flex;flex-direction:column;height:100%;' +
    'margin:0;padding:0;font-family:sans-serif;' +
    'background:#ffffff;';

type
  TSheetState = class
    TotalRows: Integer;
  end;

function Hash(Row, Col: Integer): Int64;
begin
  Result := ((Row * Int64(2654435761)) xor (Col * Int64(40503)))
    and $FFFFFFFF;
  Result := Result xor (Result shr 13);
  Result := (Result * 1274126177) and $FFFFFFFF;
  Result := Result xor (Result shr 16);
end;

function CellText(Row, Col: Integer): string;
var
  H: Int64;
begin
  H := Hash(Row, Col);
  case Col of
    0: Result := Format('SO-%.6d', [100000 + Row]);
    1: Result := Products[H mod Length(Products)];
    2: Result := Regions[H mod Length(Regions)];
    3: Result := IntToStr(H mod 90 + 10);
  else
    Result := Format('%d.%.2d', [H mod 900 + 10, H mod 100]);
  end;
end;

function Cell(const Text, Css: string): TDom;
begin
  Result := TDom.Div_
    .WithCss(Css)
    .AddChild(TDom.P(Text));
end;

function ColumnHeader: TDom;
var
  Col: Integer;
begin
  Result := TDom.Div_
    .WithCss(HeaderCss)
    .AddChild(Cell('',
      Format(CornerCss, [RowHeadWidth, RowHeadWidth])));
  for Col := 0 to High(ColLabels) do
    Result.AddChild(Cell(
      Format('%s   %s', [ColLabels[Col], ColTitles[Col]]),
      Format(HeadCellCss, [ColWidth, ColWidth])));
end;

function SheetRow(Index: Integer): TDom;
var
  Col: Integer;
begin
  Result := TDom.Div_
    .WithCss(Format(RowCss, [RowHeight,
      IfThen(Index mod 2 = 0, '#ffffff', '#f6f8fb')]))
    .AddChild(Cell(IntToStr(Index + 1), Format(RowHeadCss,
      [RowHeadWidth, RowHeadWidth, RowHeight, RowHeight])));
  for Col := 0 to High(ColLabels) do
    Result.AddChild(Cell(CellText(Index, Col),
      Format(DataCellCss, [ColWidth, ColWidth, RowHeight,
        RowHeight, IfThen(Col >= 3, 'right', 'left')])));
end;

function LogicalArea(X, Y, Width,
  Height: Single): TAzLogicalRect;
begin
  Result := AzLogicalRectCreate(
    AzLogicalPositionCreate(X, Y),
    AzLogicalSizeCreate(Width, Height));
end;

function RenderRows(Model: TSheetState;
  Info: TAzVirtualViewCallbackInfo): TVirtualViewReturn;
var
  ScrollY: Single;
  First, Count, Index: Integer;
  Rows: TDom;
begin
  ScrollY := Info.scroll_offset.y;
  if ScrollY < 0 then
    ScrollY := 0;
  First := Min(Trunc(ScrollY / RowHeight), Model.TotalRows - 1);
  Count := Min(VisibleRows, Model.TotalRows - First);
  Rows := TDom.Div_;
  for Index := First to First + Count - 1 do
    Rows.AddChild(SheetRow(Index));
  Result := TVirtualViewReturn.CreateWithDom(Rows,
    LogicalArea(0, First * RowHeight, SheetWidth,
      Count * RowHeight),
    LogicalArea(0, 0, SheetWidth, Model.TotalRows * RowHeight));
end;

function SheetView: TDom;
begin
  Result := TDom.VirtualView(azul_refany_current,
    azul_register_virtualviewcallback(
      TAzVirtualViewCallbackTypedWrapper<TSheetState>
        .Create(RenderRows)))
    .WithCss(ViewportCss);
end;

function Layout(Model: TSheetState;
  Info: TAzLayoutCallbackInfo): TDom;
var
  Title: TDom;
begin
  Title := Cell(Format('Sheet1  -  %d rows x %d columns',
    [Model.TotalRows, Length(ColLabels)]), TitleCss);

  Result := TDom.Body
    .WithCss(BodyCss)
    .AddChild(Title)
    .AddChild(ColumnHeader)
    .AddChild(SheetView)
    .AddChild(Cell(StatusText, StatusCss));
end;

var
  Model: TSheetState;
  App: TAzApp<TSheetState>;
begin
  Model := TSheetState.Create;
  Model.TotalRows := RowCount;

  App := TAzApp<TSheetState>.Create(Model, Layout);
  App.Window.Title := 'Infinity - 1M row spreadsheet';
  App.Window.Width := SheetWidth + 18;
  App.Window.Height := 620;
  App.Run;

  App.Free;
end.
