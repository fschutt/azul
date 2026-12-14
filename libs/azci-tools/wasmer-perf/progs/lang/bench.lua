local function fib(n) if n < 2 then return n end return fib(n - 1) + fib(n - 2) end
local a = fib(32)
local s = 0
for i = 0, 9999999 do s = s + (i * i) % 7 end
local d, c = {}, 0
for i = 0, 499999 do d["k" .. i] = i; c = c + 1 end
print(a, s, c)
