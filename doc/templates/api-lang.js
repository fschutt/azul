/* api-lang.js: the language of the API reference.

   The listing is generated once, in Rust names. The language picker (the shared AzulLangPicker widget) says
   which language the reader wants, and this script rewrites the keyword, the class, the method, the argument
   and the primitive spans of the page in place: `data-raw` holds the Rust name, `data-k` the kind of keyword.
   One file for every API page, so that the browser loads it once. */
(function () {
  var cache = null;
  var appliedLang = 'rust';

  function toCamel(s) {
    if (!s || /^_\d+$/.test(s)) return s;
    var out = s.replace(/_([a-zA-Z0-9])/g, function (_, c) { return c.toUpperCase(); });
    return out.charAt(0).toLowerCase() + out.slice(1);
  }
  function toPascal(s) {
    if (!s || /^_\d+$/.test(s)) return s;
    return s.split('_').filter(Boolean).map(function (p) {
      return p.charAt(0).toUpperCase() + p.slice(1);
    }).join('');
  }
  function toSnake(s) {
    if (!s) return s;
    return s.replace(/([a-z0-9])([A-Z])/g, '$1_$2').toLowerCase();
  }

  var LANG_SPECS = {
    rust: {
      kw: { mod: 'mod', struct: 'struct', enum: 'enum', union: 'union enum', fnptr: 'fnptr', cn: 'constructor', fn: 'fn', arg: 'arg' },
      cls: 'raw', method: 'raw', ctor: 'raw', field: 'raw', arg: 'raw', variant: 'raw', mod: 'raw', arrow: '->', selfMode: 'rust', refMode: 'rust', prim: 'rust'
    },
    c: {
      kw: { mod: 'module', struct: 'typedef struct', enum: 'typedef enum', union: 'typedef union', fnptr: 'typedef fn', cn: 'fn', fn: 'fn', arg: 'arg' },
      cls: 'az', method: 'c_sym', ctor: 'c_sym', field: 'snake', arg: 'snake', variant: 'c_enum', mod: 'snake', arrow: '->', selfMode: 'c', refMode: 'c', prim: 'c'
    },
    cpp03: {
      kw: { mod: 'namespace', struct: 'class', enum: 'enum', union: 'struct', fnptr: 'typedef', cn: 'static', fn: 'method', arg: 'arg' },
      cls: 'pascal', method: 'snake', ctor: 'snake', field: 'snake', arg: 'snake', variant: 'pascal', mod: 'snake', arrow: '->', selfMode: 'this', refMode: 'cpp', prim: 'cpp'
    },
    cpp11: {
      kw: { mod: 'namespace', struct: 'class', enum: 'enum class', union: 'struct', fnptr: 'using', cn: 'static', fn: 'method', arg: 'arg' },
      cls: 'pascal', method: 'snake', ctor: 'snake', field: 'snake', arg: 'snake', variant: 'pascal', mod: 'snake', arrow: '->', selfMode: 'this', refMode: 'cpp', prim: 'cpp'
    },
    python: {
      kw: { mod: 'module', struct: 'class', enum: 'enum', union: 'class', fnptr: 'Callable', cn: '@staticmethod def', fn: 'def', arg: 'param' },
      cls: 'pascal', method: 'snake', ctor: 'snake', field: 'snake', arg: 'snake', variant: 'pascal', mod: 'snake', arrow: '->', selfMode: 'self', refMode: 'strip', prim: 'python'
    },
    csharp: {
      kw: { mod: 'namespace', struct: 'class', enum: 'enum', union: 'abstract record', fnptr: 'delegate', cn: 'public static', fn: 'public', arg: 'arg' },
      cls: 'pascal', method: 'pascal', ctor: 'pascal', field: 'pascal', arg: 'camel', variant: 'pascal', mod: 'pascal', arrow: ':', selfMode: 'this', refMode: 'strip', prim: 'csharp'
    },
    java: {
      kw: { mod: 'package', struct: 'class', enum: 'enum', union: 'sealed class', fnptr: '@FunctionalInterface', cn: 'public static', fn: 'public', arg: 'arg' },
      cls: 'pascal', method: 'camel', ctor: 'camel', field: 'camel', arg: 'camel', variant: 'pascal', mod: 'snake', arrow: ':', selfMode: 'this', refMode: 'strip', prim: 'java'
    },
    kotlin: {
      kw: { mod: 'package', struct: 'class', enum: 'enum class', union: 'sealed class', fnptr: 'typealias', cn: 'fun', fn: 'fun', arg: 'val' },
      cls: 'pascal', method: 'camel', ctor: 'camel', field: 'camel', arg: 'camel', variant: 'pascal', mod: 'snake', arrow: ':', selfMode: 'this', refMode: 'strip', prim: 'kotlin'
    },
    scala: {
      kw: { mod: 'package', struct: 'class', enum: 'enum', union: 'sealed trait', fnptr: 'type', cn: 'def', fn: 'def', arg: 'val' },
      cls: 'pascal', method: 'camel', ctor: 'camel', field: 'camel', arg: 'camel', variant: 'pascal', mod: 'snake', arrow: ':', selfMode: 'this', refMode: 'strip', prim: 'kotlin'
    },
    node: {
      kw: { mod: 'namespace', struct: 'class', enum: 'enum', union: 'type', fnptr: 'type', cn: 'static', fn: 'method', arg: 'param' },
      cls: 'pascal', method: 'camel', ctor: 'camel', field: 'camel', arg: 'camel', variant: 'pascal', mod: 'snake', arrow: ':', selfMode: 'this', refMode: 'strip', prim: 'ts'
    },
    swift: {
      kw: { mod: 'module', struct: 'struct', enum: 'enum', union: 'enum', fnptr: 'typealias', cn: 'static func', fn: 'func', arg: 'param' },
      cls: 'pascal', method: 'camel', ctor: 'camel', field: 'camel', arg: 'camel', variant: 'camel', mod: 'pascal', arrow: '->', selfMode: 'self', refMode: 'strip', prim: 'swift'
    },
    go: {
      kw: { mod: 'package', struct: 'type struct', enum: 'type enum', union: 'type union', fnptr: 'type func', cn: 'func', fn: 'func', arg: 'arg' },
      cls: 'pascal', method: 'pascal', ctor: 'go_ctor', field: 'pascal', arg: 'camel', variant: 'go_enum', mod: 'snake', arrow: ':', selfMode: 'go', refMode: 'go', prim: 'go'
    },
    zig: {
      kw: { mod: 'const ns', struct: 'struct', enum: 'enum', union: 'union(enum)', fnptr: 'fn', cn: 'pub fn', fn: 'pub fn', arg: 'arg' },
      cls: 'pascal', method: 'camel', ctor: 'camel', field: 'snake', arg: 'snake', variant: 'pascal', mod: 'snake', arrow: '->', selfMode: 'self', refMode: 'zig', prim: 'zig'
    },
    d: {
      kw: { mod: 'module', struct: 'class', enum: 'enum', union: 'struct', fnptr: 'alias', cn: 'static', fn: 'method', arg: 'arg' },
      cls: 'pascal', method: 'camel', ctor: 'camel', field: 'camel', arg: 'camel', variant: 'camel', mod: 'snake', arrow: '->', selfMode: 'this', refMode: 'strip', prim: 'c'
    },
    crystal: {
      kw: { mod: 'module', struct: 'class', enum: 'enum', union: 'class', fnptr: 'alias', cn: 'def self.', fn: 'def', arg: 'arg' },
      cls: 'pascal', method: 'snake', ctor: 'snake', field: 'snake', arg: 'snake', variant: 'pascal', mod: 'pascal', arrow: ':', selfMode: 'self', refMode: 'strip', prim: 'crystal'
    },
    ruby: {
      kw: { mod: 'module', struct: 'class', enum: 'module', union: 'class', fnptr: 'Proc', cn: 'def self.', fn: 'def', arg: 'arg' },
      cls: 'pascal', method: 'snake', ctor: 'snake', field: 'snake', arg: 'snake', variant: 'pascal', mod: 'pascal', arrow: '->', selfMode: 'self', refMode: 'strip', prim: 'ruby'
    },
    lua: {
      kw: { mod: 'module', struct: 'class', enum: 'enum', union: 'class', fnptr: 'callback', cn: 'function', fn: 'function', arg: 'arg' },
      cls: 'pascal', method: 'snake', ctor: 'snake', field: 'snake', arg: 'snake', variant: 'pascal', mod: 'snake', arrow: '->', selfMode: 'self', refMode: 'strip', prim: 'ts'
    },
    ocaml: {
      kw: { mod: 'module', struct: 'type', enum: 'type', union: 'type', fnptr: 'type', cn: 'val', fn: 'val', arg: 'arg' },
      cls: 'pascal', method: 'snake', ctor: 'snake', field: 'snake', arg: 'snake', variant: 'pascal', mod: 'pascal', arrow: ':', selfMode: 'self', refMode: 'strip', prim: 'ocaml'
    },
    haskell: {
      kw: { mod: 'module', struct: 'data', enum: 'data', union: 'data', fnptr: 'type', cn: 'val', fn: 'val', arg: 'arg' },
      cls: 'pascal', method: 'camel', ctor: 'camel', field: 'camel', arg: 'camel', variant: 'pascal', mod: 'pascal', arrow: '->', selfMode: 'self', refMode: 'strip', prim: 'haskell'
    },
    pascal: {
      kw: { mod: 'unit', struct: 'class', enum: 'enum', union: 'record', fnptr: 'procedure', cn: 'class function', fn: 'function', arg: 'arg' },
      cls: 'pascal_t', method: 'pascal', ctor: 'pascal', field: 'pascal', arg: 'pascal', variant: 'az_pascal', mod: 'pascal', arrow: ':', selfMode: 'self', refMode: 'strip', prim: 'pascal'
    },
    fortran: {
      kw: { mod: 'module', struct: 'type', enum: 'enum', union: 'type', fnptr: 'abstract interface', cn: 'function', fn: 'function', arg: 'arg' },
      cls: 'fortran_t', method: 'fortran_fn', ctor: 'fortran_fn', field: 'snake', arg: 'snake', variant: 'go_enum', mod: 'snake', arrow: 'result', selfMode: 'self', refMode: 'strip', prim: 'fortran'
    }
  };
  ['cpp14', 'cpp17', 'cpp20', 'cpp23'].forEach(function (v) { LANG_SPECS[v] = LANG_SPECS.cpp11; });

  var PRIM_MAPS = {
    c: { u8:'uint8_t', u16:'uint16_t', u32:'uint32_t', u64:'uint64_t', usize:'size_t', i8:'int8_t', i16:'int16_t', i32:'int32_t', i64:'int64_t', isize:'ptrdiff_t', f32:'float', f64:'double', bool:'bool', c_void:'void', str:'const char*' },
    cpp: { u8:'uint8_t', u16:'uint16_t', u32:'uint32_t', u64:'uint64_t', usize:'std::size_t', i8:'int8_t', i16:'int16_t', i32:'int32_t', i64:'int64_t', isize:'std::ptrdiff_t', f32:'float', f64:'double', bool:'bool', c_void:'void', str:'std::string_view' },
    python: { u8:'int', u16:'int', u32:'int', u64:'int', usize:'int', i8:'int', i16:'int', i32:'int', i64:'int', isize:'int', f32:'float', f64:'float', bool:'bool', c_void:'int', str:'str' },
    csharp: { u8:'byte', u16:'ushort', u32:'uint', u64:'ulong', usize:'nuint', i8:'sbyte', i16:'short', i32:'int', i64:'long', isize:'nint', f32:'float', f64:'double', bool:'bool', c_void:'IntPtr', str:'string' },
    java: { u8:'byte', u16:'short', u32:'int', u64:'long', usize:'long', i8:'byte', i16:'short', i32:'int', i64:'long', isize:'long', f32:'float', f64:'double', bool:'boolean', c_void:'long', str:'String' },
    kotlin: { u8:'UByte', u16:'UShort', u32:'UInt', u64:'ULong', usize:'ULong', i8:'Byte', i16:'Short', i32:'Int', i64:'Long', isize:'Long', f32:'Float', f64:'Double', bool:'Boolean', c_void:'Long', str:'String' },
    ts: { u8:'number', u16:'number', u32:'number', u64:'bigint', usize:'number', i8:'number', i16:'number', i32:'number', i64:'bigint', isize:'number', f32:'number', f64:'number', bool:'boolean', c_void:'number', str:'string' },
    swift: { u8:'UInt8', u16:'UInt16', u32:'UInt32', u64:'UInt64', usize:'UInt', i8:'Int8', i16:'Int16', i32:'Int32', i64:'Int64', isize:'Int', f32:'Float', f64:'Double', bool:'Bool', c_void:'UnsafeMutableRawPointer', str:'String' },
    go: { u8:'uint8', u16:'uint16', u32:'uint32', u64:'uint64', usize:'uintptr', i8:'int8', i16:'int16', i32:'int32', i64:'int64', isize:'int', f32:'float32', f64:'float64', bool:'bool', c_void:'unsafe.Pointer', str:'string' },
    zig: { u8:'u8', u16:'u16', u32:'u32', u64:'u64', usize:'usize', i8:'i8', i16:'i16', i32:'i32', i64:'i64', isize:'isize', f32:'f32', f64:'f64', bool:'bool', c_void:'anyopaque', str:'[]const u8' },
    crystal: { u8:'UInt8', u16:'UInt16', u32:'UInt32', u64:'UInt64', usize:'LibC::SizeT', i8:'Int8', i16:'Int16', i32:'Int32', i64:'Int64', isize:'LibC::SSizeT', f32:'Float32', f64:'Float64', bool:'Bool', c_void:'Pointer(Void)', str:'String' },
    ruby: { u8:'Integer', u16:'Integer', u32:'Integer', u64:'Integer', usize:'Integer', i8:'Integer', i16:'Integer', i32:'Integer', i64:'Integer', isize:'Integer', f32:'Float', f64:'Float', bool:'Boolean', c_void:'Integer', str:'String' },
    ocaml: { u8:'int', u16:'int', u32:'int32', u64:'int64', usize:'nativeint', i8:'int', i16:'int', i32:'int32', i64:'int64', isize:'nativeint', f32:'float', f64:'float', bool:'bool', c_void:'nativeint', str:'string' },
    haskell: { u8:'Word8', u16:'Word16', u32:'Word32', u64:'Word64', usize:'CSize', i8:'Int8', i16:'Int16', i32:'Int32', i64:'Int64', isize:'Int', f32:'Float', f64:'Double', bool:'Bool', c_void:'Ptr ()', str:'String' },
    pascal: { u8:'Byte', u16:'Word', u32:'Cardinal', u64:'UInt64', usize:'NativeUInt', i8:'ShortInt', i16:'SmallInt', i32:'Integer', i64:'Int64', isize:'NativeInt', f32:'Single', f64:'Double', bool:'Boolean', c_void:'Pointer', str:'String' },
    fortran: { u8:'integer(c_int8_t)', u16:'integer(c_int16_t)', u32:'integer(c_int32_t)', u64:'integer(c_int64_t)', usize:'integer(c_size_t)', i8:'integer(c_int8_t)', i16:'integer(c_int16_t)', i32:'integer(c_int32_t)', i64:'integer(c_int64_t)', isize:'integer(c_intptr_t)', f32:'real(c_float)', f64:'real(c_double)', bool:'logical(c_bool)', c_void:'type(c_ptr)', str:'character(len=*)' }
  };

  function formatClass(spec, raw) {
    switch (spec.cls) {
      case 'az': return 'Az' + raw;
      case 'pascal_t': return 'T' + raw;
      case 'fortran_t': return toSnake(raw) + '_t';
      default: return raw;
    }
  }

  function formatIdent(mode, raw, cls) {
    switch (mode) {
      case 'camel': return toCamel(raw);
      case 'pascal': return toPascal(raw);
      case 'snake': return toSnake(raw);
      case 'c_sym': return 'Az' + cls + '_' + toCamel(raw);
      case 'c_enum': return 'Az' + cls + '_' + raw;
      case 'go_ctor': return cls + toPascal(raw);
      case 'go_enum': return cls + '_' + raw;
      case 'az_pascal': return 'az' + toPascal(raw);
      case 'fortran_fn': return toSnake(cls) + '_' + toSnake(raw);
      default: return raw;
    }
  }

  function formatRef(mode, raw) {
    if (mode === 'rust') return raw;
    if (mode === 'strip') return '';
    if (mode === 'c' || mode === 'cpp') {
      if (raw.indexOf('const') !== -1 || raw === '&') return 'const ';
      return '';
    }
    if (mode === 'go') {
      return raw.indexOf('&') !== -1 || raw.indexOf('*') !== -1 ? '*' : '';
    }
    if (mode === 'zig') {
      if (raw === '*const ') return '*const ';
      if (raw === '*mut ') return '*';
      return raw;
    }
    return raw;
  }

  function formatPrimitive(spec, el) {
    if (spec.prim === 'rust') return el.getAttribute('data-raw');
    var p = el.getAttribute('data-p') || '';
    var t = el.getAttribute('data-t') || '';
    var s = el.getAttribute('data-s') || '';
    var map = PRIM_MAPS[spec.prim];
    var mapped = (map && map[t]) ? map[t] : t;
    if (t === 'c_void' && p.indexOf('*') !== -1) {
      if (spec.prim === 'c' || spec.prim === 'cpp') {
        return p.indexOf('const') !== -1 ? 'const void*' : 'void*';
      }
      if (spec.prim === 'csharp') return 'IntPtr';
      if (spec.prim === 'go') return 'unsafe.Pointer';
      if (spec.prim === 'python') return 'int';
      if (spec.prim === 'zig') return p.indexOf('const') !== -1 ? '?*const anyopaque' : '?*anyopaque';
      if (spec.prim === 'pascal') return 'Pointer';
      if (spec.prim === 'fortran') return 'type(c_ptr)';
      if (spec.prim === 'swift') return p.indexOf('const') !== -1 ? 'UnsafeRawPointer' : 'UnsafeMutableRawPointer';
      if (spec.prim === 'java' || spec.prim === 'kotlin') return spec.prim === 'java' ? 'long' : 'Long';
      if (spec.prim === 'ts') return 'number';
    }
    var pre = formatRef(spec.refMode, p);
    var suf = ((spec.prim === 'c' || spec.prim === 'cpp') && p.indexOf('*') !== -1) ? '*' : s;
    return pre + mapped + suf;
  }

  function formatSelf(spec, rawSelf, cls) {
    if (spec.selfMode === 'rust') {
      if (rawSelf === 'value') return 'self';
      if (rawSelf === 'ref') return '&self';
      if (rawSelf === 'refmut') return '&mut self';
      return '';
    }
    if (spec.selfMode === 'this') return 'this';
    if (spec.selfMode === 'self') return 'self';
    if (spec.selfMode === 'c') {
      return rawSelf === 'ref' ? 'const Az' + cls + '* self' : 'Az' + cls + '* self';
    }
    if (spec.selfMode === 'go') return 'self *' + cls;
    return 'self';
  }

  // The names of the listing, of the sidebar and of the module list of the index page follow the
  // language picker. Each is a span with the Rust name in `data-raw`.
  function scoped(cls) {
    return [].slice.call(document.querySelectorAll('#api .' + cls + ', .api-jump .' + cls));
  }

  function buildCache() {
    if (cache) return cache;
    cache = {
      ak: scoped('ak'),
      an: scoped('an'),
      at: scoped('at'),
      am: scoped('am'),
      ap: scoped('ap'),
      ax: scoped('ax'),
      ar: scoped('ar'),
      aself: scoped('aself')
    };
    return cache;
  }

  function applyLanguageSyntax(lang) {
    if (!document.getElementById('api') && !document.querySelector('.api-jump')) return;
    if (lang === appliedLang && lang === 'rust' && !cache) return;
    var spec = LANG_SPECS[lang] || LANG_SPECS.rust;
    appliedLang = LANG_SPECS[lang] ? lang : 'rust';
    var c = buildCache();
    var i, el;
    for (i = 0; i < c.ak.length; i++) {
      el = c.ak[i];
      el.textContent = spec.kw[el.getAttribute('data-k')] || el.getAttribute('data-k');
    }
    for (i = 0; i < c.at.length; i++) {
      el = c.at[i];
      // Python has no class for an option, a vec or a result: it names the value (`list[Dom]`).
      var py = lang === 'python' ? el.getAttribute('data-py') : null;
      el.textContent = py || formatClass(spec, el.getAttribute('data-raw'));
    }
    var natives = document.querySelectorAll('#api li.py-native');
    for (i = 0; i < natives.length; i++) {
      natives[i].style.display = lang === 'python' ? 'none' : '';
    }
    for (i = 0; i < c.am.length; i++) {
      el = c.am[i];
      var kind = el.getAttribute('data-kind');
      el.textContent = formatIdent(kind === 'cn' ? spec.ctor : spec.method, el.getAttribute('data-raw'), el.getAttribute('data-cls'));
    }
    for (i = 0; i < c.an.length; i++) {
      el = c.an[i];
      var ikind = el.getAttribute('data-kind');
      el.textContent = formatIdent(spec[ikind] || 'raw', el.getAttribute('data-raw'), el.getAttribute('data-cls') || '');
    }
    for (i = 0; i < c.ap.length; i++) {
      c.ap[i].textContent = formatPrimitive(spec, c.ap[i]);
    }
    for (i = 0; i < c.ax.length; i++) {
      el = c.ax[i];
      el.textContent = formatRef(spec.refMode, el.getAttribute('data-raw'));
    }
    for (i = 0; i < c.ar.length; i++) {
      c.ar[i].textContent = spec.arrow;
    }
    for (i = 0; i < c.aself.length; i++) {
      el = c.aself[i];
      el.textContent = formatSelf(spec, el.getAttribute('data-self'), el.getAttribute('data-cls'));
    }
  }

  if (window.AzulLangPicker) {
    window.AzulLangPicker.onChange(function (lang) {
      applyLanguageSyntax(lang);
    });
  }
})();
