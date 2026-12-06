# Unary signs separated from numbers, regexp escapes, operator method names
# and embedded back references.
a = x || - 1
b = x || + 1
c = x || - 1.5
d = x || - 3i
e = x || - 2ri
f = x || - 0.0i
g = x || - 1.abs.to_s
h = x || - 1 ** 2
i = x || - 1.abs ** 2
j = [- 1, -
  2]

control = /^\cL[\s\0\C-d\C-z]/
escaped_delimiters = %r{a\}b\/c} + %r!a\!b!

def ~@; end
def !@; end
negated = value.~@

embedded = "#$1 #$& #$` #$~ #@a #@@b #$a"
