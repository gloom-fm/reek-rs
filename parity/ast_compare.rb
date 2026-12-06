# frozen_string_literal: true

# Compares tree oracle records with `reek-rs --dump-ast` records.
#
#   ruby ast_compare.rb ORACLE.jsonl OURS.jsonl
#
# Records must list the same files in the same order. For each file, reports the first node (in depth-first order) that differs,
# with the path of node types leading to it. Differences are grouped by kind
# and node type. Exits 1 when anything differs.

require "json"

def node?(value)
  value.is_a?(Array)
end

# Returns [group, trail, expected, actual] for the first difference, or nil.
def first_difference(expected, actual, trail)
  unless node?(expected) && node?(actual)
    return expected == actual ? nil : ["literal", trail, expected, actual]
  end

  type, children, location, comments = expected
  here = trail + [type]
  return ["type #{type}", here, type, actual[0]] if type != actual[0]
  if children.length != actual[1].length
    return ["arity #{type}", here, expected_summary(expected), expected_summary(actual)]
  end

  children.each_with_index do |child, index|
    difference = first_difference(child, actual[1][index], here)
    return difference if difference
  end
  return ["location #{type}", here, location, actual[2]] if location != actual[2]
  return ["comments #{type}", here, comments, actual[3]] if comments != actual[3]

  nil
end

def expected_summary(node)
  [node[0], node[1].map { |child| node?(child) ? child[0] : child }]
end

differences = Hash.new { |hash, key| hash[key] = [] }
total = 0

# Both files list the same paths in the same order; read them in step so
# large corpora need not fit in memory.
File.open(ARGV.fetch(0)) do |oracle_file|
  File.open(ARGV.fetch(1)) do |ours_file|
    oracle_file.each_line do |oracle_line|
      expected = JSON.parse(oracle_line, max_nesting: false)
      ours_line = ours_file.gets
      actual = ours_line && JSON.parse(ours_line, max_nesting: false)
      path = expected["path"]
      total += 1
      if actual.nil? || actual["path"] != path
        abort "records out of step at #{path}: ours has #{actual&.fetch("path").inspect}"
      end
      if expected["error"] || actual["error"]
        if expected["error"] != actual["error"]
          differences["error"] << [path, [], [expected["error"], expected["cause"]], [actual["error"], actual["cause"]]]
        end
        next
      end
      difference = first_difference(expected["ast"], actual["ast"], [])
      next unless difference

      group, trail, wanted, got = difference
      differences[group] << [path, trail, wanted, got]
    end
  end
end

failing = differences.values.sum(&:size)
differences.sort_by { |_, list| -list.size }.each do |group, list|
  puts "== #{group}: #{list.size}"
  list.first(Integer(ENV.fetch("LIMIT", "3"))).each do |path, trail, wanted, got|
    puts "  #{path}"
    puts "    at #{trail.last(4).join(" > ")}" if trail
    puts "    oracle: #{JSON.generate(wanted)[0, 400]}"
    puts "    ours:   #{JSON.generate(got)[0, 400]}"
  end
end
puts "#{total - failing}/#{total} files match"
exit(failing.zero? ? 0 : 1)
