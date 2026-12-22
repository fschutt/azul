# the smoke test of the row wasix-make (make -n)
all: ; echo made $(words $(foreach i,1 2 3 4 5 6,a b c d e f g))
