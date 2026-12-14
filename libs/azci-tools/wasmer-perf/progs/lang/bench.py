def fib(n):
    return n if n < 2 else fib(n - 1) + fib(n - 2)
a = fib(32)
s = 0
i = 0
while i < 10000000:
    s += (i * i) % 7
    i += 1
d = {}
for i in range(500000):
    d[str(i)] = i
print(a, s, len(d))
