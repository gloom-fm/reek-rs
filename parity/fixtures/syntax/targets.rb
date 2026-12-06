# Nested assignment targets and rescue clauses without a then keyword.
_, ((a, (b, c)), (d, e)) = x
((f, g)), h = x
(((i, j))), k = x
each { |((l, m)), n| }

def nested(((o, p)), q); end

begin
  work
rescue EOFError
  ;
end

begin
  work
rescue EOFError ;
end
