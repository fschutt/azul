---
slug: hello-world/pascal
title: Hello World [Pascal]
language: en
canonical_slug: hello-world/pascal
audience: external
maturity: mature
guide_order: 24
topic_only: false
prerequisites: [hello-world]
tracked_files:
  - api.json
  - examples/pascal/hello-world.pas
last_generated_rev: 2660b0c45c9ea401ad6777a203f468755167e62e
generated_at: 2026-09-16T00:00:00Z
default-search-keys:
  - App
  - AppConfig
  - Dom
  - Button
  - RefAny
  - WindowCreateOptions
  - Update
---

# Hello World [Pascal]

## Introduction

To use `libazul` from Free Pascal (3.2.0+), you need the native prebuilt library and the generated
`Azul` bindings (`azul.pas`). The bindings wrap the C API in classes: you write a model class,
plain functions as callbacks, and pass ordinary Pascal strings. For older compilers, see the 
[Supported Compilers](#supported-compilers) section.

## Installation

You need the Free Pascal Compiler (`brew install fpc` / `apt install fp-compiler`), 
the `azul.pas` unit and the native library from the release page.

macOS:

```sh
# macOS
curl -O https://azul.rs/ui/release/$VERSION/libazul.dylib
# Linux
curl -O https://azul.rs/ui/release/$VERSION/libazul.so
# Windows
curl -O https://azul.rs/ui/release/$VERSION/azul.dll

curl -LO https://github.com/fschutt/azul/releases/download/$VERSION/azul.pas
curl -O https://azul.rs/ui/release/$VERSION/hello-world.pas
fpc -Fl. hello-world.pas        # macOS, Windows
fpc -Aas -Fl. hello-world.pas   # Linux (see below)
DYLD_LIBRARY_PATH=. ./hello-world # LD_LIBRARY_PATH=. on Linux, hello-world.exe on Windows
```


The bindings link the library by name, so `-Fl.` (the library search path) 
is the only flag you need, except on Linux. You will find the precompiled `.so` and `.dylib` 
files for various different architectures on the release page, download and 
rename it to link properly.

### Why Linux needs `-Aas`

fpc 3.2 gives every routine and every piece of data of a unit a section of its own in the object
file, and `azul.pas` has about 112,000 of them, more than the 65,279 that the ELF writer built into
fpc can number. It writes an object file whose header does not describe it, GNU `ld` prints
`azul.o has a corrupt string table index - ignoring`, drops the whole unit, and the link fails with
`undefined reference` to symbols the unit defines (`VMT_$AZUL_$$_TDOM`, `INIT$_$AZUL`), while
compiling the unit reports nothing. `-Aas` has fpc write the object file with GNU `as`, which has no
such limit; it needs `as` (package `binutils`, which fpc needs for linking anyway) and adds a few
seconds. A directive in the unit cannot do the same: `{$SMARTLINK OFF}` changes nothing. On macOS the
object file is Mach-O, which has no such limit, and no flag is needed. In a Lazarus project on Linux,
put `-Aas` under Project Options, Compiler Options, Other, Custom options.

### Building from source

Only needed if you want to track `master` or patch the library locally:

```sh
# git clone https://github.com/fschutt/azul
# cd myfolder/azul
# generate the bindings from api.json (required)
cargo run -p azul-doc --release -- codegen all
# build the actual DLL with the now-generated .rs C-API bindings
cargo build -p azul-dll --release --features build-dll
```

Notice the required `--features build-dll`. The DLL lands in
`target/release/libazul.{so,dylib}` (or `azul.dll`), the unit in 
`target/codegen/azul.pas`. Copy both next to your program.

## Simple "Counter" Example

```pascal
program HelloWorld;

{$mode delphi}

uses
  SysUtils, Azul;

type
  TMyModel = class
    Counter: Integer;
  end;

function OnIncrease(Model: TMyModel; Info: TAzCallbackInfo): TAzUpdate;
begin
  Model.Counter := Model.Counter + 1;
  Result := azRefreshDom;
end;

function Layout(Model: TMyModel; Info: TAzLayoutCallbackInfo): TDom;
var
  LabelDom: TDom;
  Btn: TButton;
begin
  LabelDom := TDom.P(IntToStr(Model.Counter))
    .WithCss('font-size: 32px; margin: 0;');

  Btn := TButton.Create('Increase counter')
    .SetButtonType(azPrimary)
    .OnClick<TMyModel>(OnIncrease);

  Result := TDom.Body.AddChild(LabelDom).AddChild(Btn.Dom);
end;

var
  Model: TMyModel;
  App: TAzApp<TMyModel>;
begin
  Model := TMyModel.Create;
  Model.Counter := 5;

  App := TAzApp<TMyModel>.Create(Model, Layout);
  App.Window.Title := 'Hello World';
  App.Window.Width := 400;
  App.Window.Height := 300;
  App.Run;

  App.Free;
end.
```

`TAzApp<TMyModel>` takes ownership of your model: `App.Free` frees the app and then the
model, so do not free the model yourself. Callbacks are plain functions that receive your 
model and the callback info. 

The bindings automatically downcast the `RefAny` model to the type expected by the callbacks 
first argument and logs an error (returning `DoNothing`) if the downcast fails. An exception 
raised inside a callback is caught and logged the same way, so that the app keeps running, 
even if a callback fails.

## Missing values and errors in callbacks

Pascal has no optional type that every compiler the unit supports shares 
(FPC 3.2's `TNullable` is missing from 3.0), so an Option keeps its variant 
record: build one with `AzOptionString_none` / `AzOptionString_some(..)`, and 
read one with `AzTryGetSome(Option, Value)`, which answers whether there is a 
value and copies it into `Value`. `AzTryGetOk` / `AzTryGetErr` do the same for 
the two sides of a Result. The copy is a view: the record still owns the value, 
so delete the record, not the copy. An exception raised inside a callback is 
caught and logged, and the callback does nothing.

A folder picker. Before, reading the answer meant comparing the tag with bare 
numbers:

```pascal
Picked := AzFileOpenResult_downcast(AzRefAny_clone(@Result_));
if (Picked.Tag = 1) and (Picked.Payload_Some.path.Tag = 1) then
  Model.Folder := azul_string_to(Picked.Payload_Some.path.Payload_Some.inner);
```

Now:

```pascal
function OnPickFolder(Model: TMyModel; Info: TAzCallbackInfo; Result_: TAzRefAny): TAzUpdate;
var
  Picked: TAzOptionFileOpenResult;
  Opened: TAzFileOpenResult;
  Path: TAzFilePath;
begin
  Result := azDoNothing;
  { The result is lent to the callback: downcast a clone of it. }
  Picked := AzFileOpenResult_downcast(AzRefAny_clone(@Result_));
  if AzTryGetSome(Picked, Opened) and AzTryGetSome(Opened.path, Path) then
  begin
    Model.Folder := azul_string_to(Path.inner);
    Result := azRefreshDom;
  end;
  AzOptionFileOpenResult_delete(@Picked);
end;

function OnChooseFolder(Model: TMyModel; Info: TAzCallbackInfo): TAzUpdate;
begin
  AzFileDialog_openDirectory(azul_string_from('Choose a folder'), AzOptionString_none,
    azul_refany_create(Model),
    azul_register_resumecallback(TAzResumeCallbackTypedWrapper<TMyModel>.Create(OnPickFolder)));
  Result := azDoNothing;
end;
```

## Supported Compilers

The example uses `{$mode delphi}`. In `{$mode objfpc}{$H+}`, generics
need `specialize` and function arguments need `@`:

```pascal
type
  TMyApp = specialize TAzApp<TMyModel>;

  Btn := TButton.Create('Increase counter')
    .SetButtonType(azPrimary)
    .specialize OnClick<TMyModel>(@OnIncrease);

  App := TMyApp.Create(Model, @Layout);
```

The `azul.pas` bindings are written for Free Pascal and does not compile with Embarcadero Delphi. 
It masks floating-point exceptions when it loads, because the library relies on IEEE-754 NaN and
infinity values. If you enable FPU exceptions in your own code, mask them again before
calling into Azul.

FPC 3.0.x has no generic methods. Pass a typed callback object instead of `OnClick<TMyModel>`:

```pascal
    .OnClick(TAzButtonOnClickCallbackTypedWrapper<TMyModel>.Create(OnIncrease));
```

FPC 3.3.1 adds anonymous functions, so you *can* use inline callbacks, 
however this is not recommended, because the general goal in Azul 
is to separate the callback code from the UI code as much as possible
without any implicit captured variables.

```pascal
    .OnClick<TMyModel>(
      function(Model: TMyModel; Info: TAzCallbackInfo): TAzUpdate
      begin
        Model.Counter := Model.Counter + 1;
        Result := azRefreshDom;
      end);
```

## Build and run

From the directory containing `azul.pas`, `hello-world.pas` and the native library:

```sh
# macOS
fpc -Fl. hello-world.pas
DYLD_LIBRARY_PATH=. ./hello-world
# Linux
fpc -Aas -Fl. hello-world.pas
LD_LIBRARY_PATH=. ./hello-world
# Windows
fpc -Fl. hello-world.pas
hello-world.exe
```

You should see the window pictured on the [hello-world landing page](../hello-world.md).
Click the button: the counter should increment, the layout callback then re-runs, and the new value renders.

1. `App.Run` opens a native window and runs `Layout` once with your model.
2. The returned DOM is styled, laid out, and rendered.
3. The framework then continuously queries whether anything matches the event filter set up
   in the DOM. On receiving a click event, the framework borrows your data model mutably, runs the
   click callback, observes the `RefreshDom` return, and re-invokes the layout callback.
4. The framework determines the diff between the previous frame's DOM and the current one,
   and only re-updates and re-paints the counter, not the entire window.

Congratulations! Once you've got the hello-world example running, you've already mastered 80%
of the framework. As you might have guessed, more complex UI and styling are only composing
more Dom objects together and working with the various event filters.

You can now start reading about the [architecture patterns](../architecture.md) or
explore what [methods the `Dom` has to offer](../dom.md).

See you in the next tutorial!
