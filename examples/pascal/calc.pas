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

  TKey = class;

  TCalculator = class
    Display: string;
    CurrentValue: Double;
    PendingOperation: TKeyKind;
    PendingValue: Double;
    HasPending: Boolean;
    ClearOnNextInput: Boolean;
    Keys: array of TKey;
    constructor Create;
    destructor Destroy; override;
    procedure AddKey(const Caption: string; Kind: TKeyKind;
      const Css: string);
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
    Css: string;
    function Press(Model: TAzRefAny;
      Info: TAzCallbackInfo): TAzUpdate;
  end;

var
  NumberFormat: TFormatSettings;

function Shown(Value: Double): string;
begin
  if (Frac(Value) = 0) and (Abs(Value) < 1e15) then
    Result := IntToStr(Trunc(Value))
  else
    Result := FloatToStr(Value, NumberFormat);
end;

constructor TCalculator.Create;
begin
  inherited Create;
  Clear;
  AddKey('C', kyClear, BtnCss);
  AddKey('+/-', kyInvert, BtnCss);
  AddKey('%', kyPercent, BtnCss);
  AddKey('÷', kyDivide, OpCss);
  AddKey('7', kyDigit, BtnCss);
  AddKey('8', kyDigit, BtnCss);
  AddKey('9', kyDigit, BtnCss);
  AddKey('×', kyMultiply, OpCss);
  AddKey('4', kyDigit, BtnCss);
  AddKey('5', kyDigit, BtnCss);
  AddKey('6', kyDigit, BtnCss);
  AddKey('-', kySubtract, OpCss);
  AddKey('1', kyDigit, BtnCss);
  AddKey('2', kyDigit, BtnCss);
  AddKey('3', kyDigit, BtnCss);
  AddKey('+', kyAdd, OpCss);
  AddKey('0', kyDigit, ZeroCss);
  AddKey('.', kyDigit, BtnCss);
  AddKey('=', kyEquals, OpCss);
end;

destructor TCalculator.Destroy;
var
  Key: TKey;
begin
  for Key in Keys do
    Key.Free;
  inherited Destroy;
end;

procedure TCalculator.AddKey(const Caption: string;
  Kind: TKeyKind; const Css: string);
var
  Key: TKey;
begin
  Key := TKey.Create;
  Key.Calc := Self;
  Key.Kind := Kind;
  Key.Caption := Caption;
  Key.Css := Css;
  SetLength(Keys, Length(Keys) + 1);
  Keys[High(Keys)] := Key;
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
  CurrentValue := StrToFloatDef(Display, 0.0, NumberFormat);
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
          ClearOnNextInput := True;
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
  Display := FloatToStr(CurrentValue, NumberFormat);
end;

function TKey.Press(Model: TAzRefAny;
  Info: TAzCallbackInfo): TAzUpdate;
begin
  case Kind of
    kyDigit: Calc.InputDigit(Caption);
    kyAdd..kyDivide: Calc.SetOperation(Kind);
    kyEquals: Calc.Calculate;
    kyClear: Calc.Clear;
    kyInvert: Calc.InvertSign;
    kyPercent: Calc.Percent;
  end;
  Result := azRefreshDom;
end;

function Button(Key: TKey): TDom;
begin
  Result := TDom.Div_
    .WithCss(Key.Css)
    .AddChild(TDom.P(Key.Caption))
    .WithCallback(
      AzEventFilterHover(TAzHoverEventFilter_MouseUp),
      Key.Press);
end;

function Layout(Model: TCalculator;
  Info: TAzLayoutCallbackInfo): TDom;
var
  Screen, Buttons: TDom;
  Key: TKey;
begin
  Screen := TDom.Div_
    .WithCss(DisplayCss)
    .AddChild(TDom.P(Model.Display));

  Buttons := TDom.Div_.WithCss(ButtonsCss);
  for Key in Model.Keys do
    Buttons.AddChild(Button(Key));

  Result := TDom.Div_
    .WithCss(CalcCss)
    .AddChild(Screen)
    .AddChild(Buttons);
end;

var
  App: TAzApp<TCalculator>;
begin
  NumberFormat := DefaultFormatSettings;
  NumberFormat.DecimalSeparator := '.';
  App := TAzApp<TCalculator>.Create(TCalculator.Create, Layout);
  App.Run;

  App.Free;
end.
