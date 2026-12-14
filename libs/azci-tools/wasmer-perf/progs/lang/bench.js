function fib(n) { return n < 2 ? n : fib(n - 1) + fib(n - 2); }
var a = fib(32);
var s = 0;
for (var i = 0; i < 10000000; i++) { s += (i * i) % 7; }
var d = {};
for (var i = 0; i < 500000; i++) { d["k" + i] = i; }
console.log(a + " " + s + " " + Object.keys(d).length);
