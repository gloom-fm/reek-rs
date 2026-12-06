# frozen_string_literal: true

require "minitest/autorun"
require "tmpdir"
require "reek_rs"

$VERBOSE = nil
require "reek"

# Compares ReekRs with the reference Reek on the fixtures, on Reek's own
# source, and with a configuration file.
class TestReekRs < Minitest::Test
  ROOT = File.expand_path("..", __dir__)
  FIXTURES = Dir[File.join(ROOT, "parity/fixtures/**/*.rb")].sort
  REEK_SOURCES = Dir[File.join(Gem.loaded_specs["reek"].full_gem_path, "lib/**/*.rb")].sort
  FULL_CONFIG = File.join(ROOT, "parity/configs/full.reek.yml")

  # The smells as Reek reports them, or the error class and message.
  def outcome(examiner_class, configuration, source, **options)
    examiner = examiner_class.new(source, configuration: configuration, **options)
    [:smells, examiner.smells.map(&:to_hash), examiner.smells_count, examiner.smelly?]
  rescue StandardError => error
    [:error, error.class.name.sub(/\AReekRs::/, "Reek::"), error.message]
  end

  def assert_same_outcome(source, expected_configuration, actual_configuration, **options)
    expected = outcome(::Reek::Examiner, expected_configuration, source, **options)
    actual = outcome(ReekRs::Examiner, actual_configuration, source, **options)
    assert_equal expected, actual, "for #{source}"
  end

  def test_fixtures_match_reek
    FIXTURES.each do |path|
      assert_same_outcome Pathname(path), ::Reek::Configuration::AppConfiguration.default,
                          ReekRs::Configuration::AppConfiguration.default
    end
  end

  def test_reek_sources_match_reek
    REEK_SOURCES.each do |path|
      assert_same_outcome Pathname(path), ::Reek::Configuration::AppConfiguration.default,
                          ReekRs::Configuration::AppConfiguration.default
    end
  end

  def test_configuration_file_matches_reek
    expected = ::Reek::Configuration::AppConfiguration.from_path(Pathname(FULL_CONFIG))
    actual = ReekRs::Configuration::AppConfiguration.from_path(Pathname(FULL_CONFIG))
    (FIXTURES + REEK_SOURCES.first(40)).each do |path|
      assert_same_outcome Pathname(path), expected, actual
    end
  end

  def test_filter_by_smells_matches_reek
    configuration = ::Reek::Configuration::AppConfiguration.default
    REEK_SOURCES.first(20).each do |path|
      assert_same_outcome Pathname(path), configuration, ReekRs::Configuration::AppConfiguration.default,
                          filter_by_smells: %w[UtilityFunction TooManyStatements]
    end
  end

  def test_sources_of_each_kind_match_reek
    path = FIXTURES.find { |fixture| fixture.end_with?("smells/directives.rb") }
    expected = ::Reek::Configuration::AppConfiguration.default
    actual = ReekRs::Configuration::AppConfiguration.default
    assert_same_outcome File.read(path), expected, actual
    reek_file_outcome = File.open(path) { |file| outcome(::Reek::Examiner, expected, file) }
    our_file_outcome = File.open(path) { |file| outcome(ReekRs::Examiner, actual, file) }
    assert_equal reek_file_outcome, our_file_outcome
    # A StringIO is not an IO, so Reek has no origin for it and fails.
    assert_same_outcome StringIO.new(File.read(path)), expected, actual
  end

  def test_unreadable_source_matches_reek
    missing = Pathname(File.join(ROOT, "no_such_file.rb"))
    assert_same_outcome missing, ::Reek::Configuration::AppConfiguration.default,
                        ReekRs::Configuration::AppConfiguration.default
  end

  def test_error_handler_matches_reek
    path = Pathname(FIXTURES.find { |fixture| fixture.end_with?("errors/syntax.rb") })
    handled = Struct.new(:errors) do
      def handle(error)
        errors << error.class.name.sub(/\AReekRs::/, "Reek::")
        true
      end
    end
    expected_handler = handled.new([])
    actual_handler = handled.new([])
    assert_equal [], ::Reek::Examiner.new(path, error_handler: expected_handler).smells
    assert_equal [], ReekRs::Examiner.new(path, error_handler: actual_handler).smells
    assert_equal expected_handler.errors, actual_handler.errors
  end

  def test_smell_warnings_match_reek
    path = Pathname(FIXTURES.find { |fixture| fixture.end_with?("smells/directives.rb") })
    expected = ::Reek::Examiner.new(path).smells
    actual = ReekRs::Examiner.new(path).smells
    assert_equal expected.map(&:yaml_hash), actual.map(&:yaml_hash)
    assert_equal expected.map(&:base_message), actual.map(&:base_message)
    assert_equal expected.map(&:explanatory_link), actual.map(&:explanatory_link)
    assert_equal expected.map(&:parameters), actual.map(&:parameters)
    assert_equal actual, actual.sort
    assert_equal actual.uniq, actual
  end

  # RubyCritic's use: the configuration from the default path, its excluded
  # paths, and Examiner.new(pathname, configuration:).smells.
  def test_rubycritic_usage_matches_reek
    Dir.mktmpdir do |dir|
      File.write(File.join(dir, ".reek.yml"), <<~YAML)
        detectors:
          TooManyStatements:
            max_statements: 2
        exclude_paths:
          - skipped
      YAML
      Dir.mkdir(File.join(dir, "skipped"))
      FileUtils.cp(FIXTURES.find { |fixture| fixture.end_with?("smells/clumps.rb") }, File.join(dir, "skipped/a.rb"))
      FileUtils.cp(FIXTURES.find { |fixture| fixture.end_with?("smells/directives.rb") }, File.join(dir, "b.rb"))
      Dir.chdir(dir) do
        expected = ::Reek::Configuration::AppConfiguration.from_default_path
        actual = ReekRs::Configuration::AppConfiguration.from_default_path
        %w[skipped/a.rb b.rb].each do |path|
          assert_equal expected.path_excluded?(Pathname(path)), actual.path_excluded?(Pathname(path))
          assert_same_outcome Pathname(path), expected, actual
        end
      end
    end
  end

  def test_configuration_errors_match_reek
    Dir.mktmpdir do |dir|
      {
        "bad_detector.yml" => "detectors:\n  NoSuch:\n    enabled: false\n",
        "bad_value.yml" => "detectors:\n  TooManyStatements:\n    max_statements: many\n",
        "bad_yaml.yml" => "detectors: [\n",
        "bad_regexp.yml" => "directories:\n  \"lib\":\n    UncommunicativeMethodName:\n      accept: [\"/[/\"]\n"
      }.each do |name, text|
        path = File.join(dir, name)
        File.write(path, text)
        expected = reek_configuration_outcome { ::Reek::Configuration::AppConfiguration.from_path(Pathname(path)) }
        actual = reek_configuration_outcome { ReekRs::Configuration::AppConfiguration.from_path(Pathname(path)) }
        assert_equal expected.first, actual.first, "for #{name}"
      end
    end
  end

  def reek_configuration_outcome
    yield
    [:ok]
  rescue StandardError => error
    [error.class.name.sub(/\AReekRs::/, "Reek::"), error.message]
  end

  def test_examine_files_matches_examiner
    paths = FIXTURES + REEK_SOURCES.first(30)
    configuration = ReekRs::Configuration::AppConfiguration.default
    results = ReekRs.examine_files(paths, configuration: configuration)
    paths.each do |path|
      expected = outcome(ReekRs::Examiner, configuration, Pathname(path))
      result = results.fetch(path)
      actual =
        if result.is_a?(Exception)
          [:error, result.class.name.sub(/\AReekRs::/, "Reek::"), result.message]
        else
          [:smells, result.map(&:to_hash), result.length, !result.empty?]
        end
      assert_equal expected, actual, "for #{path}"
    end
  end
end
