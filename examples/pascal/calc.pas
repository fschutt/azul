program Calc;

{$mode delphi}

uses
  SysUtils, Azul;

const
  CalcCss =
    'height:100%;display:flex;flex-direction:column;' +
    'font-family:sans-serif;';
  DisplayCss =
    'background-color:#2d2d2d;color:white;font-size:48px;' +
    'text-align:right;padding:20px;display:flex;' +
    'align-items:center;justify-content:flex-end;' +
    'min-height:80px;';
  ButtonsCss =
    'flex-grow:1;display:grid;' +
    'grid-template-columns:1fr 1fr 1fr 1fr;' +
    'grid-template-rows:1fr 1fr 1fr 1fr 1fr;gap:1px;' +
    'background-color:#666666;';
  BtnCss =
    'background-color:#d1d1d6;color:#1d1d1f;font-size:24px;' +
    'display:flex;align-items:center;justify-content:center;';
  OpCss =
    'background-color:#ff9f0a;color:white;font-size:24px;' +
    'display:flex;align-items:center;justify-content:center;';
  ZeroCss =
    'background-color:#d1d1d6;color:#1d1d1f;font-size:24px;' +
    'display:flex;align-items:center;' +
    'justify-content:flex-start;padding-left:28px;' +
    'grid-column:span 2;';

type
  TKeyKind = (kyDigit, kyAdd, kySubtract, kyMultiply, kyDivide,
    kyEquals, kyClear, kyInvert, kyPercent);

  TCalculator = class
    Display: string;
    CurrentValue: Double;
    PendingOperation: TKeyKind;
    PendingValue: Double;
    HasPending: Boolean;
    ClearOnNextInput: Boolean;
    constructor Create;
    procedure InputDigit(const Digit: string);
    procedure SetOperation(Operation: TKeyKind);
    procedure Calculate;
    procedure Clear;
    procedure InvertSign;
    procedure Percent;
  end;

  TKey = class
    Calc: TCalculator;
    Kind: TKeyKind;
    Caption: string;
  end;

function Shown(Value: Double): string;
begin
  if (Frac(Value) = 0) and (Abs(Value) < 1e15) then
    Result := IntToStr(Trunc(Value))
  else
    Result := FloatToStr(Value);
end;

constructor TCalculator.Create;
begin
  inherited Create;
  Clear;
end;

procedure TCalculator.InputDigit(const Digit: string);
begin
  if ClearOnNextInput then
  begin
    Display := '';
    ClearOnNextInput := False;
  end;
  if (Display = '0') and (Digit <> '.') then
    Display := Digit
  else if (Digit <> '.') or (Pos('.', Display) = 0) then
    Display := Display + Digit;
  CurrentValue := StrToFloatDef(Display, 0.0);
end;

procedure TCalculator.SetOperation(Operation: TKeyKind);
begin
  Calculate;
  PendingOperation := Operation;
  PendingValue := CurrentValue;
  HasPending := True;
  ClearOnNextInput := True;
end;

procedure TCalculator.Calculate;
var
  Value: Double;
begin
  if not HasPending then
    Exit;
  case PendingOperation of
    kyAdd: Value := PendingValue + CurrentValue;
    kySubtract: Value := PendingValue - CurrentValue;
    kyMultiply: Value := PendingValue * CurrentValue;
    kyDivide:
      begin
        if CurrentValue = 0 then
        begin
          Display := 'Error';
          HasPending := False;
          Exit;
        end;
        Value := PendingValue / CurrentValue;
      end;
  else
    Exit;
  end;
  CurrentValue := Value;
  Display := Shown(Value);
  HasPending := False;
  ClearOnNextInput := True;
end;

procedure TCalculator.Clear;
begin
  Display := '0';
  CurrentValue := 0.0;
  HasPending := False;
  ClearOnNextInput := False;
end;

procedure TCalculator.InvertSign;
begin
  CurrentValue := -CurrentValue;
  Display := Shown(CurrentValue);
end;

procedure TCalculator.Percent;
begin
  CurrentValue := CurrentValue / 100.0;
  Display := FloatToStr(CurrentValue);
end;

function OnKey(Key: TKey; Info: TAzCallbackInfo): TAzUpdate;
begin
  case Key.Kind of
    kyDigit: Key.Calc.InputDigit(Key.Caption);
    kyAdd..kyDivide: Key.Calc.SetOperation(Key.Kind);
    kyEquals: Key.Calc.Calculate;
    kyClear: Key.Calc.Clear;
    kyInvert: Key.Calc.InvertSign;
    kyPercent: Key.Calc.Percent;
  end;
  Result := azRefreshDom;
end;

function Button(Calc: TCalculator; const Caption: string;
  Kind: TKeyKind; const Css: string): TDom;
var
  Key: TKey;
begin
  Key := TKey.Create;
  Key.Calc := Calc;
  Key.Kind := Kind;
  Key.Caption := Caption;

  Result := TDom.Div_
    .WithCss(Css)
    .AddChild(TDom.P(Caption))
    .WithCallback(
      AzEventFilterHover(TAzHoverEventFilter_MouseUp),
      azul_refany_create_owned(Key),
      azul_register_callback(
        TAzCallbackTypedWrapper<TKey>.Create(OnKey)));
end;

function Layout(Model: TCalculator;
  Info: TAzLayoutCallbackInfo): TDom;
var
  Screen, Buttons: TDom;
begin
  Screen := TDom.Div_
    .WithCss(DisplayCss)
    .AddChild(TDom.P(Model.Display));

  Buttons := TDom.Div_
    .WithCss(ButtonsCss)
    .AddChild(Button(Model, 'C', kyClear, BtnCss))
    .AddChild(Button(Model, '+/-', kyInvert, BtnCss))
    .AddChild(Button(Model, '%', kyPercent, BtnCss))
    .AddChild(Button(Model, '÷', kyDivide, OpCss))
    .AddChild(Button(Model, '7', kyDigit, BtnCss))
    .AddChild(Button(Model, '8', kyDigit, BtnCss))
    .AddChild(Button(Model, '9', kyDigit, BtnCss))
    .AddChild(Button(Model, '×', kyMultiply, OpCss))
    .AddChild(Button(Model, '4', kyDigit, BtnCss))
    .AddChild(Button(Model, '5', kyDigit, BtnCss))
    .AddChild(Button(Model, '6', kyDigit, BtnCss))
    .AddChild(Button(Model, '-', kySubtract, OpCss))
    .AddChild(Button(Model, '1', kyDigit, BtnCss))
    .AddChild(Button(Model, '2', kyDigit, BtnCss))
    .AddChild(Button(Model, '3', kyDigit, BtnCss))
    .AddChild(Button(Model, '+', kyAdd, OpCss))
    .AddChild(Button(Model, '0', kyDigit, ZeroCss))
    .AddChild(Button(Model, '.', kyDigit, BtnCss))
    .AddChild(Button(Model, '=', kyEquals, OpCss));

  Result := TDom.Div_
    .WithCss(CalcCss)
    .AddChild(Screen)
    .AddChild(Buttons);
end;

var
  App: TAzApp<TCalculator>;
begin
  App := TAzApp<TCalculator>.Create(TCalculator.Create, Layout);
  App.Run;

  App.Free;
end.
