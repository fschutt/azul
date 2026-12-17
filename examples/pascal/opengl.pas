program OpenGl;

{$mode delphi}

uses
  SysUtils, Classes, Math, ctypes, Azul;

const
  BodyCss =
    'background: linear-gradient(blue, black); ' +
    'padding: 10px;';
  ImageCss =
    'flex-grow: 1; border-radius: 50px; ' +
    'box-sizing: border-box; ' +
    'box-shadow: 0px 0px 10px black;';
  ButtonCss = 'margin-top: 50px; margin-left: 50px;';

type
  TGlState = class
    RotationDeg: Single;
    FillPending: TTessellatedSvgNode;
    StrokePending: TTessellatedSvgNode;
    FillBuffer: TTessellatedGPUSvgNode;
    StrokeBuffer: TTessellatedGPUSvgNode;
  end;

function Paint(const Hex: string): TAzColorU;
begin
  Result := AzColorUFromStr(azul_string_from(Hex));
end;

function NullImage(Size: TAzPhysicalSizeU32): TImageRef;
var
  Empty: TAzU8VecRef;
  Spare: Byte;
begin
  Spare := 0;
  Empty.ptr_ := @Spare;
  Empty.len_ := 0;
  Result := TImageRef.CreateNullImage(
    Size.width, Size.height, azR8, Empty);
end;

function Centered: TAzStyleTransform;
var
  Shift: TAzStyleTransformTranslate2D;
begin
  Shift.x := AzPixelValuePercent(50.0);
  Shift.y := AzPixelValuePercent(50.0);
  Result := AzStyleTransformTranslate(Shift);
end;

function Rotation(Degrees: Single): TAzStyleTransform;
begin
  Result := AzStyleTransformRotate(AzAngleValueDeg(Degrees));
end;

function FillTransforms(Degrees: Single): TAzStyleTransformVec;
var
  Items: array[0..1] of TAzStyleTransform;
begin
  Items[0] := Centered;
  Items[1] := Rotation(Degrees);
  Result := AzStyleTransformVecCopyFromPtr(
    @Items[0], Length(Items));
end;

function StrokeTransforms(
  Degrees: Single): TAzStyleTransformVec;
var
  Item: TAzStyleTransform;
begin
  Item := Rotation(Degrees);
  Result := AzStyleTransformVecCopyFromPtr(@Item, 1);
end;

function Scene(Model: TGlState; Context: TAzGlContextPtr;
  Size: TAzPhysicalSizeU32): TImageRef;
var
  Texture: TAzTexture;
begin
  Texture := AzTextureAllocateRgba8(
    Context, Size, Paint('#ffffffef'));
  AzTextureClear(Texture);
  Model.FillBuffer.Draw(@Texture, Size, Paint('#cc00cc'),
    FillTransforms(Model.RotationDeg));
  Model.StrokeBuffer.Draw(@Texture, Size, Paint('#158DE3'),
    StrokeTransforms(Model.RotationDeg));
  AzTextureApplyFxaa(Texture);
  Result := TImageRef.CreateGlTexture(Texture);
end;

function RenderTexture(Model: TGlState;
  Info: TAzRenderImageCallbackInfo): TImageRef;
var
  Size: TAzPhysicalSizeU32;
  Context: TAzGlContextPtr;
begin
  Size := AzHidpiAdjustedBoundsGetPhysicalSize(
    AzRenderImageCallbackInfoGetBounds(Info));
  if (Model.FillBuffer = nil) or (Model.StrokeBuffer = nil) then
    Exit(NullImage(Size));
  if not AzTryGetSome(
      AzRenderImageCallbackInfoGetGlContext(Info), Context) then
    Exit(NullImage(Size));
  Result := Scene(Model, Context, Size);
end;

function Animate(Model: TGlState): TAzTimerCallbackReturn;
begin
  Model.RotationDeg := Model.RotationDeg + 1.0;
  Result := AzTimerCallbackReturnContinueAndRefreshDom;
end;

