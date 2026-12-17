program InfiniteSheet;

{$mode delphi}

uses
  SysUtils, Math, StrUtils, Azul;

const
  RowCount = 1000000;
  RowHeight = 22;
  VisibleRows = 60;
  ColWidth = 92;
  RowHeadWidth = 52;
  Page = 25;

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
    'width:%dpx;min-width:%dpx;height:24px;line-height:24px;' +
    'border-right:1px solid #9aa2ae;background:#d3d8e0;';
  HeadCellCss =
    'width:%dpx;min-width:%dpx;height:24px;line-height:24px;' +
    'padding-left:6px;font-size:11px;font-weight:bold;' +
    'color:#33404f;overflow:hidden;' +
    'border-right:1px solid #9aa2ae;';
  RowCss =
    'display:flex;flex-direction:row;height:%dpx;' +
    'background:%s;';
  RowHeadCss =
    'width:%dpx;min-width:%dpx;height:%dpx;line-height:%dpx;' +
    'text-align:center;font-size:11px;color:#444444;' +
    'background:#eceff4;border-right:1px solid #b6bcc6;' +
    'border-bottom:1px solid #d7dbe2;';
  DataCellCss =
    'width:%dpx;min-width:%dpx;height:%dpx;line-height:%dpx;' +
    'padding-left:6px;padding-right:6px;font-size:12px;' +
    'color:#1f2933;text-align:%s;overflow:hidden;' +
    'border-right:1px solid #d7dbe2;' +
    'border-bottom:1px solid #d7dbe2;';
  PagerCss =
    'padding:2px 10px;margin-right:6px;background:#ffffff;' +
    'color:#33404f;border:1px solid #b6bcc6;font-size:11px;' +
    'cursor:pointer;';
  TitleCss =
    'padding:8px 12px;background:#217346;color:white;' +
    'font-size:13px;font-weight:bold;';
  ViewportCss =
    'flex-grow:1;overflow-y:auto;overflow-x:hidden;' +
    'background:#ffffff;';
  StatusCss =
    'display:flex;flex-direction:row;align-items:center;' +
    'padding:4px 12px;background:#f1f3f6;' +
    'border-top:1px solid #c9ced6;color:#55606e;' +
    'font-size:11px;';
  BodyCss =
    'display:flex;flex-direction:column;height:100%;' +
    'margin:0;padding:0;font-family:sans-serif;' +
    'background:#ffffff;';

type
  TSheetState = class
    TotalRows: Integer;
    FirstRow: Integer;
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

procedure Listen(Node: TDom; Filter: TAzHoverEventFilter;
  Callback: TAzCallbackFunc<TSheetState>);
begin
  Node.WithCallback<TSheetState>(
    AzEventFilterHover(Filter),
    Callback);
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

function SheetRows(Model: TSheetState): TDom;
var
  Index, Stop: Integer;
begin
  Result := TDom.Div_;
  Stop := Min(Model.FirstRow + VisibleRows, Model.TotalRows);
  for Index := Model.FirstRow to Stop - 1 do
    Result.AddChild(SheetRow(Index));
end;

function ScrollBy(Model: TSheetState; Rows: Integer): TAzUpdate;
var
  NewFirst: Integer;
begin
  NewFirst := Max(0, Min(Model.TotalRows - VisibleRows,
    Model.FirstRow + Rows));
  if NewFirst = Model.FirstRow then
    Exit(azDoNothing);
  Model.FirstRow := NewFirst;
  Result := azRefreshDom;
end;

function OnScroll(Model: TSheetState;
  Info: TAzCallbackInfo): TAzUpdate;
var
  Root: TAzDomId;
  Node: TAzNodeId;
  Delta: TAzOptionLogicalPosition;
begin
  Root.inner := 0;
  Node.inner := 0;
  Delta := AzCallbackInfoGetScrollDelta(Info, Root, Node);
  if Delta.Tag = 0 then
    Exit(azDoNothing);
  if Delta.Payload_Some.y > 0 then
    Result := ScrollBy(Model, -Page)
  else
    Result := ScrollBy(Model, Page);
end;

function OnPageDown(Model: TSheetState;
  Info: TAzCallbackInfo): TAzUpdate;
begin
  Result := ScrollBy(Model, Page);
end;

function OnPageUp(Model: TSheetState;
  Info: TAzCallbackInfo): TAzUpdate;
begin
  Result := ScrollBy(Model, -Page);
end;

function PagerButton(const Caption: string;
  Callback: TAzCallbackFunc<TSheetState>): TDom;
begin
  Result := TDom.Div_
    .WithCss(PagerCss)
    .AddChild(TDom.P(Caption));
  Listen(Result, TAzHoverEventFilter_MouseUp, Callback);
end;

function Layout(Model: TSheetState;
  Info: TAzLayoutCallbackInfo): TDom;
var
  Title, Viewport, Status: TDom;
begin
  Title := TDom.Div_
    .WithCss(TitleCss)
    .AddChild(TDom.P(Format('Sheet1  -  %d rows x %d columns',
      [Model.TotalRows, Length(ColLabels)])));

  Viewport := TDom.Div_
    .WithCss(ViewportCss)
    .AddChild(SheetRows(Model));
  Listen(Viewport, TAzHoverEventFilter_Scroll, OnScroll);

  Status := TDom.Div_
    .WithCss(StatusCss)
    .AddChild(PagerButton('Prev', OnPageUp))
    .AddChild(PagerButton('Next', OnPageDown))
    .AddChild(TDom.P(Format('rows %d - %d of %d',
      [Model.FirstRow + 1, Model.FirstRow + VisibleRows,
       Model.TotalRows])));

  Result := TDom.Body
    .WithCss(BodyCss)
    .AddChild(Title)
    .AddChild(ColumnHeader)
    .AddChild(Viewport)
    .AddChild(Status);
end;

var
  Model: TSheetState;
  App: TAzApp<TSheetState>;
begin
  Model := TSheetState.Create;
  Model.TotalRows := RowCount;

  App := TAzApp<TSheetState>.Create(Model, Layout);
  App.Run;

  App.Free;
end.
