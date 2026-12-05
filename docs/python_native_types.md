# Native Python types for Option, Vec, Slice and Result

The Python binding used to generate a wrapper class for every `Option*`, `*Vec`, `*VecSlice` and `Result*` type of the API.
These classes are now plain Python values. This note says what the values are and where the semantics changed.

## Why

- The four kinds are 25 percent of the classes and about 22 percent of the generated methods.
- The Python extension compiles all of them. That costs build time and memory, and it makes the `.so` larger.
- The wrappers were also a worse API. A caller had to learn `OptionString.None()`, `RibbonTabVec.from_item(x)` and `.is_some()` to say what Python already says with `None`, `[x]` and `is not None`.

## The mapping

| C ABI type | Python value |
|---|---|
| `Option<T>` | `None` or the value of `T` |
| `Option<RefAny>` | `None` or any Python object |
| `Vec<T>` | a `list` of `T` |
| `Vec<u8>` (`U8Vec`) | `bytes` out, any bytes-like object or iterable of ints in |
| `Vec<String>` (`StringVec`) | a `list` of `str` |
| `Slice<T>` (`FooVecSlice`) | a `list` of `T` |
| `Result<T, E>` | the value of `T`, or a raised `<E>Exception` |
| `Result<(), E>` | `None`, or a raised `<E>Exception` |
| `String` | `str` (unchanged) |

Both directions follow the same table. A `Result` only goes out: no API function takes one.

## Option

- `None` is `None`. Any other value is `Some`.
- A parameter takes `None` or the value. A return value and a field give `None` or the value.
- An option of an option cannot be told apart from an option, so the API has none. A generator test keeps it so.

## Vec and Slice

- Reading gives a new `list`. Each element is a copy, so the list shares nothing with the object it came from.
- Writing takes any iterable of the element type. A `str` is rejected, because it is an iterable of strings.
- `U8Vec` reads as `bytes`. It writes from `bytes`, `bytearray`, `memoryview` or an iterable of ints.
- An element of the wrong type raises `TypeError`. The message names the index of the element.
- An integer that does not fit raises `OverflowError`. A float where an int is expected raises `TypeError`.
- A Python float is rounded to the nearest `f32` where one is asked for. A float out of its range becomes infinity, as in IEEE 754.
- A slice argument is lent to the callee for the length of the call. Nothing of it survives the call.
- A slice return value is copied into a `list` before the owner of the memory can go away.

## Result

- `Ok(v)` returns `v`. `Ok(())` returns `None`.
- `Err(e)` raises. The exception class is named after the error type: `UrlParseError` raises `UrlParseErrorException`.
- Every such class derives from `azul.AzulError`, which derives from `Exception`.
- The exception carries the error value as `.error`. Its message is the text of that value.
- An error of type `String` raises `AzulError` itself. Its `.error` is the `str`.
- No callback of the API returns a `Result`. A callback cannot say `Err`, so the binding would report it and keep the default.
- A `Result` field raises when it is read and holds an `Err`. It has no setter.

## Strings

- `str` stays `str`. Bytes that are not valid UTF-8 raise `UnicodeDecodeError`. They are not replaced.
- A `str` that cannot be encoded, such as one with a lone surrogate, raises `UnicodeEncodeError`.

## Where identity and mutation change

- A getter that returns a `Vec` gives a copy. Changing the list does not change the object.
- Change the list, then assign it back: `dom.children = items`.
- The same holds for the elements of the list. Each one is a copy.
- Passing a list copies its elements too. Changing your objects afterwards does not reach the callee.
- The write-back of nested struct fields stays as it is. `opts.window_state.title = "x"` still reaches `opts`. A list gets no such link.

## What is no longer reachable

Fourteen accessors of the API are not generated. None of them did more than return or take an opaque object before.

- The setter of a `Result` field: `HttpGetResult.result` and six more. A `Result` goes out only.
- The accessors of an option of a bare callback: `WindowCreateOptions.create_callback`, `AppConfig.global_hotkeys_callback`
  and `NodeData.get_merge_callback`. Python passes a callable to the method that registers it.
- The accessors of an option of a raw pointer: `LinuxWindowOptions.x11_visual`.

## How it is generated

- No pyclass is generated for the four kinds. Their classes, methods and registrations are gone.
- `FromPyObject` and `IntoPyObject` are implemented on the C ABI types themselves.
- The implementations are one macro line per type. The macros and their helper functions are hand-written in `dll/src/python_native.rs`.
- A slice is not implemented as a value. An argument is a `Lent` sequence that the method keeps alive for the call.
  A return value is copied into a list inside the method, before its owner can go away.
- A type that cannot cross is not implemented. That is a payload with no Python value, such as a raw pointer.
  A method that names such a type is not generated.
- The exception classes are created when the module loads and stored in the module. No static state holds them.

## What breaks for callers

- `OptionString.None()`, `.is_some()`, `.unwrap()` and their kin are gone. Use `None` and `is not None`.
- `FooVec.create()`, `.from_item(x)`, `.push(x)` and `.len()` are gone. Use a list.
- `FooVecSlice` and `OptionFoo` can no longer be imported from `azul`.
- A failing call raised `ValueError` before. It now raises a subclass of `AzulError`.