procedure StartTimer(var Info: TAzCallbackInfo);
var
  Ticker: TTimer;
begin
  Ticker := TTimer.Create(azul_refany_current,
    azul_register_timercallback(
      TAzTimerCallbackTypedWrapper<TGlState>.Create(Animate)),
    AzCallbackInfoGetSystemTimeFn(Info));
  AzCallbackInfoAddTimer(Info, AzTimerIdUnique, Ticker.Release);
  Ticker.Free;
end;

function Upload(const Info: TAzCallbackInfo;
  var Pending: TTessellatedSvgNode): TTessellatedGPUSvgNode;
var
  Context: TAzGlContextPtr;
begin
  Result := nil;
  if Pending = nil then
    Exit;
  if not AzTryGetSome(
      AzCallbackInfoGetGlContext(Info), Context) then
    Exit;
  Result := TTessellatedGPUSvgNode.Create(
    Pending.Release, Context);
  FreeAndNil(Pending);
end;

function StartupWindow(Model: TGlState;
  Info: TAzCallbackInfo): TAzUpdate;
begin
  Model.FillBuffer := Upload(Info, Model.FillPending);
  Model.StrokeBuffer := Upload(Info, Model.StrokePending);
  if (Model.FillBuffer <> nil) and
      (Model.StrokeBuffer <> nil) then
    StartTimer(Info);
  Result := azDoNothing;
end;

function Layout(Model: TGlState;
  Info: TAzLayoutCallbackInfo): TDom;
var
  Render: TAzRenderImageCallback;
  Button, Image: TDom;
begin
  Render := azul_register_renderimagecallback(
    TAzRenderImageCallbackTypedWrapper<TGlState>.Create(
      RenderTexture));

  Button := TButton.Create('Button drawn on top of OpenGL!')
    .Dom
    .WithCss(ButtonCss);

  Image := TDom.Image(TImageRef.CreateCallback(
      AzRenderImageCallbackToCore(Render), azul_refany_current))
    .WithCss(ImageCss)
    .AddChild(Button);

  Result := TDom.Body
    .WithCss(BodyCss)
    .AddChild(Image);
end;

function ReadDataset: TJson;
var
  Lines: TStringList;
  Parsed: TAzResultJsonJsonParseError;
  Doc: TAzJson;
begin
  Lines := TStringList.Create;
  try
    Lines.LoadFromFile(ConcatPaths([
      ExtractFilePath(ParamStr(0)),
      '..', 'assets', 'testdata.json']));
    Parsed := TJson.Parse(Lines.Text);
  finally
    Lines.Free;
  end;
  if not AzTryGetOk(Parsed, Doc) then
    raise EAzulError.Create('testdata.json is not valid JSON');
  Result := TJson.Wrap(Doc);
end;

function Child(Parent: TJson; Index: csize_t): TJson;
var
  Found: TAzJson;
begin
  if not AzTryGetSome(Parent.GetIndex(Index), Found) then
    raise EAzulError.Create('JSON array is too short');
  Result := TJson.Wrap(Found);
end;

function Member(Parent: TJson; const Key: string): TJson;
var
  Found: TAzJson;
begin
  if not AzTryGetSome(Parent.GetKey(Key), Found) then
    raise EAzulError.Create('JSON key ' + Key + ' is missing');
  Result := TJson.Wrap(Found);
end;

function Coordinate(Pair: TJson; Index: csize_t): Single;
var
  Item: TJson;
  Value: cdouble;
begin
  Item := Child(Pair, Index);
  try
    if not AzTryGetSome(Item.AsFloat, Value) then
      raise EAzulError.Create('JSON number expected');
    Result := Value;
  finally
    Item.Free;
  end;
end;

function Project(X, Y: Single): TAzSvgPoint;
begin
  Result.x := ((X - 13.804483) * 50000.0 + 700.0) * 2.0;
  Result.y := ((Y - 51.05274) * 50000.0 + 700.0) * 2.0;
end;

function ProjectedPoint(Ring: TJson;
  Index: csize_t): TAzSvgPoint;
