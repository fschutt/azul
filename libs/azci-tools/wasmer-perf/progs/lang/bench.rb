def fib(n)
  n < 2 ? n : fib(n - 1) + fib(n - 2)
end
a = fib(32)
s = 0
i = 0
while i < 10_000_000
  s += (i * i) % 7
  i += 1
end
d = {}
500_000.times { |k| d["k" + k.to_s] = k }
puts "#{a} #{s} #{d.size}"
