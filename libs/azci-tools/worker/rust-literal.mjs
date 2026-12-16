// rust-literal.mjs: reads the value of a `static` or `const` of a Rust source, so that the tables that exist once in libs/azci/src
// (the actions of `azci check`, the baselines of the CPU) can also be written into the script of a page and into an install script.
// The Rust sources are never run and never changed. A value that cannot be read stops with the file, the line and the name.

// The value of a Rust literal: a string, a number, a list (an array, a slice or a tuple), `Name(args)` as { name, args } and
// `Name { field: value }` as { name, fields }.
export class Reader {
  constructor(file, text, at) {
    Object.assign(this, { file, text, at });
  }

  fail(why) {
    const line = this.text.slice(0, this.at).split("\n").length;
    throw new Error(`${this.file}:${line}: ${why}`);
  }

  skip() {
    for (;;) {
      const char = this.text[this.at];
      if (char !== undefined && /\s/.test(char)) {
        this.at += 1;
      } else if (this.text.startsWith("//", this.at)) {
        const end = this.text.indexOf("\n", this.at);
        this.at = end < 0 ? this.text.length : end;
      } else if (this.text.startsWith("/*", this.at)) {
        const end = this.text.indexOf("*/", this.at);
        this.at = end < 0 ? this.text.length : end + 2;
      } else {
        return;
      }
    }
  }

  eat(char) {
    this.skip();
    if (this.text[this.at] !== char) this.fail(`expected ${char}`);
    this.at += 1;
  }

  list(close) {
    const items = [];
    for (;;) {
      this.skip();
      if (this.text[this.at] === close) {
        this.at += 1;
        return items;
      }
      items.push(this.value());
      this.skip();
      if (this.text[this.at] === ",") this.at += 1;
      else if (this.text[this.at] !== close) this.fail(`expected , or ${close}`);
    }
  }

  value() {
    this.skip();
    const char = this.text[this.at];
    if (char === "&") {
      this.at += 1;
      return this.value();
    }
    if (char === '"') return this.string();
    if (char !== undefined && char >= "0" && char <= "9") {
      const digits = /^[0-9][0-9_]*/.exec(this.text.slice(this.at))[0];
      this.at += digits.length;
      return Number(digits.replaceAll("_", ""));
    }
    if (char === "[" || char === "(") {
      this.at += 1;
      return this.list(char === "[" ? "]" : ")");
    }
    const word = /^[A-Za-z_][A-Za-z0-9_:]*/.exec(this.text.slice(this.at))?.[0];
    if (!word) return this.fail(`cannot read the value that starts with ${JSON.stringify(this.text.slice(this.at, this.at + 12))}`);
    this.at += word.length;
    this.skip();
    if (this.text[this.at] === "(") {
      this.at += 1;
      return { name: word, args: this.list(")") };
    }
    if (this.text[this.at] === "{") {
      this.at += 1;
      const fields = {};
      for (;;) {
        this.skip();
        if (this.text[this.at] === "}") {
          this.at += 1;
          return { name: word, fields };
        }
        const field = /^[a-z_][a-z0-9_]*/.exec(this.text.slice(this.at))?.[0] ?? this.fail("expected a field name");
        this.at += field.length;
        this.eat(":");
        fields[field] = this.value();
        this.skip();
        if (this.text[this.at] === ",") this.at += 1;
      }
    }
    return { name: word };
  }

  string() {
    let out = "";
    this.at += 1;
    for (;;) {
      const char = this.text[this.at];
      if (char === undefined) this.fail("a string that does not end");
      this.at += 1;
      if (char === '"') return out;
      if (char !== "\\") {
        out += char;
        continue;
      }
      const next = this.text[this.at];
      this.at += 1;
      const plain = { n: "\n", t: "\t", '"': '"', "\\": "\\", "'": "'" }[next];
      if (plain === undefined) this.fail(`the escape \\${next} is not read`);
      out += plain;
    }
  }
}

// The value of `static NAME: TYPE = VALUE;` (or `const`) in a Rust source. The length in an array type must be the length of
// the list.
export function literal(file, text, name) {
  const head = new RegExp(`^(?:pub )?(?:static|const) ${name}: ([^=]+?)\\s*=\\s*`, "m").exec(text);
  if (!head) throw new Error(`${file}: there is no static ${name}`);
  const value = new Reader(file, text, head.index + head[0].length).value();
  const length = /;\s*(\d+)\]$/.exec(head[1])?.[1];
  if (length !== undefined && value.length !== Number(length)) {
    throw new Error(`${file}: static ${name} says ${length} items and ${value.length} were read`);
  }
  return value;
}

// The strings of a list.
export const strings = (file, name, value) => {
  if (!Array.isArray(value) || !value.every((item) => typeof item === "string")) throw new Error(`${file}: static ${name} is not a list of strings`);
  return value;
};
