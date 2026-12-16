program Async;

{$mode delphi}

uses
  SysUtils, Math, Azul;

const
  ZoomButtonCss =
    'width: 30px; height: 30px; line-height: 30px; ' +
    'text-align: center; background: white; ' +
    'color: #333333; border: 1px solid #b0b0b0; ' +
    'border-radius: 6px; margin-right: 6px; ' +
    'font-size: 18px; cursor: pointer;';
  MapCss = 'width: 100%; height: 100%;';
  HeaderCss =
    'display: flex; flex-direction: row; ' +
    'align-items: center; padding: 10px 14px; ' +
    'background: #2f3b4f; color: white;';
  TitleCss =
    'font-size: 17px; font-weight: bold; margin-right: 14px;';
  SubtitleCss = 'font-size: 12px; color: #c7d0dc;';
  ControlsCss =
    'position: absolute; left: 12px; top: 12px; ' +
    'display: flex; flex-direction: row;';
  FrameCss =
    'flex-grow: 1; margin: 12px; border-radius: 14px; ' +
    'overflow: hidden; border: 1px solid #c3cad4; ' +
    'background: #dfe5ec; position: relative;';
  FooterCss =
    'padding: 6px 14px; background: #f7f9fb; ' +
    'border-top: 1px solid #d3d9e2; color: #55606e; ' +
    'font-size: 11px;';
  BodyCss =
    'display: flex; flex-direction: column; height: 100%; ' +
    'margin: 0; padding: 0; background: #eef1f5; ' +
    'font-family: sans-serif;';

type
  TMapState = class
    Viewport: TAzMapViewport;
    Tiles: THttpClient;
    Workers: TThreadPool;
    constructor Create;
    destructor Destroy; override;
  end;

constructor TMapState.Create;
begin
  inherited Create;
  Viewport := AzMapViewportCreateDefault;
  Viewport.centre_lat_deg := 48.2082;
  Viewport.centre_lon_deg := 16.3738;
  Viewport.zoom := 6.0;
  Viewport.bearing_deg := 0.0;
  Viewport.pitch_deg := 0.0;
  Tiles := THttpClient.Create(THttpClientConfig.Create);
  Workers := TThreadPool.Create(4);
end;

destructor TMapState.Destroy;
begin
  Workers.Free;
  Tiles.Free;
  inherited Destroy;
end;

function Caption(const Text, Css: string): TDom;
begin
  Result := TDom.Span(Text).WithCss(Css);
end;

function ZoomButton(const Glyph, Name: string;
  Callback: TAzCallbackFunc<TMapState>): TDom;
begin
  Result := Caption(Glyph, ZoomButtonCss)
    .WithCallback(
      AzEventFilterHover(TAzHoverEventFilter_MouseUp),
      azul_refany_current,
      azul_register_callback(
        TAzCallbackTypedWrapper<TMapState>.Create(Callback)))
    .WithAccessibilityInfo(
      TAccessibilityInfo.CreateNamed(Name, azPushButton));
end;

function ChangeZoom(Model: TMapState; Delta: Single): TAzUpdate;
begin
  Model.Viewport.zoom :=
    Max(1.0, Min(14.0, Model.Viewport.zoom + Delta));
  Result := azRefreshDom;
end;

function OnZoomIn(Model: TMapState;
  Info: TAzCallbackInfo): TAzUpdate;
begin
  Result := ChangeZoom(Model, 1.0);
end;

function OnZoomOut(Model: TMapState;
  Info: TAzCallbackInfo): TAzUpdate;
begin
  Result := ChangeZoom(Model, -1.0);
end;

function OnMapMount(Model: TMapState; Info: TAzCallbackInfo;
  Setup: TAzMapSetup): TMapSetup;
begin
  Result := TMapSetup.Wrap(Setup)
    .WithHttpClient(Model.Tiles.Clone)
    .WithThreadPool(Model.Workers.Clone)
    .WithMaxInFlight(8);
end;

function Layout(Model: TMapState;
  Info: TAzLayoutCallbackInfo): TDom;
var
  Layer: TMapTileLayer;
  Credit: string;
  MapDom, Header, Controls, Frame, Footer: TDom;
begin
  Layer := TMapTileLayer.CreateDefault;
  Credit := Layer.Attribution;

  MapDom := TMapWidget.Create(Layer)
    .WithTheme(azSystem)
    .WithViewport(Model.Viewport)
    .OnMount<TMapState>(OnMapMount)
    .Dom
    .WithCss(MapCss);

  Header := TDom.Div_
    .WithCss(HeaderCss)
    .AddChild(Caption('Azul Maps', TitleCss))
    .AddChild(Caption(
      Format('vector tiles over HTTPS   -   zoom %.0f',
        [Model.Viewport.zoom]),
      SubtitleCss));

  Controls := TDom.Div_
    .WithCss(ControlsCss)
    .AddChild(ZoomButton('+', 'Zoom in', OnZoomIn))
    .AddChild(ZoomButton('-', 'Zoom out', OnZoomOut));

  Frame := TDom.Div_
    .WithCss(FrameCss)
    .AddChild(MapDom)
    .AddChild(Controls);

  Footer := Caption(Credit, FooterCss);

  Result := TDom.Body
    .WithCss(BodyCss)
    .AddChild(Header)
    .AddChild(Frame)
    .AddChild(Footer);
end;

var
  Model: TMapState;
  App: TAzApp<TMapState>;
begin
  Model := TMapState.Create;

  App := TAzApp<TMapState>.Create(Model, Layout);
  App.Window.Title := 'Azul Maps';
  App.Window.Width := 900;
  App.Window.Height := 620;
  App.Run;

  App.Free;
end.
