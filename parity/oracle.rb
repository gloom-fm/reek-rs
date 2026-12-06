# frozen_string_literal: true

# Smell oracle: runs Reek 6.5.0 on files as RubyCritic does
# (`Reek::Examiner.new(pathname, configuration:
# AppConfiguration.from_default_path).smells`) and writes one JSON record per
# file, in the format `reek-rs --smells` writes.
#
#   [REEK_CONFIG=.reek.yml] bundle exec ruby oracle.rb FILE...
#
# Record: {"path": ..., "error": null, "smells": [SMELL, ...]}
#       | {"path": ..., "error": "Reek::Errors::...", "message": ...}
# SMELL:  {"smell_type", "context", "lines", "message", "source", "parameters"}

$VERBOSE = nil
require "json"
require "pathname"
require "reek"

# REEK_CONFIG names a configuration file to use instead (`from_path`).
configuration =
  if ENV["REEK_CONFIG"]
    Reek::Configuration::AppConfiguration.from_path(Pathname.new(ENV["REEK_CONFIG"]))
  else
    Reek::Configuration::AppConfiguration.from_default_path
  end

ARGV.each do |path|
  record =
    begin
      smells = Reek::Examiner.new(Pathname.new(path), configuration: configuration).smells
      {
        "path" => path,
        "error" => nil,
        "smells" => smells.map do |smell|
          {
            "smell_type" => smell.smell_type,
            "context" => smell.context,
            "lines" => smell.lines,
            "message" => smell.message,
            "source" => smell.source,
            "parameters" => smell.parameters.transform_keys(&:to_s)
          }
        end
      }
    rescue StandardError => e
      { "path" => path, "error" => e.class.name, "message" => e.message }
    end
  puts JSON.generate(record, max_nesting: false)
end
