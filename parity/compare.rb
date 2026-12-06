# frozen_string_literal: true

# Compares smell oracle records with `reek-rs --smells` records, file by file.
#
#   ruby compare.rb ORACLE.jsonl OURS.jsonl
#
# Prints the files that match, then each kind of difference (an error on one
# side only, a different error, smells only the oracle or only we report)
# with a count and the first examples. Set LIMIT for more examples.

require "json"

limit = Integer(ENV.fetch("LIMIT", "5"))
total = 0
matching = 0
differences = Hash.new { |hash, key| hash[key] = [] }

File.open(ARGV[0]) do |oracle|
  File.open(ARGV[1]) do |ours|
    oracle.each_line.zip(ours.each_line) do |expected_line, actual_line|
      expected = JSON.parse(expected_line, max_nesting: false)
      actual = JSON.parse(actual_line, max_nesting: false)
      raise "files out of step: #{expected['path']} vs #{actual['path']}" unless expected["path"] == actual["path"]

      total += 1
      path = expected["path"]
      if expected["error"] || actual["error"]
        if expected["error"] == actual["error"] && expected["message"] == actual["message"]
          matching += 1
        else
          key = "error: oracle #{expected['error'].inspect}, ours #{actual['error'].inspect}"
          differences[key] << "#{path}\n      oracle: #{expected['message']}\n      ours:   #{actual['message']} #{actual['cause']}"
        end
        next
      end

      expected_smells = expected["smells"].map { |smell| JSON.generate(smell) }
      actual_smells = actual["smells"].map { |smell| JSON.generate(smell) }
      if expected_smells == actual_smells
        matching += 1
        next
      end

      missing = expected_smells.dup
      extra = []
      actual_smells.each do |smell|
        index = missing.index(smell)
        index ? missing.delete_at(index) : extra << smell
      end
      missing.each { |smell| differences["only oracle: #{JSON.parse(smell)['smell_type']}"] << "#{path}\n      #{smell}" }
      extra.each { |smell| differences["only ours: #{JSON.parse(smell)['smell_type']}"] << "#{path}\n      #{smell}" }
      differences["order"] << path if missing.empty? && extra.empty?
    end
  end
end

puts "#{matching}/#{total} files match"
differences.sort_by { |_key, examples| -examples.size }.each do |key, examples|
  puts "\n#{key}: #{examples.size}"
  examples.first(limit).each { |example| puts "    #{example}" }
end