var
  Pair: TJson;
begin
  Pair := Child(Ring, Index);
  try
    Result := Project(Coordinate(Pair, 0), Coordinate(Pair, 1));
  finally
    Pair.Free;
  end;
end;

function RingPath(Ring: TJson): TAzSvgPath;
var
  Lines: array of TAzSvgPathElement;
  Line: TAzSvgLine;
  Index: Integer;
begin
  SetLength(Lines, Max(Integer(Ring.Len) - 1, 0));
  if Length(Lines) > 0 then
    Line.end_ := ProjectedPoint(Ring, 0);
  for Index := 0 to High(Lines) do
  begin
    Line.start := Line.end_;
    Line.end_ := ProjectedPoint(Ring, Index + 1);
    Lines[Index] := AzSvgPathElementLine(Line);
  end;
  Result := AzSvgPathCreate(
    AzSvgPathElementVecCopyFromPtr(@Lines[0], Length(Lines)));
end;

function ShapeOf(Rings: TJson): TSvgMultiPolygon;
var
  Paths: array of TAzSvgPath;
  Ring: TJson;
  Index: Integer;
begin
  SetLength(Paths, Rings.Len);
  for Index := 0 to High(Paths) do
  begin
    Ring := Child(Rings, Index);
    try
      Paths[Index] := RingPath(Ring);
    finally
      Ring.Free;
    end;
  end;
  Result := TSvgMultiPolygon.Create(
    AzSvgPathVecCopyFromPtr(@Paths[0], Length(Paths)));
end;

function MultiPolygon(Entry: TJson): TSvgMultiPolygon;
var
  Coordinates, Rings: TJson;
begin
  Coordinates := Member(Entry, 'coordinates');
  try
    Rings := Child(Coordinates, 0);
    try
      Result := ShapeOf(Rings);
    finally
      Rings.Free;
    end;
  finally
    Coordinates.Free;
  end;
end;

function Unwrapped(
  Node: TTessellatedSvgNode): TAzTessellatedSvgNode;
begin
  Result := Node.Release;
  Node.Free;
end;

function Joined(const Nodes: array of TAzTessellatedSvgNode):
  TTessellatedSvgNode;
var
  Parts: TAzTessellatedSvgNodeVecRef;
begin
  Parts.ptr_ := @Nodes[0];
  Parts.len_ := Length(Nodes);
  Result := TTessellatedSvgNode.CreateFromNodes(Parts);
end;

function LoadState: TGlState;
var
  Doc, Entry: TJson;
  Shape: TSvgMultiPolygon;
  Fills, Strokes: array of TAzTessellatedSvgNode;
  FillStyle: TAzSvgFillStyle;
  StrokeStyle: TAzSvgStrokeStyle;
  Index: Integer;
begin
  Doc := ReadDataset;
  SetLength(Fills, Doc.Len);
  SetLength(Strokes, Doc.Len);
  FillStyle := AzSvgFillStyleCreateDefault;
  StrokeStyle := AzSvgStrokeStyleCreateDefault;
  StrokeStyle.line_width := 4.0;
  for Index := 0 to High(Fills) do
  begin
    Entry := Child(Doc, Index);
    try
      Shape := MultiPolygon(Entry);
    finally
      Entry.Free;
    end;
    Fills[Index] := Unwrapped(Shape.TessellateFill(FillStyle));
    Strokes[Index] := Unwrapped(
      Shape.TessellateStroke(StrokeStyle));
    Shape.Free;
  end;
  Doc.Free;

  Result := TGlState.Create;
  Result.FillPending := Joined(Fills);
  Result.StrokePending := Joined(Strokes);
end;

var
  App: TAzApp<TGlState>;
begin
  App := TAzApp<TGlState>.Create(LoadState, Layout);
  App.Window.Frame := azMaximized;
  App.Window.Raw^.create_callback := AzOptionCallbackSome(
    azul_register_callback(
      TAzCallbackTypedWrapper<TGlState>.Create(StartupWindow)));
  App.Run;

  App.Free;
end.
