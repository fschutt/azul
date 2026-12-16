program OpenGl;

{$mode delphi}

uses
  SysUtils, Math, Azul;

const
  ButtonCss =
    'padding:6px 14px;margin-right:8px;background:#2d3f5e;' +
    'color:white;border:1px solid #4a6a9e;font-size:12px;' +
    'cursor:pointer;';
  TitleCss = 'color:white;font-size:22px;margin-bottom:16px;';
  QuadCss =
    'width:160px;height:160px;background:#39c0ed;' +
    'border-radius:12px;' +
    'box-shadow:0px 0px 24px rgba(0,0,0,0.6);' +
    'transform:rotate(%.0fdeg);';
  StageCss =
    'flex-grow:1;min-height:280px;border-radius:10px;' +
    'background:#222222;display:flex;align-items:center;' +
    'justify-content:center;margin-bottom:16px;';
  ControlsCss =
    'display:flex;flex-direction:row;align-items:center;';
  StatusCss = 'color:#9fb0c4;font-size:12px;';
  BodyCss =
    'display:flex;flex-direction:column;height:100%;' +
    'padding:20px;background:#16213e;font-family:sans-serif;';

type
  TGlState = class
    RotationDeg: Double;
    StepDeg: Double;
  end;

function Button(const Caption: string;
  Callback: TAzCallbackFunc<TGlState>): TDom;
begin
  Result := TDom.Div_
    .WithCss(ButtonCss)
    .AddChild(TDom.P(Caption))
    .WithCallback(
      AzEventFilterHover(TAzHoverEventFilter_MouseUp),
      azul_refany_current,
      azul_register_callback(
        TAzCallbackTypedWrapper<TGlState>.Create(Callback)));
end;

function OnRotate(Model: TGlState;
  Info: TAzCallbackInfo): TAzUpdate;
begin
  Model.RotationDeg := Model.RotationDeg + Model.StepDeg;
  if Model.RotationDeg >= 360.0 then
    Model.RotationDeg := Model.RotationDeg - 360.0;
  Result := azRefreshDom;
end;

function OnFaster(Model: TGlState;
  Info: TAzCallbackInfo): TAzUpdate;
begin
  Model.StepDeg := Min(90.0, Model.StepDeg + 5.0);
  Result := azRefreshDom;
end;

function OnSlower(Model: TGlState;
  Info: TAzCallbackInfo): TAzUpdate;
begin
  Model.StepDeg := Max(5.0, Model.StepDeg - 5.0);
  Result := azRefreshDom;
end;

function Layout(Model: TGlState;
  Info: TAzLayoutCallbackInfo): TDom;
var
  Title, Quad, Stage, Controls: TDom;
begin
  Title := TDom.Div_
    .WithCss(TitleCss)
    .AddChild(TDom.P('OpenGL Integration Demo'));

  Quad := TDom.Div_
    .WithCss(Format(QuadCss, [Model.RotationDeg]));

  Stage := TDom.Div_
    .WithCss(StageCss)
    .AddChild(Quad);

  Controls := TDom.Div_
    .WithCss(ControlsCss)
    .AddChild(Button('Rotate', OnRotate))
    .AddChild(Button('Faster', OnFaster))
    .AddChild(Button('Slower', OnSlower))
    .AddChild(TDom.Div_
      .WithCss(StatusCss)
      .AddChild(TDom.P(Format('%.0f deg   step %.0f deg',
        [Model.RotationDeg, Model.StepDeg]))));

  Result := TDom.Body
    .WithCss(BodyCss)
    .AddChild(Title)
    .AddChild(Stage)
    .AddChild(Controls);
end;

var
  Model: TGlState;
  App: TAzApp<TGlState>;
begin
  Model := TGlState.Create;
  Model.StepDeg := 15.0;

  App := TAzApp<TGlState>.Create(Model, Layout);
  App.Run;

  App.Free;
end.
