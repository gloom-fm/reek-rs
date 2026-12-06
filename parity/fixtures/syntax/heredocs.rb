# Heredoc edge cases: interpolation on the first line of a squiggly heredoc,
# backslashes in single-quoted heredocs, and comments after the opener.
first_line = <<~RUBY
  def #{name}(*args, &block)
    target.#{name}(*args, &block)
  end
RUBY

single = <<'TEXT'
a\\b \\\\ \' \n
TEXT

single_dash = <<-'TEXT'
  a\\b
  c\
  d
  TEXT

single_squiggly = <<~'TEXT' # NOTE: comment on the opener
  a\\b
    \\c
  TEXT

same_text = <<~'TEXT' # NOTE: same dedented text, other indentation
    a\\b
      \\c
    TEXT
