# frozen_string_literal: true

require "pathname"
require_relative "reek_rs/version"

# Precompiled gems ship one library per Ruby minor version.
begin
  require_relative "reek_rs/#{RUBY_VERSION[/\d+\.\d+/]}/reek_rs"
rescue LoadError
  require_relative "reek_rs/reek_rs"
end

# Reek 6.5.0's code smells, computed in Rust from Prism's syntax tree.
#
# ReekRs has the parts of Reek's public API that tools such as RubyCritic
# use: Examiner, SmellWarning, Configuration::AppConfiguration and the
# Errors classes, under ReekRs instead of Reek.
module ReekRs
  # Reek::Errors.
  module Errors
    # Reek::Errors::BaseError.
    class BaseError < ::RuntimeError
      def long_message
        message
      end
    end

    # The `long_message` of the errors that wrap another exception: the
    # message, an explanation, and the wrapped exception (the `cause`).
    module WrappingError
      def long_message
        format(self.class::LONG_TEMPLATE,
               message: message,
               exception: cause.inspect,
               original: Array(cause&.backtrace).join("\n\t"))
      end
    end

    # Reek::Errors::SyntaxError.
    class SyntaxError < BaseError
      include WrappingError

      TEMPLATE = "Source '%<source>s' cannot be processed by Reek due to a syntax error in the source file."

      LONG_TEMPLATE = <<-MESSAGE
        !!!
        %<message>s

        This is a problem that is outside of Reek's scope and should be fixed by you, the
        user, in order for Reek being able to continue.

        Things you can try:
        - Check the syntax of the problematic file
        - If the file is not in fact a Ruby file, exclude it in your .reek.yml file

        Exception message:

        %<exception>s

        Original backtrace:

        %<original>s

        !!!
      MESSAGE
    end

    # Reek::Errors::EncodingError.
    class EncodingError < BaseError
      include WrappingError

      TEMPLATE = "Source '%<source>s' cannot be processed by Reek due to an encoding error in the source file."

      LONG_TEMPLATE = <<-MESSAGE
        !!!
        %<message>s

        This is a problem that is outside of Reek's scope and should be fixed by you, the
        user, in order for Reek being able to continue.
        Check out this article for an idea on how to get started:
        https://www.justinweiss.com/articles/3-steps-to-fix-encoding-problems-in-ruby/

        Exception message:

        %<exception>s

        Original backtrace:

        %<original>s

        !!!
      MESSAGE
    end

    # Reek::Errors::IncomprehensibleSourceError.
    class IncomprehensibleSourceError < BaseError
      include WrappingError

      TEMPLATE = "Source %<source>s cannot be processed by Reek."

      LONG_TEMPLATE = <<-MESSAGE
        !!!
        %<message>s

        This is most likely a Reek bug.

        It would be great if you could report this back to the Reek team by opening a
        corresponding issue at https://github.com/troessner/reek/issues.

        Please make sure to include the source in question, the Reek version,
        and this entire error message, including the original exception below.

        Exception message:

        %<exception>s

        Original exception:

        %<original>s

        !!!
      MESSAGE
    end

    class ConfigFileError < BaseError; end
    class BadDetectorInCommentError < BaseError; end
    class BadDetectorConfigurationKeyInCommentError < BaseError; end
    class GarbageDetectorConfigurationInCommentError < BaseError; end
    class LegacyCommentSeparatorError < BaseError; end

    # The error class for a class name the native extension reports.
    def self.class_for(name)
      case name
      when /\AReek::Errors::(\w+)\z/ then const_get(Regexp.last_match(1))
      when "RegexpError" then ::RegexpError
      else IncomprehensibleSourceError
      end
    end

    # Raises the error the native extension reports. `cause` is the message
    # of the exception Reek would have wrapped, when there is one.
    def self.raise_native(name, message, cause = nil)
      raise class_for(name), message unless cause

      begin
        raise RuntimeError, cause
      rescue RuntimeError
        raise class_for(name), message
      end
    end
  end

  # Reek::DocumentationLink.
  module DocumentationLink
    HELP_LINK_TEMPLATE = "https://github.com/troessner/reek/blob/v%<version>s/docs/%<item>s.md"

    module_function

    def build(subject)
      Kernel.format(HELP_LINK_TEMPLATE, version: REEK_COMPAT, item: name_to_param(subject))
    end

    def name_to_param(name)
      name.split(/([A-Z][a-z][a-z]*)/).map(&:strip).reject(&:empty?).join("-")
    end
  end

  # Reek::SmellWarning: one smell.
  class SmellWarning
    include Comparable

    attr_reader :context, :lines, :message, :parameters, :smell_type, :source

    def initialize(smell_type, lines:, message:, source:, context: "", parameters: {})
      @smell_type = smell_type
      @source     = source
      @context    = context.to_s
      @lines      = lines
      @message    = message
      @parameters = parameters
      freeze
    end

    def hash
      identifying_values.hash
    end

    def <=>(other)
      identifying_values <=> other.identifying_values
    end

    def eql?(other)
      (self <=> other).zero?
    end

    def to_hash
      stringified_params = parameters.transform_keys(&:to_s)
      base_hash.merge(stringified_params)
    end

    def yaml_hash
      to_hash.merge("documentation_link" => explanatory_link)
    end

    def base_message
      "#{smell_type}: #{context} #{message}"
    end

    def explanatory_link
      DocumentationLink.build(smell_type)
    end

    protected

    def identifying_values
      [smell_type, context, message, lines]
    end

    private

    def base_hash
      {
        "context"    => context,
        "lines"      => lines,
        "message"    => message,
        "smell_type" => smell_type,
        "source"     => source
      }
    end
  end

  # Reek::Configuration.
  module Configuration
    # Reek::Configuration::AppConfiguration: the `.reek.yml` settings.
    class AppConfiguration
      # The `.reek.yml` in the current directory or the nearest directory
      # above it, else in the home directory; the defaults when there is none.
      def self.from_default_path
        new(loaded(Native::Configuration.from_default_path))
      end

      # The configuration file at `path` (the default search when nil).
      def self.from_path(path)
        return from_default_path unless path

        new(loaded(Native::Configuration.from_path(path.to_s)))
      end

      def self.default
        new(Native::Configuration.default)
      end

      def self.loaded((native, error_class, message))
        Errors.raise_native(error_class, message) unless native
        native
      end
      private_class_method :loaded

      # The native configuration, for Examiner.
      attr_reader :native

      def initialize(native)
        @native = native
        # ExcludedPaths#add: the patterns, expanded now.
        @excluded_paths = native.exclude_paths.flat_map { |path| Dir[path] }.map { |path| Pathname(path) }
      end

      def path_excluded?(path)
        @excluded_paths.map(&:expand_path).include?(path.expand_path)
      end

      # Raises what Reek's `directive_for(origin)` raises, if anything.
      def check_directive_for(origin)
        error_class, message = native.directive_error(origin.to_s)
        Errors.raise_native(error_class, message) if error_class
      end
    end
  end

  # Reek::Examiner: the smells in one source.
  class Examiner
    # Reek::Examiner::NullHandler: errors are raised.
    class NullHandler
      def handle(_exception)
        false
      end
    end

    IO_IDENTIFIER     = "STDIN"
    STRING_IDENTIFIER = "string"

    attr_reader :origin

    # `source` is a Pathname, File, IO or String of code, as for Reek.
    def initialize(source,
                   filter_by_smells: [],
                   configuration: Configuration::AppConfiguration.default,
                   error_handler: NullHandler.new)
      @source           = source
      @origin           = origin_for(source)
      @filter_by_smells = filter_by_smells.map(&:to_s)
      @configuration    = configuration
      @error_handler    = error_handler
      configuration.check_directive_for(@origin)
    end

    def smells
      @smells ||= run
    end

    def smells_count
      smells.length
    end

    def smelly?
      !smells.empty?
    end

    private

    def run
      wrap_exceptions do
        examine_tree
      end
    rescue StandardError => error
      raise unless @error_handler.handle error

      []
    end

    # Reek's own errors pass through; any other error is reported as one of
    # Reek's, with the original as its cause.
    def wrap_exceptions
      yield
    rescue Errors::BaseError
      raise
    rescue ::EncodingError
      raise Errors::EncodingError, format(Errors::EncodingError::TEMPLATE, source: origin)
    rescue StandardError
      raise Errors::IncomprehensibleSourceError, format(Errors::IncomprehensibleSourceError::TEMPLATE, source: origin)
    end

    def examine_tree
      status, *details = Native.examine(code, origin, @configuration.native, @filter_by_smells)
      return details.first.map { |values| ReekRs.smell_warning(values) } if status == :smells

      Errors.raise_native(*details)
    end

    def origin_for(source)
      case source
      when File     then source.path
      when IO       then IO_IDENTIFIER
      when Pathname then source.to_s
      when String   then STRING_IDENTIFIER
      end
    end

    def code
      case @source
      when File, Pathname then @source.read
      when IO             then @source.readlines.join
      when String         then @source
      end
    end
  end

  # A SmellWarning from the native extension's values.
  def self.smell_warning((smell_type, context, lines, message, source, parameters))
    SmellWarning.new(smell_type, context: context, lines: lines, message: message, source: source,
                                 parameters: parameters.to_h)
  end

  # Examines the files in parallel. Returns `{ path => [SmellWarning, ...] }`,
  # with the error Reek would raise in place of the smells for a file it
  # cannot examine.
  def self.examine_files(paths, configuration: Configuration::AppConfiguration.default, filter_by_smells: [])
    paths = paths.map(&:to_s)
    results = Native.examine_files(paths, configuration.native, filter_by_smells.map(&:to_s))
    paths.zip(results).to_h do |path, (status, *details)|
      next [path, details.first.map { |values| smell_warning(values) }] if status == :smells

      begin
        Errors.raise_native(*details)
      rescue StandardError => error
        [path, error]
      end
    end
  end
end
