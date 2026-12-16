program Xhtml;

{$mode delphi}

uses
  SysUtils, Classes, Azul;

const
  HeadingCss =
    'font-size:20px;font-weight:bold;color:#a61b1b;' +
    'margin-bottom:8px;';
  DetailCss = 'font-size:13px;color:#5f2120;';
  ErrorCss =
    'display:flex;flex-direction:column;padding:24px;' +
    'background:#fdf2f2;';

function ErrorDom(const Reason: string): TDom;
var
  Heading, Detail: TDom;
begin
  Heading := TDom.Div_
    .WithCss(HeadingCss)
    .AddChild(TDom.P('XHTML load failed'));

  Detail := TDom.Div_
    .WithCss(DetailCss)
    .AddChild(TDom.P(Reason));

  Result := TDom.Body
    .WithCss(ErrorCss)
    .AddChild(Heading)
    .AddChild(Detail);
end;

function ReadDocument: string;
var
  Lines: TStringList;
begin
  Lines := TStringList.Create;
  try
    Lines.LoadFromFile(ConcatPaths([
      ExtractFilePath(ParamStr(0)),
      '..', 'assets', 'spreadsheet.xhtml']));
    Result := Lines.Text;
  finally
    Lines.Free;
  end;
end;

function Describe(const Failure: TAzXmlError): string;
var
  Text: TAzString;
begin
  Text := AzXmlErrorToDbgString(Failure);
  Result := azul_string_to(Text);
  AzStringDelete(Text);
end;

function Layout(Model: TObject;
  Info: TAzLayoutCallbackInfo): TDom;
var
  Source: string;
  Parsed: TAzResultXmlXmlError;
  Doc: TAzXml;
  Failure: TAzXmlError;
begin
  try
    Source := ReadDocument;
  except
    on Error: EFOpenError do
      Exit(ErrorDom(Error.Message));
  end;

  Parsed := TXml.FromStr(Source);
  if AzTryGetOk(Parsed, Doc) then
    Exit(TDom.FromParsedXml(Doc));

  AzTryGetErr(Parsed, Failure);
  Result := ErrorDom(Describe(Failure));
  AzResultXmlXmlErrorDelete(Parsed);
end;

var
  App: TAzApp<TObject>;
begin
  App := TAzApp<TObject>.Create(TObject.Create, Layout);
  App.Run;

  App.Free;
end.
